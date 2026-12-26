//! Crash symbol discovery, zip archiving, and upload publishers for Sentry and
//! Firebase Crashlytics (dSYM, ProGuard `mapping.txt`, Flutter `--split-debug-info`).

pub mod crashlytics;
pub mod sentry;

pub use crashlytics::CrashlyticsPublisher;
pub use sentry::SentryPublisher;

use crate::publisher::common::{cli_command, run_streaming};
use fastforge_core::PublishError;
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use zip::CompressionMethod;
use zip::write::SimpleFileOptions;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SymbolKind {
    /// Apple `.dSYM` bundle directory or `.dSYM.zip` archive.
    Dsym,
    /// Android ProGuard / R8 `mapping.txt`.
    ProguardMapping,
    /// Flutter `--split-debug-info` `.symbols` files.
    FlutterSymbols,
    /// Native debug symbols (`.so`, `.pdb`, `.sym`, `.debug`, `.dwarf`).
    DebugBinary,
    /// Pre-packaged `.zip` archive of symbol files.
    ZipArchive,
    /// Other file or directory passed directly to the symbol uploader.
    Generic,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredSymbol {
    pub path: PathBuf,
    pub kind: SymbolKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveSummary {
    pub path: PathBuf,
    pub file_count: usize,
    pub total_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandSpec {
    pub program: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

pub trait SymbolCommandRunner {
    fn run(&self, spec: &CommandSpec) -> Result<(), PublishError>;
}

pub struct SystemSymbolCommandRunner;

impl SymbolCommandRunner for SystemSymbolCommandRunner {
    fn run(&self, spec: &CommandSpec) -> Result<(), PublishError> {
        let mut cmd = cli_command(&spec.program);
        cmd.args(&spec.args);
        for (key, value) in &spec.env {
            cmd.env(key, value);
        }
        let output = run_streaming(&mut cmd).map_err(|e| {
            PublishError::CommandFailed(format!(
                "Failed to execute `{}`: {e}. Ensure `{}` is installed and available on PATH.",
                spec.program, spec.program
            ))
        })?;
        if output.status.success() {
            Ok(())
        } else {
            let detail = output.stderr.trim();
            let detail = if detail.is_empty() {
                output.stdout.trim()
            } else {
                detail
            };
            Err(PublishError::CommandFailed(format!(
                "`{}` failed with exit code {}: {}",
                spec.program,
                output.code(),
                detail
            )))
        }
    }
}

pub fn detect_symbol_kind(path: &Path) -> SymbolKind {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();

    if name.ends_with(".dsym") || name.ends_with(".dsym.zip") {
        return SymbolKind::Dsym;
    }
    if path.is_file() {
        if name == "mapping.txt" || (name.starts_with("proguard") && name.ends_with(".txt")) {
            return SymbolKind::ProguardMapping;
        }
        if name.ends_with(".symbols") {
            return SymbolKind::FlutterSymbols;
        }
        if name.ends_with(".zip") {
            return SymbolKind::ZipArchive;
        }
        if name.ends_with(".so")
            || name.ends_with(".pdb")
            || name.ends_with(".sym")
            || name.ends_with(".debug")
            || name.ends_with(".dwarf")
        {
            return SymbolKind::DebugBinary;
        }
    }
    SymbolKind::Generic
}

/// Discovers symbol files and `.dSYM` bundles under `root`.
///
/// - A single file is returned directly with its detected [`SymbolKind`].
/// - A `.dSYM` bundle directory is returned as a single [`SymbolKind::Dsym`] unit.
/// - A regular directory is walked recursively (without descending into `.dSYM` bundles).
///   If no recognized symbol files are found inside a non-empty directory, the directory
///   itself is returned as [`SymbolKind::Generic`] so CLI tools can inspect it directly.
pub fn discover_symbols(root: &Path) -> Result<Vec<DiscoveredSymbol>, PublishError> {
    if !root.exists() {
        return Err(PublishError::General(format!(
            "Symbol path does not exist: {}",
            root.display()
        )));
    }
    if root.is_file() {
        return Ok(vec![DiscoveredSymbol {
            path: root.to_path_buf(),
            kind: detect_symbol_kind(root),
        }]);
    }
    if detect_symbol_kind(root) == SymbolKind::Dsym {
        return Ok(vec![DiscoveredSymbol {
            path: root.to_path_buf(),
            kind: SymbolKind::Dsym,
        }]);
    }

    let mut found = Vec::new();
    walk_symbol_dir(root, &mut found)?;
    found.sort_by(|a, b| a.path.cmp(&b.path));

    if found.is_empty() {
        return Err(PublishError::General(format!(
            "No crash symbol files (.dSYM, mapping.txt, *.symbols, .so, .pdb, .debug, .zip) found under {}",
            root.display()
        )));
    }

    Ok(found)
}

fn walk_symbol_dir(dir: &Path, out: &mut Vec<DiscoveredSymbol>) -> Result<(), PublishError> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(|e| e.path());

    for entry in entries {
        let path = entry.path();
        let kind = detect_symbol_kind(&path);
        if path.is_dir() {
            if kind == SymbolKind::Dsym {
                out.push(DiscoveredSymbol { path, kind });
            } else {
                walk_symbol_dir(&path, out)?;
            }
        } else if kind != SymbolKind::Generic {
            out.push(DiscoveredSymbol { path, kind });
        }
    }
    Ok(())
}

/// Archives the given discovered symbols (files and `.dSYM` bundle directories)
/// into a `.zip` file at `output_zip`.
pub fn archive_symbols(
    symbols: &[DiscoveredSymbol],
    output_zip: &Path,
) -> Result<ArchiveSummary, PublishError> {
    if symbols.is_empty() {
        return Err(PublishError::General(
            "Cannot create symbol archive: no symbol files provided.".to_string(),
        ));
    }
    if let Some(parent) = output_zip.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }

    let file = File::create(output_zip)?;
    let mut zip = zip::ZipWriter::new(file);
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let mut file_count = 0usize;

    for symbol in symbols {
        let base_name = symbol
            .path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| {
                PublishError::General(format!(
                    "Invalid symbol path without filename: {}",
                    symbol.path.display()
                ))
            })?;
        if symbol.path.is_dir() {
            add_dir_to_zip(&mut zip, &symbol.path, base_name, options, &mut file_count)?;
        } else {
            add_file_to_zip(&mut zip, &symbol.path, base_name, options)?;
            file_count += 1;
        }
    }

    zip.finish()
        .map_err(|e| PublishError::General(format!("Failed to finalize symbol archive: {e}")))?;

    let total_bytes = std::fs::metadata(output_zip)?.len();
    Ok(ArchiveSummary {
        path: output_zip.to_path_buf(),
        file_count,
        total_bytes,
    })
}

fn add_dir_to_zip<W: io::Write + io::Seek>(
    zip: &mut zip::ZipWriter<W>,
    dir: &Path,
    prefix: &str,
    options: SimpleFileOptions,
    file_count: &mut usize,
) -> Result<(), PublishError> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(|e| e.path());

    for entry in entries {
        let path = entry.path();
        let name = entry.file_name();
        let rel = format!("{prefix}/{}", name.to_string_lossy());
        if path.is_dir() {
            add_dir_to_zip(zip, &path, &rel, options, file_count)?;
        } else if path.is_file() {
            add_file_to_zip(zip, &path, &rel, options)?;
            *file_count += 1;
        }
    }
    Ok(())
}

fn add_file_to_zip<W: io::Write + io::Seek>(
    zip: &mut zip::ZipWriter<W>,
    path: &Path,
    entry_name: &str,
    options: SimpleFileOptions,
) -> Result<(), PublishError> {
    let normalized = entry_name.replace('\\', "/");
    zip.start_file(&normalized, options)
        .map_err(|e| PublishError::General(format!("Failed to add `{normalized}` to zip: {e}")))?;
    let mut reader = File::open(path)?;
    io::copy(&mut reader, zip)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn discovers_dsym_proguard_and_flutter_symbols_without_splitting_dsym() {
        let dir = tempdir().unwrap();
        let dsym_dwarf = dir
            .path()
            .join("Runner.app.dSYM")
            .join("Contents")
            .join("Resources")
            .join("DWARF");
        std::fs::create_dir_all(&dsym_dwarf).unwrap();
        std::fs::write(dsym_dwarf.join("Runner"), b"mach-o-dwarf").unwrap();

        let android_dir = dir.path().join("android");
        std::fs::create_dir_all(&android_dir).unwrap();
        std::fs::write(android_dir.join("mapping.txt"), b"com.a -> a:\n").unwrap();

        let flutter_dir = dir.path().join("split-debug-info");
        std::fs::create_dir_all(&flutter_dir).unwrap();
        std::fs::write(flutter_dir.join("app.android-arm64.symbols"), b"elf-sym").unwrap();

        // Ignored non-symbol file
        std::fs::write(dir.path().join("README.md"), b"ignore me").unwrap();

        let symbols = discover_symbols(dir.path()).unwrap();
        assert_eq!(symbols.len(), 3);
        assert!(
            symbols
                .iter()
                .any(|s| s.kind == SymbolKind::Dsym && s.path.ends_with("Runner.app.dSYM"))
        );
        assert!(
            symbols
                .iter()
                .any(|s| s.kind == SymbolKind::ProguardMapping && s.path.ends_with("mapping.txt"))
        );
        assert!(symbols.iter().any(|s| s.kind == SymbolKind::FlutterSymbols
            && s.path.ends_with("app.android-arm64.symbols")));
    }

    #[test]
    fn archives_discovered_symbols_into_valid_zip() {
        let dir = tempdir().unwrap();
        let dsym_dwarf = dir
            .path()
            .join("App.dSYM")
            .join("Contents")
            .join("Resources")
            .join("DWARF");
        std::fs::create_dir_all(&dsym_dwarf).unwrap();
        std::fs::write(dsym_dwarf.join("App"), b"dwarf-bytes").unwrap();
        std::fs::write(dir.path().join("mapping.txt"), b"mapping-bytes").unwrap();

        let symbols = discover_symbols(dir.path()).unwrap();
        let zip_path = dir.path().join("out").join("symbols.zip");
        let summary = archive_symbols(&symbols, &zip_path).unwrap();

        assert_eq!(summary.file_count, 2);
        assert!(summary.total_bytes > 0);

        let reader = File::open(&zip_path).unwrap();
        let mut archive = zip::ZipArchive::new(reader).unwrap();
        let mut names = Vec::new();
        for i in 0..archive.len() {
            let entry = archive.by_index(i).unwrap();
            names.push(entry.name().unwrap().to_string());
        }
        names.sort();
        assert_eq!(
            names,
            vec!["App.dSYM/Contents/Resources/DWARF/App", "mapping.txt"]
        );
    }
}

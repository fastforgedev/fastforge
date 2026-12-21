//! Only the built-in installer owns this inventory. A custom script defines
//! its own rules for where files go and which ones survive an upgrade.
use fastforge_core::PackageError;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Write;
use std::path::Path;

pub(super) const PREVIOUS_DIRS: &str = "FASTFORGE_WINDOWS_PREVIOUS_DIRS";

fn collect(root: &Path, dir: &Path, entries: &mut Vec<String>) -> Result<(), PackageError> {
    for item in fs::read_dir(dir)? {
        let item = item?;
        let path = item.path();
        let kind = item.file_type()?;
        if kind.is_dir() {
            collect(root, &path, entries)?;
        } else if kind.is_file() {
            let relative = path.strip_prefix(root).unwrap();
            let name = relative.to_str().ok_or_else(|| {
                PackageError::General(format!("Invalid Windows file name: {}", path.display()))
            })?;
            if name.contains(['\r', '\n', ':']) || (cfg!(unix) && name.contains('\\')) {
                return Err(PackageError::General(format!(
                    "Invalid Windows path: {name}"
                )));
            }
            let mut hash = Sha256::new();
            std::io::copy(&mut fs::File::open(&path)?, &mut hash)?;
            entries.push(format!(
                "{:x}  {}",
                hash.finalize(),
                name.replace('/', "\\")
            ));
        }
    }
    Ok(())
}

fn encode(mut entries: Vec<String>) -> String {
    entries.sort_unstable();
    entries.dedup();
    entries.join("\r\n")
}

pub(super) fn add(
    script: &mut String,
    stage: &Path,
    app_id: &str,
    previous_dirs: Option<&str>,
) -> Result<(), PackageError> {
    let name = format!(
        ".fastforge-{}.sha256",
        &hex::encode(Sha256::digest(app_id))[..16]
    );
    let mut current = Vec::new();
    collect(stage, stage, &mut current)?;
    let payload = encode(current);
    // Never silently replace a file supplied by the application.
    let mut file = fs::File::create_new(stage.join(&name))?;
    file.write_all(payload.as_bytes())?;

    // Packages predating the inventory can be recognized by their published
    // contents. Never infer ownership from the installation directory itself.
    let mut seed = Vec::new();
    if let Some(paths) = previous_dirs {
        for dir in std::env::split_paths(paths) {
            if dir.as_os_str().is_empty() || !dir.is_dir() {
                return Err(PackageError::NotFound(format!(
                    "Invalid {PREVIOUS_DIRS} directory: {}",
                    dir.display()
                )));
            }
            collect(&dir, &dir, &mut seed)?;
        }
    }
    let mut seed_hash = String::new();
    if !seed.is_empty() {
        let data = encode(seed);
        seed_hash = hex::encode(Sha256::digest(&data));
        fs::write(stage.with_file_name("ff-previous.txt"), data)?;
        // ExtractTemporaryFile must not decompress the whole solid archive.
        let files = script
            .find("\n[Files]\n")
            .expect("built-in [Files] section")
            + "\n[Files]\n".len();
        script.insert_str(files, "Source: \"ff-previous.txt\"; Flags: dontcopy\n");
    }
    script.push_str(
        &include_str!("inventory.iss")
            .replace("@NAME@", &name)
            .replace("@HASH@", &hex::encode(Sha256::digest(payload)))
            .replace("@SEED_HASH@", &seed_hash),
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inventory_covers_final_payload_and_separates_trusted_older_builds() {
        let tmp = tempfile::tempdir().unwrap();
        let stage = tmp.path().join("s");
        let old = tmp.path().join("old");
        fs::create_dir_all(stage.join("资料")).unwrap();
        fs::create_dir(&old).unwrap();
        fs::write(stage.join("资料/title.txt"), b"new").unwrap();
        fs::write(old.join("retired.dll"), b"old").unwrap();
        let mut script = "\n[Files]\nSource: \"s\\*\"".to_string();
        add(&mut script, &stage, "example", old.to_str()).unwrap();
        let name = format!(
            ".fastforge-{}.sha256",
            &hex::encode(Sha256::digest("example"))[..16]
        );
        let data = fs::read_to_string(stage.join(&name)).unwrap();
        assert_eq!(
            data,
            format!("{:x}  资料\\title.txt", Sha256::digest(b"new"))
        );
        let seed = fs::read_to_string(tmp.path().join("ff-previous.txt")).unwrap();
        assert_eq!(seed, format!("{:x}  retired.dll", Sha256::digest(b"old")));
        for inventory in [data, seed] {
            assert!(script.contains(&hex::encode(Sha256::digest(inventory))));
        }
        assert!(script.contains(&name));
        assert!(script.contains("Flags: dontcopy\nSource: \"s\\*\""));
        assert!(!script.contains("retired.dll"));
        assert!(!script.contains("@SEED_HASH@"));
    }

    #[test]
    fn missing_previous_release_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        let missing = tmp.path().join("missing");
        let error = add(&mut String::new(), tmp.path(), "test", missing.to_str()).unwrap_err();
        assert!(error.to_string().contains(PREVIOUS_DIRS));
    }
}

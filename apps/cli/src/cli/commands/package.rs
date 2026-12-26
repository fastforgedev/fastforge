use anyhow::{Context, Result, anyhow};
use clap::Args;
use fastforge_core::{
    ProjectSettings, default_packaging_root, environment_variables, resolve_packaging_root,
};
use fastforge_engine::builder::{
    AppBuilder, BuildConfig, BuildError, BuildResult, CargoAppBuilder, CrossXcodeAppBuilder,
    CrossXcodeBuilder, CrossXcodeProjectMetadata, DesktopAppMeta, DotnetAppBuilder, DotnetProject,
    ElectronAppBuilder, FlutterAppBuilder, GoAppBuilder, GradleAppBuilder, IOSXcodeAppBuilder,
    KmpAppBuilder, MacOSXcodeAppBuilder, Platform, ReactNativeAppBuilder, is_electron_project,
    is_kmp_project, is_react_native_project,
};
use fastforge_engine::packager::{
    AndroidAabPackager, AndroidApkPackager, AppPackager, AppxManifest, CustomPackager,
    IOSIpaPackager, LinuxAppImagePackager, LinuxDebPackager, LinuxDirectPackager,
    LinuxFlatpakPackager, LinuxNixPackager, LinuxPacmanPackager, LinuxRpmPackager,
    LinuxZipPackager, MacOSDmgPackager, MacOSPkgPackager, MacOSZipPackager, NOTARIZE_ENV,
    OHOSAppPackager, OHOSHapPackager, PackageConfig, TarGzPackager, WebDirectPackager,
    WebZipPackager, WindowsDirectPackager, WindowsExePackager, WindowsMsixPackager,
    WindowsZipPackager,
};
use serde::Deserialize;
use serde_json::{Map, Value};
use serde_yaml;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::str::FromStr;

use crate::config::DistributeOptions;
use crate::utils::{bright_green, global_variables, run_streaming, yellow};

#[derive(Args)]
pub struct PackageArgs {
    /// The platform to package the application for (auto-detected from the
    /// targets and project layout when omitted).
    #[arg(
        short,
        long = "platform",
        value_name = "android,ios,linux,macos,ohos,windows,web"
    )]
    pub platform: Option<String>,
    /// Comma separated list of bundle types to build.
    #[arg(
        short,
        long = "targets",
        alias = "target",
        value_name = "apk,aab,app,appimage,custom,deb,direct,dmg,exe,flatpak,hap,ipa,msix,nix,pacman,pkg,rpm,tar.gz,zip"
    )]
    pub targets: Option<String>,
    #[arg(long = "channel")]
    pub channel: Option<String>,
    /// Artifact name template (mustache syntax, e.g. `{{name}}-{{build_name}}.{{ext}}`).
    #[arg(long = "artifact-name")]
    pub artifact_name: Option<String>,
    /// Directory the packaged artifacts are written to. Defaults to the
    /// `output` key of `distribute_options.yaml`, or `dist/`.
    #[arg(long = "output")]
    pub output: Option<String>,
    /// Whether or not to skip 'flutter clean' before packaging.
    #[arg(long = "skip-clean", overrides_with = "no_skip_clean")]
    pub skip_clean: bool,
    #[arg(long = "no-skip-clean", overrides_with = "skip_clean", hide = true)]
    pub no_skip_clean: bool,
    /// Package the output of an earlier build instead of running 'flutter
    /// build' (and 'flutter clean'), for example one made by 'shorebird
    /// release'. Flutter projects only; pass the same build options as that
    /// build.
    #[arg(long = "skip-build")]
    pub skip_build: bool,

    /// Package an already built Windows or Linux application directory.
    #[arg(long, requires_all = ["app_name", "app_binary", "app_version"], conflicts_with = "skip_build")]
    pub input_dir: Option<PathBuf>,
    /// Application name used in artifact filenames with --input-dir.
    #[arg(long, requires = "input_dir")]
    pub app_name: Option<String>,
    /// Main executable filename (without .exe on Windows) with --input-dir.
    #[arg(long, requires = "input_dir")]
    pub app_binary: Option<String>,
    /// Version of the prebuilt application (for example 1.2.3+4).
    #[arg(long, requires = "input_dir")]
    pub app_version: Option<String>,

    /// Arguments to pass directly to flutter build
    #[arg(long = "flutter-build-args", value_name = "verbose,obfuscate")]
    pub flutter_build_args: Option<String>,
    /// The --target argument passed to 'flutter build'
    #[arg(long = "build-target", value_name = "path")]
    pub build_target: Option<String>,
    /// The --flavor argument passed to 'flutter build'
    #[arg(long = "build-flavor")]
    pub build_flavor: Option<String>,
    /// The --target-platform argument passed to 'flutter build'
    #[arg(long = "build-target-platform")]
    pub build_target_platform: Option<String>,
    /// The --export-options-plist argument passed 'flutter build'
    #[arg(long = "build-export-options-plist")]
    pub build_export_options_plist: Option<String>,
    /// The --dart-define argument(s) passed to 'flutter build'
    /// You may add multiple '--build-dart-define key=value' pairs
    #[arg(long = "build-dart-define", value_name = "foo=bar")]
    pub build_dart_define: Vec<String>,
    /// Marketing version override (e.g. `1.2.3`), mapped to `MARKETING_VERSION`
    /// for native Xcode / CrossXcodeBuild projects and `--build-name` for Flutter.
    #[arg(long = "build-name", value_name = "version")]
    pub build_name: Option<String>,
    /// Build number override (e.g. `42`), mapped to `CURRENT_PROJECT_VERSION`
    /// for native Xcode / CrossXcodeBuild projects and `--build-number` for Flutter.
    #[arg(long = "build-number", value_name = "number")]
    pub build_number: Option<String>,
    /// Xcode / CrossXcodeBuild build setting override (`KEY=VALUE`).
    /// May be repeated multiple times.
    #[arg(long = "build-setting", value_name = "KEY=VALUE")]
    pub build_setting: Vec<String>,

    /// Shell command to run before packaging.
    #[arg(long = "hook-pre")]
    pub hook_pre: Option<String>,

    /// Shell command to run after packaging.
    #[arg(long = "hook-post")]
    pub hook_post: Option<String>,

    /// Notarize and staple macOS DMG, PKG, ZIP and tar.gz artifacts with `xcrun
    /// notarytool`. Credentials come from the environment.
    #[arg(long = "notarize")]
    pub notarize: bool,
}

impl PackageArgs {
    /// Builds the `flutter build` argument map, mirroring Dart's
    /// `CommandPackage._generateBuildArgs`.
    fn build_arguments(&self) -> Map<String, Value> {
        let mut build_args = Map::new();
        if let Some(value) = &self.build_target {
            build_args.insert("target".to_string(), Value::String(value.clone()));
        }
        if let Some(value) = &self.build_flavor {
            build_args.insert("flavor".to_string(), Value::String(value.clone()));
        }
        if let Some(value) = &self.build_target_platform {
            build_args.insert("target-platform".to_string(), Value::String(value.clone()));
        }
        if let Some(value) = &self.build_export_options_plist {
            build_args.insert(
                "export-options-plist".to_string(),
                Value::String(value.clone()),
            );
        }
        if !self.build_dart_define.is_empty() {
            let defines = parse_dart_defines(&self.build_dart_define);
            build_args.insert("dart-define".to_string(), Value::Object(defines));
        }
        if let Some(value) = &self.build_name {
            build_args.insert("build-name".to_string(), Value::String(value.clone()));
        }
        if let Some(value) = &self.build_number {
            build_args.insert("build-number".to_string(), Value::String(value.clone()));
        }
        if !self.build_setting.is_empty() {
            let mut settings = Map::new();
            for item in &self.build_setting {
                if let Some((key, value)) = item.split_once('=') {
                    let key = key.trim();
                    if !key.is_empty() {
                        settings.insert(key.to_string(), Value::String(value.to_string()));
                    }
                }
            }
            if !settings.is_empty() {
                build_args.insert("build-settings".to_string(), Value::Object(settings));
            }
        }
        for arg in self
            .flutter_build_args
            .as_deref()
            .unwrap_or("")
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            match arg.split_once('=') {
                Some((key, value)) => {
                    build_args
                        .entry(key.to_string())
                        .or_insert(Value::String(value.to_string()));
                }
                None => {
                    build_args
                        .entry(arg.to_string())
                        .or_insert(Value::Bool(true));
                }
            }
        }
        build_args
    }
}

fn is_valid_dart_define_key(key: &str) -> bool {
    let mut bytes = key.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

/// Parses `--build-dart-define` values, supporting both repeated flags
/// (`--build-dart-define A=1 --build-dart-define B=2`) and Dart's
/// comma-separated form (`--build-dart-define A=1,B=2`) while preserving
/// commas inside values that are not followed by a `KEY=VALUE` pair.
fn parse_dart_defines(items: &[String]) -> Map<String, Value> {
    let mut defines = Map::new();
    for item in items {
        let mut current: Option<(String, String)> = None;
        for part in item.split(',') {
            match &mut current {
                None => {
                    if let Some((key, value)) = part.split_once('=')
                        && !key.is_empty()
                    {
                        current = Some((key.to_string(), value.to_string()));
                    }
                }
                Some((_, value)) => {
                    if let Some((next_key, next_value)) = part.split_once('=')
                        && is_valid_dart_define_key(next_key)
                    {
                        let (prev_key, prev_value) = current.take().unwrap();
                        defines.insert(prev_key, Value::String(prev_value));
                        current = Some((next_key.to_string(), next_value.to_string()));
                    } else {
                        value.push(',');
                        value.push_str(part);
                    }
                }
            }
        }
        if let Some((key, value)) = current {
            defines.insert(key, Value::String(value));
        }
    }
    defines
}

pub async fn execute(args: &PackageArgs) -> Result<()> {
    let targets: Vec<String> = args
        .targets
        .as_deref()
        .unwrap_or("")
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect();
    if targets.is_empty() {
        return Err(anyhow!("At least one 'target' must be specified!"));
    }
    let target_refs: Vec<&str> = targets.iter().map(String::as_str).collect();
    let platform = match args.platform.as_deref() {
        Some(platform) => platform.to_string(),
        None => super::platform_infer::infer_platform(&target_refs)?
            .as_str()
            .to_string(),
    };
    if args.notarize && platform != "macos" {
        return Err(anyhow!(
            "--notarize only applies to macOS (dmg, pkg, zip and tar.gz targets)"
        ));
    }

    let hooks: Option<HashMap<String, serde_yaml::Value>> = {
        let mut map = HashMap::new();
        if let Some(cmd) = &args.hook_pre {
            map.insert("pre".to_string(), serde_yaml::Value::String(cmd.clone()));
        }
        if let Some(cmd) = &args.hook_post {
            map.insert("post".to_string(), serde_yaml::Value::String(cmd.clone()));
        }
        if map.is_empty() { None } else { Some(map) }
    };

    // Like Dart, `package` honours `distribute_options.yaml`: its `output`
    // directory and its `variables` (layered over the environment). An explicit
    // `--output` wins over the file, so a workflow can drive the output
    // directory without one.
    let options = DistributeOptions::load()?;
    let output = resolve_output(args.output.as_deref(), &options);
    let mut variables = global_variables(&options);
    if args.notarize {
        variables.insert(NOTARIZE_ENV.to_string(), "true".to_string());
    }
    if let Some(input_dir) = &args.input_dir {
        let (Some(name), Some(binary), Some(version)) =
            (&args.app_name, &args.app_binary, &args.app_version)
        else {
            return Err(anyhow!(
                "A prebuilt application requires its name, binary and version"
            ));
        };
        package_prebuilt_directory(
            input_dir,
            name,
            binary,
            version,
            &platform,
            &targets,
            &output,
            args.artifact_name.clone(),
            args.channel.clone(),
            variables,
            hooks.as_ref(),
        )?;
        return Ok(());
    }
    package(PackageRequest {
        platform: &platform,
        targets: &targets,
        channel: args.channel.clone(),
        artifact_name: args.artifact_name.clone(),
        clean_before_build: !args.skip_clean && !args.skip_build,
        skip_build: args.skip_build,
        build_arguments: args.build_arguments(),
        variables,
        hooks: hooks.as_ref(),
        output: &output,
    })?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn package_prebuilt_directory(
    input_dir: &Path,
    name: &str,
    binary: &str,
    version: &str,
    platform: &str,
    targets: &[String],
    output: &str,
    artifact_name: Option<String>,
    channel: Option<String>,
    environment: HashMap<String, String>,
    hooks: Option<&HashMap<String, serde_yaml::Value>>,
) -> Result<Vec<PathBuf>> {
    let platform = match Platform::from_str(platform) {
        Ok(platform @ (Platform::Windows | Platform::Linux)) => platform,
        _ => {
            return Err(anyhow!(
                "--input-dir supports Windows and Linux application directories"
            ));
        }
    };
    let version = fastforge_core::AppVersion::parse(version).map_err(|e| anyhow!("{e}"))?;
    for (flag, value) in [("--app-name", name), ("--app-binary", binary)] {
        if value.trim().is_empty()
            || matches!(value, "." | "..")
            || value.contains(['/', '\\', ':'])
        {
            return Err(anyhow!("{flag} must be a nonempty filename"));
        }
    }
    let input_dir = std::path::absolute(input_dir)
        .with_context(|| format!("Cannot resolve input directory {}", input_dir.display()))?;
    let executable = if platform == Platform::Windows {
        format!("{binary}.exe")
    } else {
        binary.to_string()
    };
    if !input_dir.join(&executable).is_file() {
        return Err(anyhow!(
            "Missing application executable {executable} in {}",
            input_dir.display()
        ));
    }
    let output_path = std::path::absolute(output)?;
    // Resolve the source before creating any output. An output nested in the
    // source would be copied by directory-based packagers.
    let canonical_input = input_dir.canonicalize()?;
    let mut existing = output_path.as_path();
    while !existing.exists() {
        existing = existing
            .parent()
            .ok_or_else(|| anyhow!("Invalid output directory"))?;
    }
    if existing.canonicalize()?.starts_with(&canonical_input) {
        return Err(anyhow!("The output directory must be outside --input-dir"));
    }
    let packagers = targets
        .iter()
        .map(|target| {
            let packager = resolve_packager(platform, target, &default_packaging_root(platform))?;
            if !packager.is_supported_on_current_platform() {
                return Err(anyhow!(
                    "Packager '{target}' is not supported on the current platform"
                ));
            }
            Ok((target, packager))
        })
        .collect::<Result<Vec<_>>>()?;
    let mut artifacts = Vec::new();
    for (target, packager) in packagers {
        let config = PackageConfig {
            app_name: name.to_string(),
            app_binary_name: binary.to_string(),
            app_version: version.text.clone(),
            build_mode: "release".to_string(),
            platform,
            flavor: None,
            channel: channel.clone(),
            artifact_name: artifact_name.clone(),
            package_format: if target == "direct" {
                String::new()
            } else {
                target.clone()
            },
            is_installer: is_installer_target(target),
            build_output_dir: input_dir.clone(),
            build_output_files: Vec::new(),
            output_dir: output_path.clone(),
            packaging_root: None,
            environment: environment.clone(),
        };
        artifacts.extend(package_with_hooks(
            packager.as_ref(),
            &config,
            hooks,
            environment.clone(),
        )?);
    }
    Ok(artifacts)
}

/// The directory the artifacts are written to: the `--output` argument when it
/// is given, the `output` key of `distribute_options.yaml` otherwise (which
/// itself defaults to `dist/` when the file does not exist).
pub(crate) fn resolve_output(argument: Option<&str>, options: &DistributeOptions) -> String {
    match argument.map(str::trim).filter(|value| !value.is_empty()) {
        Some(value) => value.to_string(),
        None => options.output.clone(),
    }
}

/// Arguments of one packaging run (Dart's `UnifiedDistributor.package`).
pub struct PackageRequest<'a> {
    pub platform: &'a str,
    pub targets: &'a [String],
    pub channel: Option<String>,
    pub artifact_name: Option<String>,
    pub clean_before_build: bool,
    /// Package the existing build output instead of building (Flutter only).
    pub skip_build: bool,
    pub build_arguments: Map<String, Value>,
    pub variables: HashMap<String, String>,
    pub hooks: Option<&'a HashMap<String, serde_yaml::Value>>,
    pub output: &'a str,
}

/// The artifacts produced for one target.
pub struct PackagedTarget {
    pub artifacts: Vec<PathBuf>,
}

/// Packages the project for every requested target, mirroring Dart's
/// `UnifiedDistributor.package`: `flutter clean` at most once, platforms
/// whose targets share one Flutter build artifact build once and reuse the
/// output for every target, and a target whose builder can't run on this host
/// is skipped with a warning.
pub fn package(request: PackageRequest) -> Result<Vec<PackagedTarget>> {
    std::fs::create_dir_all(request.output)
        .with_context(|| format!("Failed to create {}", request.output))?;

    let mut results = Vec::new();
    let environment = request.variables;

    if !is_flutter_project() {
        let mut base_build_args = request.build_arguments.clone();
        if request.skip_build {
            if is_electron_project_args(&base_build_args) || is_kmp_project_args(&base_build_args) {
                base_build_args.insert("skip-build".to_string(), Value::Bool(true));
            } else {
                return Err(anyhow!(
                    "--skip-build is only supported for Flutter, Electron, and Kotlin Multiplatform projects"
                ));
            }
        }
        let mut cached_cross_xcode_build: Option<(BuildResult, CrossXcodeProjectMetadata)> = None;
        for target in request.targets {
            println!("Packaging as {}:", target);
            let artifacts = package_native_artifact_with_cache(
                request.platform,
                target,
                base_build_args.clone(),
                environment.clone(),
                request.output,
                request.artifact_name.clone(),
                request.hooks,
                &mut cached_cross_xcode_build,
            )?;
            results.push(PackagedTarget { artifacts });
        }
        return Ok(results);
    }

    let platform = Platform::from_str(request.platform)
        .map_err(|e| anyhow!("Invalid platform '{}': {}", request.platform, e))?;
    let pubspec = ProjectPubspec::load()?;
    let builder = FlutterAppBuilder::default();
    if request.clean_before_build {
        builder
            .clean(Some(&environment))
            .map_err(|e| anyhow!("{}", e))?;
    }

    let build_only_once = should_build_only_once(platform);
    let mut cached_build: Option<BuildResult> = None;

    for target in request.targets {
        println!(
            "Packaging {} {} as {}:",
            pubspec.name,
            pubspec.effective_version(&request.build_arguments)?,
            target
        );

        // Reject unknown (platform, target) pairs before building. A builder
        // that can't run on this host is skipped with a warning (Dart
        // catches the builder's `UnsupportedError`); a packager that can't
        // run here fails before the expensive build.
        let packager = resolve_packager(platform, target, &default_packaging_root(platform))?;
        if !request.skip_build
            && builder.is_supported_on_current_platform(&platform, Some(target)) == Some(false)
        {
            eprintln!(
                "{}",
                yellow(&format!(
                    "Warning: {} is not supported on the current platform",
                    platform.as_str()
                ))
            );
            continue;
        }
        if !packager.is_supported_on_current_platform() {
            return Err(anyhow!(
                "Packager '{}' is not supported on the current platform",
                target
            ));
        }
        drop(packager);

        if request.skip_build {
            if !build_only_once || cached_build.is_none() {
                let build = builder
                    .existing_output(
                        &platform,
                        Some(target),
                        request.build_arguments.clone(),
                        Some(environment.clone()),
                    )
                    .map_err(|e| anyhow!("{} (--skip-build packages an earlier build)", e))?;
                println!(
                    "{}",
                    bright_green(&format!(
                        "Using existing build output {}",
                        build.output_directory.display()
                    ))
                );
                cached_build = Some(build);
            }
        } else if !build_only_once || cached_build.is_none() {
            match builder.build(
                &platform,
                Some(target),
                request.build_arguments.clone(),
                Some(environment.clone()),
            ) {
                Ok(build) => {
                    print_build_result(&build)?;
                    cached_build = Some(build);
                }
                Err(BuildError::UnsupportedPlatform(message)) => {
                    eprintln!("{}", yellow(&format!("Warning: {}", message)));
                    continue;
                }
                Err(error) => return Err(anyhow!("{}", error)),
            }
        }

        let Some(build) = cached_build.as_ref() else {
            continue;
        };
        let artifacts = package_flutter_build(
            &platform,
            target,
            build,
            environment.clone(),
            request.output,
            request.artifact_name.clone(),
            request.channel.clone(),
            request.hooks,
        )?;
        results.push(PackagedTarget { artifacts });
    }
    Ok(results)
}

/// Prints a build result like Dart: the result JSON, then
/// `Successfully built <dir> in <n>s`.
fn print_build_result(build: &BuildResult) -> Result<()> {
    println!(
        "{}",
        serde_json::to_string_pretty(&build.to_json_compatible())?
    );
    println!(
        "{}",
        bright_green(&format!(
            "Successfully built {} in {}s",
            build.output_directory.display(),
            build.duration_ms / 1000
        ))
    );
    Ok(())
}

/// Packages a single flutter target (clean → build → package). Used by the
/// local workflow runner.
#[allow(clippy::too_many_arguments)]
pub fn package_flutter_artifact(
    platform_str: &str,
    target: &str,
    build_args: Map<String, Value>,
    environment: HashMap<String, String>,
    output: &str,
    artifact_name: Option<String>,
    channel: Option<String>,
    clean_before_build: bool,
    hooks: Option<&HashMap<String, serde_yaml::Value>>,
) -> Result<Vec<PathBuf>> {
    let targets = [target.to_string()];
    let results = package(PackageRequest {
        platform: platform_str,
        targets: &targets,
        channel,
        artifact_name,
        clean_before_build,
        skip_build: false,
        build_arguments: build_args,
        variables: environment,
        hooks,
        output,
    })?;
    Ok(results
        .into_iter()
        .flat_map(|result| result.artifacts)
        .collect())
}

/// Packages an existing flutter build output as `target`.
#[allow(clippy::too_many_arguments)]
pub fn package_flutter_build(
    platform: &Platform,
    target: &str,
    build: &BuildResult,
    environment: HashMap<String, String>,
    output: &str,
    artifact_name: Option<String>,
    channel: Option<String>,
    hooks: Option<&HashMap<String, serde_yaml::Value>>,
) -> Result<Vec<PathBuf>> {
    let platform = *platform;
    let packager = resolve_packager(platform, target, &default_packaging_root(platform))?;
    if !packager.is_supported_on_current_platform() {
        return Err(anyhow!(
            "Packager '{}' is not supported on the current platform",
            target
        ));
    }

    let pubspec = ProjectPubspec::load()?;
    let app_binary_name = if platform == Platform::Linux {
        linux_binary_name().unwrap_or_else(|| pubspec.name.clone())
    } else {
        pubspec.name.clone()
    };
    let package_config = PackageConfig {
        app_name: pubspec.name.clone(),
        app_binary_name,
        app_version: pubspec.effective_version(&build.config.arguments)?,
        build_mode: build.config.mode().as_str().to_string(),
        platform,
        flavor: build.config.flavor().map(ToOwned::to_owned),
        channel,
        artifact_name,
        package_format: if target == "direct" {
            String::new()
        } else {
            target.to_string()
        },
        is_installer: is_installer_target(target),
        build_output_dir: build.output_directory.clone(),
        build_output_files: build.output_files.clone(),
        output_dir: PathBuf::from(output),
        packaging_root: None,
        environment: environment.clone(),
    };

    package_with_hooks(packager.as_ref(), &package_config, hooks, environment)
}

/// Prints which `make_config.yaml` a macOS packager reads, or that none was
/// found, so a package built from defaults (for example an unsigned PKG) is
/// visible in the output.
fn report_macos_make_config(package_config: &PackageConfig, package_format: &str) {
    if package_config.platform != Platform::MacOS
        || !matches!(package_format, "pkg" | "dmg" | "zip")
    {
        return;
    }
    let path = package_config.make_config_path(package_format);
    if path.is_file() {
        eprintln!("Using {}", path.display());
    } else {
        eprintln!(
            "No {} found; using the default {} settings.",
            path.display(),
            package_format
        );
    }
}

/// Runs the pre-package hooks, the packager and the post-package hooks, then
/// prints the result like Dart (`MakeResult` JSON and
/// `Successfully packaged <artifact>`).
fn package_with_hooks(
    packager: &(dyn AppPackager + Send + Sync),
    package_config: &PackageConfig,
    hooks: Option<&HashMap<String, serde_yaml::Value>>,
    environment: HashMap<String, String>,
) -> Result<Vec<PathBuf>> {
    let package_format = packager.package_format().to_string();
    package_config
        .output_file_name()
        .map_err(|e| anyhow!("{e}"))?;
    let pre_hooks = resolve_hooks(hooks, "pre");
    let post_hooks = resolve_hooks(hooks, "post");

    let mut hook_env = environment;
    // Hooks also get the packaging variables (app metadata and the
    // `.fastforge/config.yaml` `env:` entries). Only read the project config
    // when there is a hook to run, so a broken config cannot fail packaging
    // formats that never use it.
    if !pre_hooks.is_empty() || !post_hooks.is_empty() {
        let settings = ProjectSettings::load_for_flavor(package_config.flavor.as_deref())
            .map_err(|e| anyhow!("{}", e))?;
        let variables = package_config.package_variables(&settings);
        hook_env
            .extend(environment_variables(&variables).map(|(k, v)| (k.to_string(), v.to_string())));
    }
    hook_env.insert(
        "PLATFORM".to_string(),
        package_config.platform.as_str().to_string(),
    );
    hook_env.insert("PACKAGE_FORMAT".to_string(), package_format.clone());
    hook_env.insert("BUILD_MODE".to_string(), package_config.build_mode.clone());
    hook_env.insert(
        "OUTPUT_DIRECTORY".to_string(),
        package_config.output_dir.to_string_lossy().to_string(),
    );
    hook_env.insert(
        "BUILD_OUTPUT_DIRECTORY".to_string(),
        package_config
            .build_output_dir
            .to_string_lossy()
            .to_string(),
    );
    hook_env.insert(
        "BUILD_OUTPUT_FILES".to_string(),
        package_config
            .build_output_files
            .iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect::<Vec<_>>()
            .join(":"),
    );

    run_hooks(&pre_hooks, &hook_env)?;
    report_macos_make_config(package_config, &package_format);
    let result = packager
        .package(package_config)
        .map_err(|e| anyhow!("{}", e))?;
    run_hooks(&post_hooks, &hook_env)?;

    println!(
        "{}",
        serde_json::to_string_pretty(&make_result_json(package_config, &package_format, &result))?
    );
    for artifact in &result.artifacts {
        println!(
            "{}",
            bright_green(&format!("Successfully packaged {}", artifact.display()))
        );
    }
    Ok(result.artifacts)
}

/// Stable common result schema. Format-specific metadata belongs to the
/// artifact itself; config reports the effective common settings.
fn make_result_json(
    config: &PackageConfig,
    package_format: &str,
    result: &fastforge_core::PackageResult,
) -> Value {
    let package_format = result
        .config
        .as_ref()
        .map_or(package_format, |config| config.package_format.as_str());
    let config = result.config.as_ref().unwrap_or(config);
    let mut make_config = Map::new();
    let mut put = |key: &str, value: Value| {
        make_config.insert(key.to_string(), value);
    };
    put("isInstaller", Value::Bool(config.is_installer));
    put("buildMode", Value::String(config.build_mode.clone()));
    put(
        "buildOutputDirectory",
        Value::String(config.build_output_dir.to_string_lossy().to_string()),
    );
    put(
        "buildOutputFiles",
        Value::Array(
            config
                .build_output_files
                .iter()
                .map(|p| Value::String(p.to_string_lossy().to_string()))
                .collect(),
        ),
    );
    put(
        "platform",
        Value::String(config.platform.as_str().to_string()),
    );
    if let Some(flavor) = &config.flavor {
        put("flavor", Value::String(flavor.clone()));
    }
    if let Some(channel) = &config.channel {
        put("channel", Value::String(channel.clone()));
    }
    if let Some(artifact_name) = &config.artifact_name {
        put("artifactName", Value::String(artifact_name.clone()));
    }
    put("packageFormat", Value::String(package_format.to_string()));
    put(
        "outputDirectory",
        Value::String(config.output_dir.to_string_lossy().to_string()),
    );
    put("appName", Value::String(config.app_name.clone()));
    put("appVersion", Value::String(config.app_version.clone()));
    put(
        "appBuildName",
        Value::String(
            config
                .app_version
                .split('+')
                .next()
                .unwrap_or_default()
                .to_string(),
        ),
    );
    if let Some((_, build)) = config.app_version.split_once('+') {
        put("appBuildNumber", Value::String(build.to_string()));
    }
    put(
        "appBinaryName",
        Value::String(config.app_binary_name.clone()),
    );

    let artifacts: Vec<Value> = result
        .artifacts
        .iter()
        .map(|path| {
            serde_json::json!({
                "type": if path.is_dir() { "directory" } else { "file" },
                "path": path.to_string_lossy(),
            })
        })
        .collect();
    serde_json::json!({ "config": make_config, "artifacts": artifacts })
}

/// Extract and normalize hook commands for a given key ("pre" or "post").
/// Supports both a single string and a list of strings.
fn resolve_hooks(hooks: Option<&HashMap<String, serde_yaml::Value>>, key: &str) -> Vec<String> {
    let Some(hooks) = hooks else { return vec![] };
    let Some(value) = hooks.get(key) else {
        return vec![];
    };
    match value {
        serde_yaml::Value::String(cmd) => vec![cmd.clone()],
        serde_yaml::Value::Sequence(seq) => seq
            .iter()
            .filter_map(|v| v.as_str().map(String::from))
            .collect(),
        _ => vec![],
    }
}

/// Executes hook commands with `sh -c`, echoing and streaming their output
/// like Dart's shell executor.
fn run_hooks(hooks: &[String], env: &HashMap<String, String>) -> Result<()> {
    for hook in hooks {
        let mut command = Command::new("sh");
        command.args(["-c", hook]).envs(env);
        let (status, stderr) = run_streaming(&mut command, &format!("sh -c {}", hook))?;
        if !status.success() {
            return Err(anyhow!(
                "Hook failed (exit {}): {}\n{}",
                status.code().unwrap_or(-1),
                hook,
                stderr,
            ));
        }
    }
    Ok(())
}

/// Resolves the packager for a `(platform, target)` pair, covering the same
/// matrix as Dart's `FlutterAppPackager` maker registry. Packagers that read
/// their configuration up front load it from
/// `<packaging_root>/<target>/make_config.yaml` (see
/// [`resolve_packaging_root`]).
pub fn resolve_packager(
    platform: Platform,
    target: &str,
    packaging_root: &Path,
) -> Result<Box<dyn AppPackager + Send + Sync>> {
    if target == "custom" {
        return Ok(Box::new(CustomPackager::from_yaml_file(
            platform,
            &packaging_root.join("custom").join("make_config.yaml"),
        )?));
    }
    match (platform, target) {
        (Platform::Linux | Platform::MacOS | Platform::Web | Platform::Windows, "tar.gz") => {
            Ok(Box::new(TarGzPackager(platform)))
        }
        (Platform::Android, "aab") => Ok(Box::new(AndroidAabPackager)),
        (Platform::Android, "apk") => Ok(Box::new(AndroidApkPackager)),
        (Platform::IOS, "ipa") => Ok(Box::new(IOSIpaPackager)),
        (Platform::Linux, "appimage") => Ok(Box::new(LinuxAppImagePackager)),
        (Platform::Linux, "deb") => Ok(Box::new(LinuxDebPackager)),
        (Platform::Linux, "pacman") => Ok(Box::new(LinuxPacmanPackager)),
        (Platform::Linux, "flatpak") => Ok(Box::new(LinuxFlatpakPackager)),
        (Platform::Linux, "nix") => Ok(Box::new(LinuxNixPackager)),
        (Platform::Linux, "rpm") => Ok(Box::new(LinuxRpmPackager)),
        (Platform::Linux, "zip") => Ok(Box::new(LinuxZipPackager)),
        (Platform::Linux, "direct") => Ok(Box::new(LinuxDirectPackager)),
        (Platform::MacOS, "pkg") => Ok(Box::new(MacOSPkgPackager::from_yaml_file(
            &packaging_root.join("pkg").join("make_config.yaml"),
        )?)),
        (Platform::MacOS, "dmg") => Ok(Box::new(MacOSDmgPackager)),
        (Platform::MacOS, "zip") => Ok(Box::new(MacOSZipPackager)),
        (Platform::Ohos, "app") => Ok(Box::new(OHOSAppPackager)),
        (Platform::Ohos, "hap") => Ok(Box::new(OHOSHapPackager)),
        (Platform::Web, "zip") => Ok(Box::new(WebZipPackager)),
        (Platform::Web, "direct") => Ok(Box::new(WebDirectPackager)),
        (Platform::Windows, "exe") => Ok(Box::new(WindowsExePackager)),
        (Platform::Windows, "msix") => Ok(Box::new(WindowsMsixPackager::default())),
        (Platform::Windows, "zip") => Ok(Box::new(WindowsZipPackager)),
        (Platform::Windows, "direct") => Ok(Box::new(WindowsDirectPackager)),
        (platform, other) => Err(anyhow!(
            "Unsupported package target `{}` for platform `{}`.",
            other,
            platform.as_str(),
        )),
    }
}

/// Whether packaging as `target` produces an installer artifact.
/// Mirrors Dart, where only the `exe` maker sets `isInstaller = true`
/// (reflected in the `-setup` suffix of the default artifact name).
fn is_installer_target(target: &str) -> bool {
    target == "exe"
}

/// Reads `BINARY_NAME` from `linux/CMakeLists.txt`, mirroring Dart's
/// `MakeLinuxPackageConfig.appBinaryName`.
fn linux_binary_name() -> Option<String> {
    let content = std::fs::read_to_string("linux/CMakeLists.txt").ok()?;
    let start = content.find("set(BINARY_NAME \"")? + "set(BINARY_NAME \"".len();
    let rest = &content[start..];
    let end = rest.find('"')?;
    let name = &rest[..end];
    if name.is_empty() {
        None
    } else {
        Some(name.to_string())
    }
}

fn macos_packager(
    target: &str,
    packaging_root: &Path,
) -> Result<Box<dyn AppPackager + Send + Sync>> {
    resolve_packager(Platform::MacOS, target, packaging_root)
}

/// The packaging root of a native Xcode project: the `packaging-dir` build
/// argument, else `packaging/` next to the `project`, else the Flutter
/// layout (see [`resolve_packaging_root`]).
fn native_macos_packaging_root(build_args: &Map<String, Value>) -> PathBuf {
    let arg = |key: &str| build_args.get(key).and_then(Value::as_str).map(Path::new);
    resolve_packaging_root(Platform::MacOS, arg("packaging-dir"), arg("project"))
}

fn ios_packager(target: &str) -> Result<Box<dyn AppPackager + Send + Sync>> {
    match target {
        "ipa" => Ok(Box::new(IOSIpaPackager)),
        other => Err(anyhow!(
            "Unsupported iOS package target: `{}`. Currently supported: ipa",
            other
        )),
    }
}

fn android_packager(target: &str) -> Result<Box<dyn AppPackager + Send + Sync>> {
    match target {
        "aab" => Ok(Box::new(AndroidAabPackager)),
        "apk" => Ok(Box::new(AndroidApkPackager)),
        other => Err(anyhow!(
            "Unsupported Android package target: `{}`. Currently supported: aab, apk",
            other
        )),
    }
}

// ─── Native macOS Xcode project support ───────────────────────────────────

/// Package a native macOS Xcode project into the specified format.
///
/// Unlike `package_flutter_artifact`, this function:
/// - Uses `xcodebuild` to build the `.app` (via `MacOSXcodeAppBuilder`).
/// - Reads app metadata from `Info.plist` in the built `.app`.
/// - Supports all macOS packagers (pkg, dmg, zip).
/// - Reads `<format>/make_config.yaml` from the `packaging-dir` build
///   argument, else `packaging/` next to the `.xcodeproj`, else
///   `macos/packaging/`.
#[allow(clippy::too_many_arguments)]
pub fn package_native_macos_artifact(
    target: &str,
    build_args: Map<String, Value>,
    environment: HashMap<String, String>,
    output: &str,
    artifact_name: Option<String>,
    hooks: Option<&HashMap<String, serde_yaml::Value>>,
) -> Result<Vec<PathBuf>> {
    // Build the Xcode project
    let xcode_builder = MacOSXcodeAppBuilder::default();
    let build = xcode_builder
        .build(
            "macos",
            Some("macos-xcode"),
            build_args.clone(),
            Some(environment.clone()),
        )
        .map_err(|e| anyhow!("Xcode build failed: {}", e))?;
    print_build_result(&build)?;

    // Read metadata from the built .app's Info.plist
    let app_path = build
        .output_files
        .first()
        .ok_or_else(|| anyhow!("No .app bundle produced by Xcode build"))?;

    // Read name, version, build number from Info.plist
    let (app_name, version, build_number) = read_native_macos_metadata(app_path)?;
    let app_version = format!("{}+{}", version, build_number);

    let packaging_root = native_macos_packaging_root(&build_args);
    let package_config = PackageConfig {
        app_name: app_name.clone(),
        app_binary_name: app_name,
        app_version,
        build_mode: "release".to_string(),
        platform: Platform::MacOS,
        flavor: None,
        channel: None,
        artifact_name,
        package_format: target.to_string(),
        is_installer: is_installer_target(target),
        build_output_dir: build.output_directory,
        build_output_files: build.output_files,
        output_dir: PathBuf::from(output),
        packaging_root: Some(packaging_root.clone()),
        environment: environment.clone(),
    };

    let packager = macos_packager(target, &packaging_root)?;
    if !packager.is_supported_on_current_platform() {
        return Err(anyhow!(
            "Packager '{}' is not supported on the current platform",
            target
        ));
    }

    package_with_hooks(packager.as_ref(), &package_config, hooks, environment)
}

/// Read metadata (name, version, build_number) from a built macOS .app bundle.
fn read_native_macos_metadata(app_path: &std::path::Path) -> Result<(String, String, String)> {
    let plist_path = app_path.join("Contents").join("Info.plist");
    if !plist_path.exists() {
        return Err(anyhow!("Info.plist not found at {}", plist_path.display()));
    }

    let name = plutil_read(&plist_path, "CFBundleName")?;
    let version = plutil_read(&plist_path, "CFBundleShortVersionString")
        .unwrap_or_else(|_| "0.1.0".to_string());
    let build_number =
        plutil_read(&plist_path, "CFBundleVersion").unwrap_or_else(|_| "1".to_string());

    Ok((name, version, build_number))
}

/// Extract a value from a plist file using `plutil`.
fn plutil_read(plist_path: &std::path::Path, key: &str) -> Result<String> {
    let out = std::process::Command::new("plutil")
        .args([
            "-extract",
            key,
            "raw",
            "-o",
            "-",
            &plist_path.to_string_lossy(),
        ])
        .output()
        .map_err(|e| anyhow!("plutil: {}", e))?;
    if !out.status.success() {
        return Err(anyhow!("Failed to read `{}` from Info.plist", key));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

// ─── Native iOS Xcode project support ─────────────────────────────────────

/// Package a native iOS Xcode project into the specified format.
///
/// Unlike `package_flutter_artifact`, this function:
/// - Uses `xcodebuild archive` + `xcodebuild -exportArchive` (via `IOSXcodeAppBuilder`).
/// - Reads app metadata from `Info.plist` in the built `.app`.
/// - Supports the ipa packager.
#[allow(clippy::too_many_arguments)]
pub fn package_native_ios_artifact(
    target: &str,
    build_args: Map<String, Value>,
    environment: HashMap<String, String>,
    output: &str,
    artifact_name: Option<String>,
    hooks: Option<&HashMap<String, serde_yaml::Value>>,
) -> Result<Vec<PathBuf>> {
    // Ensure target is ipa
    if target != "ipa" {
        return Err(anyhow!(
            "Native iOS packaging only supports 'ipa' target, got '{}'",
            target
        ));
    }

    // Build and export the iOS app
    let xcode_builder = IOSXcodeAppBuilder::default();
    let build = xcode_builder
        .build(
            "ios",
            Some("ios-xcode"),
            build_args.clone(),
            Some(environment.clone()),
        )
        .map_err(|e| anyhow!("iOS Xcode build failed: {}", e))?;
    print_build_result(&build)?;

    // Read metadata from the built app.
    // First try: find the .app inside the .xcarchive (Products/Applications/<App>.app).
    // Fallback: extract Info.plist from the generated IPA.
    let (app_name, version, build_number) = 'meta: {
        // Try archive path first
        if let Some(archive_path_str) = build_args.get("archive-path").and_then(|v| v.as_str()) {
            let app_dir = std::path::Path::new(archive_path_str)
                .join("Products")
                .join("Applications");
            if let Ok(entries) = std::fs::read_dir(&app_dir) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.extension().is_some_and(|e| e == "app")
                        && let Ok(meta) = read_native_macos_metadata(&path)
                    {
                        break 'meta meta;
                    }
                }
            }
        }
        // Fallback: read from the IPA
        if let Some(ipa_path) = build.output_files.first()
            && let Ok(meta) = read_app_name_from_ipa(ipa_path)
        {
            break 'meta meta;
        }
        ("Runner".to_string(), "0.1.0".to_string(), "1".to_string())
    };

    let app_version = format!("{}+{}", version, build_number);

    let package_config = PackageConfig {
        app_name: app_name.clone(),
        app_binary_name: app_name,
        app_version,
        build_mode: "release".to_string(),
        platform: Platform::IOS,
        flavor: None,
        channel: None,
        artifact_name,
        package_format: target.to_string(),
        is_installer: false,
        build_output_dir: build.output_directory,
        build_output_files: build.output_files,
        output_dir: PathBuf::from(output),
        packaging_root: None,
        environment: environment.clone(),
    };

    let packager = ios_packager(target)?;
    if !packager.is_supported_on_current_platform() {
        return Err(anyhow!(
            "Packager '{}' is not supported on the current platform",
            target
        ));
    }

    package_with_hooks(packager.as_ref(), &package_config, hooks, environment)
}

/// Attempt to read the app name and version from an IPA's embedded Info.plist.
/// Uses `unzip` to extract `Payload/*.app/Info.plist` and `plutil` to parse it.
fn read_app_name_from_ipa(ipa_path: &std::path::Path) -> Result<(String, String, String)> {
    // Create a temporary directory for extraction
    let tmp_dir = std::env::temp_dir().join(format!(
        "fastforge_ipa_{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    std::fs::create_dir_all(&tmp_dir).ok();

    // Extract Info.plist from the IPA
    let status = std::process::Command::new("unzip")
        .args([
            "-o",
            &ipa_path.to_string_lossy(),
            "Payload/*.app/Info.plist",
            "-d",
            &tmp_dir.to_string_lossy(),
        ])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map_err(|e| anyhow!("unzip failed: {}", e))?;

    if !status.success() {
        return Err(anyhow!("Failed to extract Info.plist from IPA"));
    }

    // Find the extracted Info.plist
    let find_result = std::process::Command::new("find")
        .args([&tmp_dir.to_string_lossy(), "-name", "Info.plist"])
        .output()
        .map_err(|e| anyhow!("find failed: {}", e))?;
    let plist_path_str = String::from_utf8_lossy(&find_result.stdout)
        .lines()
        .next()
        .map(|s| s.to_string());

    let plist_path = match plist_path_str {
        Some(p) => std::path::PathBuf::from(p),
        None => {
            std::fs::remove_dir_all(&tmp_dir).ok();
            return Err(anyhow!("No Info.plist found in IPA"));
        }
    };

    let name = plutil_read(&plist_path, "CFBundleName").unwrap_or_else(|_| "Runner".to_string());
    let version = plutil_read(&plist_path, "CFBundleShortVersionString")
        .unwrap_or_else(|_| "0.1.0".to_string());
    let build_number =
        plutil_read(&plist_path, "CFBundleVersion").unwrap_or_else(|_| "1".to_string());

    // Clean up
    std::fs::remove_dir_all(&tmp_dir).ok();

    Ok((name, version, build_number))
}

// ─── CrossXcodeBuild (crossswift/crossswift) project support ─────────────────

/// Whether a non-Flutter project targeting `platform` should be built with
/// CrossXcodeBuild (`crossswift/crossswift`) instead of Gradle/.NET.
pub(crate) fn is_cross_xcode_project(build_args: &Map<String, Value>, platform: Platform) -> bool {
    is_cross_xcode_project_in(build_args, platform, Path::new("."))
}

fn is_cross_xcode_project_in(
    build_args: &Map<String, Value>,
    platform: Platform,
    root: &Path,
) -> bool {
    if !matches!(
        platform,
        Platform::Windows | Platform::Linux | Platform::Web | Platform::Android | Platform::Ohos
    ) {
        return false;
    }

    if let Some(project) = build_args.get("project").and_then(Value::as_str)
        && let Some(ext) = Path::new(project)
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
    {
        if ext == "xcodeproj" {
            return true;
        }
        if matches!(ext.as_str(), "csproj" | "fsproj" | "vbproj" | "sln") {
            return false;
        }
    }

    if let Some(workspace) = build_args.get("workspace").and_then(Value::as_str)
        && Path::new(workspace)
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("xcworkspace"))
    {
        return true;
    }

    if [
        "crossswift-path",
        "nativeapi-path",
        "xcodebuild-path",
        "crossxcodebuild-path",
        "crossxcodebuild-version",
        "scheme",
        "xcode-target",
    ]
    .iter()
    .any(|key| build_args.contains_key(*key))
    {
        return true;
    }

    let extensions: Vec<String> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            e.path()
                .extension()
                .map(|ext| ext.to_string_lossy().to_ascii_lowercase())
        })
        .collect();

    if !extensions
        .iter()
        .any(|ext| matches!(ext.as_str(), "xcodeproj" | "xcworkspace"))
    {
        return false;
    }

    match platform {
        Platform::Windows => !extensions
            .iter()
            .any(|ext| matches!(ext.as_str(), "csproj" | "fsproj" | "vbproj" | "sln")),
        Platform::Android => {
            !root.join("gradlew").is_file()
                && !root.join("app/build.gradle").is_file()
                && !root.join("app/build.gradle.kts").is_file()
        }
        Platform::Linux | Platform::Web | Platform::Ohos => true,
        Platform::MacOS | Platform::IOS => false,
    }
}

/// Package an Xcode project for a non-Apple platform (`windows`, `linux`,
/// `web`, `android`, `ohos`) using CrossXcodeBuild (`crossswift/crossswift`).
#[allow(clippy::too_many_arguments)]
fn package_cross_xcode_artifact_with_cache(
    platform_str: &str,
    target: &str,
    build_args: Map<String, Value>,
    environment: HashMap<String, String>,
    output: &str,
    artifact_name: Option<String>,
    hooks: Option<&HashMap<String, serde_yaml::Value>>,
    cached_build: &mut Option<(BuildResult, CrossXcodeProjectMetadata)>,
) -> Result<Vec<PathBuf>> {
    let platform = Platform::from_str(platform_str)
        .map_err(|e| anyhow!("Invalid platform '{}': {}", platform_str, e))?;

    match (platform, target) {
        (Platform::Android, "aab") => {
            return Err(anyhow!(
                "CrossXcodeBuild for Android produces APKs; 'aab' is not supported"
            ));
        }
        (Platform::Ohos, "app") => {
            return Err(anyhow!(
                "CrossXcodeBuild for HarmonyOS produces HAPs; 'app' is not supported"
            ));
        }
        _ => {}
    }

    let arg = |key: &str| build_args.get(key).and_then(Value::as_str).map(Path::new);
    let packaging_root = resolve_packaging_root(
        platform,
        arg("packaging-dir"),
        arg("project").or_else(|| arg("workspace")),
    );

    let packager = resolve_packager(platform, target, &packaging_root)?;
    let cross_builder = CrossXcodeBuilder::new(platform);
    if !cross_builder.is_supported_on_current_platform() {
        return Err(anyhow!(
            "CrossXcodeBuild for '{}' is not supported on the current platform",
            platform.as_str()
        ));
    }
    if !packager.is_supported_on_current_platform() {
        return Err(anyhow!(
            "Packager '{}' is not supported on the current platform",
            target
        ));
    }

    let (build, metadata) = if let Some(cached) = cached_build.as_ref() {
        log::info!(
            "Reusing cached CrossXcodeBuild output at {}",
            cached.0.output_directory.display()
        );
        cached.clone()
    } else {
        let built = CrossXcodeAppBuilder
            .build_with_metadata(
                platform_str,
                Some(target),
                build_args.clone(),
                Some(environment.clone()),
            )
            .map_err(|e| anyhow!("CrossXcodeBuild failed: {}", e))?;
        print_build_result(&built.0)?;
        *cached_build = Some(built.clone());
        built
    };

    let build_mode = build_args
        .get("configuration")
        .and_then(Value::as_str)
        .filter(|c| c.eq_ignore_ascii_case("debug"))
        .map(|_| "debug")
        .unwrap_or("release")
        .to_string();

    let package_config = PackageConfig {
        app_name: metadata.product_name.clone(),
        app_binary_name: metadata.executable_name.clone(),
        app_version: metadata.app_version(),
        build_mode,
        platform,
        flavor: None,
        channel: None,
        artifact_name,
        package_format: if target == "direct" {
            String::new()
        } else {
            target.to_string()
        },
        is_installer: is_installer_target(target),
        build_output_dir: build.output_directory,
        build_output_files: build.output_files,
        output_dir: PathBuf::from(output),
        packaging_root: Some(packaging_root),
        environment: environment.clone(),
    };

    package_with_hooks(packager.as_ref(), &package_config, hooks, environment)
}

// ─── Native Android project support ───────────────────────────────────

/// Package a native Android project into the specified format.
///
/// Uses `GradleAppBuilder` to run `./gradlew` tasks and reads app metadata
/// from `app/build.gradle.kts`.
#[allow(clippy::too_many_arguments)]
pub fn package_native_android_artifact(
    target: &str,
    build_args: Map<String, Value>,
    environment: HashMap<String, String>,
    output: &str,
    artifact_name: Option<String>,
    hooks: Option<&HashMap<String, serde_yaml::Value>>,
) -> Result<Vec<PathBuf>> {
    if target != "aab" && target != "apk" {
        return Err(anyhow!(
            "Native Android packaging only supports 'aab' and 'apk' targets, got '{}'",
            target
        ));
    }

    let gradle_builder = GradleAppBuilder::default();
    let build = gradle_builder
        .build(
            "gradle-android",
            Some(target),
            build_args.clone(),
            Some(environment.clone()),
        )
        .map_err(|e| anyhow!("Gradle build failed: {}", e))?;
    print_build_result(&build)?;

    // Read metadata from app/build.gradle.kts
    let version_info = read_android_metadata()?;
    let app_version = format!("{}+{}", version_info.1, version_info.2);

    let package_config = PackageConfig {
        app_name: version_info.0.clone(),
        app_binary_name: version_info.0,
        app_version,
        build_mode: "release".to_string(),
        platform: Platform::Android,
        flavor: None,
        channel: None,
        artifact_name,
        package_format: target.to_string(),
        is_installer: false,
        build_output_dir: build.output_directory,
        build_output_files: build.output_files,
        output_dir: PathBuf::from(output),
        packaging_root: None,
        environment: environment.clone(),
    };

    let packager = android_packager(target)?;
    if !packager.is_supported_on_current_platform() {
        return Err(anyhow!(
            "Packager '{}' is not supported on the current platform",
            target
        ));
    }

    package_with_hooks(packager.as_ref(), &package_config, hooks, environment)
}

/// Read app name and version info from `app/build.gradle.kts`.
fn read_android_metadata() -> Result<(String, String, String)> {
    let content = std::fs::read_to_string("app/build.gradle.kts")
        .context("Failed to read app/build.gradle.kts")?;

    let application_id = content
        .lines()
        .find_map(|line| {
            let trimmed = line.trim();
            if trimmed.starts_with("applicationId") {
                trimmed
                    .split('=')
                    .nth(1)
                    .map(|s| s.trim().trim_matches('"').to_string())
            } else {
                None
            }
        })
        .unwrap_or_else(|| "app".to_string());

    let version_name = content
        .lines()
        .find_map(|line| {
            let trimmed = line.trim();
            if trimmed.starts_with("versionName") {
                trimmed
                    .split('=')
                    .nth(1)
                    .map(|s| s.trim().trim_matches('"').to_string())
            } else {
                None
            }
        })
        .unwrap_or_else(|| "0.1.0".to_string());

    let version_code = content
        .lines()
        .find_map(|line| {
            let trimmed = line.trim();
            if trimmed.starts_with("versionCode") {
                trimmed.split('=').nth(1).map(|s| s.trim().to_string())
            } else {
                None
            }
        })
        .unwrap_or_else(|| "1".to_string());

    Ok((application_id, version_name, version_code))
}

// ─── Native Windows (.NET) project support ────────────────────────────────

/// Package a native Windows .NET project (WinUI 3, WPF, WinForms, console)
/// into the specified format.
///
/// - Validates the format before building, then runs `dotnet publish` (via
///   `DotnetAppBuilder`) and packages the publish directory.
/// - Reads the app name from the project file and the version from the
///   project's `Package.appxmanifest` (`Identity Version`), else `<Version>`.
/// - `msix` adapts the project's `Package.appxmanifest` when there is no raw
///   `.fastforge/packaging/windows/msix/AppxManifest.xml`.
#[allow(clippy::too_many_arguments)]
pub fn package_native_windows_artifact(
    target: &str,
    build_args: Map<String, Value>,
    environment: HashMap<String, String>,
    output: &str,
    artifact_name: Option<String>,
    hooks: Option<&HashMap<String, serde_yaml::Value>>,
) -> Result<Vec<PathBuf>> {
    let project = DotnetProject::from_config(&BuildConfig::new(build_args.clone()))
        .map_err(|e| anyhow!("{}", e))?;
    let manifest = project
        .manifest_path
        .as_deref()
        .map(AppxManifest::load)
        .transpose()
        .map_err(|e| anyhow!("{}", e))?;

    let packager: Box<dyn AppPackager + Send + Sync> = if target == "msix" {
        Box::new(WindowsMsixPackager {
            manifest_source: project.manifest_path.clone(),
            ..Default::default()
        })
    } else {
        resolve_packager(
            Platform::Windows,
            target,
            &default_packaging_root(Platform::Windows),
        )?
    };
    if !packager.is_supported_on_current_platform() {
        return Err(anyhow!(
            "Packager '{}' is not supported on the current platform",
            target
        ));
    }

    let build = DotnetAppBuilder::default()
        .build(
            "windows",
            Some("windows-dotnet"),
            build_args,
            Some(environment.clone()),
        )
        .map_err(|e| anyhow!(".NET build failed: {}", e))?;
    print_build_result(&build)?;

    let app_version = native_windows_version(&project, manifest.as_ref());
    let package_config = PackageConfig {
        app_name: project.name.clone(),
        app_binary_name: project.assembly_name.clone(),
        app_version,
        build_mode: "release".to_string(),
        platform: Platform::Windows,
        flavor: None,
        channel: None,
        artifact_name,
        package_format: if target == "direct" {
            String::new()
        } else {
            target.to_string()
        },
        is_installer: is_installer_target(target),
        build_output_dir: build.output_directory,
        build_output_files: build.output_files,
        output_dir: PathBuf::from(output),
        packaging_root: None,
        environment: environment.clone(),
    };

    package_with_hooks(packager.as_ref(), &package_config, hooks, environment)
}

/// The app version of a native Windows project: the manifest's
/// `Identity Version` (`a.b.c.d` → `a.b.c+d`, `a.b.c` when `d` is 0), else
/// the project's `<Version>`, else `1.0.0`.
fn native_windows_version(project: &DotnetProject, manifest: Option<&AppxManifest>) -> String {
    manifest
        .and_then(AppxManifest::app_version)
        .or_else(|| project.version.clone())
        .unwrap_or_else(|| "1.0.0".to_string())
}

// ─── Unified native project routing & standalone desktop builders ─────────

/// Routes a non-Flutter project to the appropriate native builder (Cargo, Go,
/// Xcode, CrossXcodeBuild, Gradle, or .NET) for `platform_str` and packages
/// the result as `target`. Shared by `fastforge package` and the workflow
/// `fastforgedev/actions/package` action.
#[allow(clippy::too_many_arguments)]
pub fn package_native_artifact(
    platform_str: &str,
    target: &str,
    build_args: Map<String, Value>,
    environment: HashMap<String, String>,
    output: &str,
    artifact_name: Option<String>,
    hooks: Option<&HashMap<String, serde_yaml::Value>>,
) -> Result<Vec<PathBuf>> {
    let mut cached = None;
    package_native_artifact_with_cache(
        platform_str,
        target,
        build_args,
        environment,
        output,
        artifact_name,
        hooks,
        &mut cached,
    )
}

#[allow(clippy::too_many_arguments)]
fn package_native_artifact_with_cache(
    platform_str: &str,
    target: &str,
    build_args: Map<String, Value>,
    environment: HashMap<String, String>,
    output: &str,
    artifact_name: Option<String>,
    hooks: Option<&HashMap<String, serde_yaml::Value>>,
    cached_cross_xcode_build: &mut Option<(BuildResult, CrossXcodeProjectMetadata)>,
) -> Result<Vec<PathBuf>> {
    match platform_str {
        "macos" => {
            if is_cargo_project(&build_args) {
                log::info!("Detected Cargo/Rust project for macOS");
                package_cargo_artifact(
                    "macos",
                    target,
                    build_args,
                    environment,
                    output,
                    artifact_name,
                    hooks,
                )
            } else if is_go_project(&build_args) {
                log::info!("Detected Go project for macOS");
                package_go_artifact(
                    "macos",
                    target,
                    build_args,
                    environment,
                    output,
                    artifact_name,
                    hooks,
                )
            } else if is_electron_project_args(&build_args) {
                log::info!("Detected Electron project for macOS");
                package_electron_artifact(
                    "macos",
                    target,
                    build_args,
                    environment,
                    output,
                    artifact_name,
                    hooks,
                )
            } else if is_kmp_desktop_project_args(&build_args) {
                log::info!("Detected Kotlin Multiplatform project for macOS");
                package_kmp_desktop_artifact(
                    "macos",
                    target,
                    build_args,
                    environment,
                    output,
                    artifact_name,
                    hooks,
                )
            } else {
                log::info!("Detected native macOS Xcode project");
                package_native_macos_artifact(
                    target,
                    build_args,
                    environment,
                    output,
                    artifact_name,
                    hooks,
                )
            }
        }
        "ios" => {
            if is_react_native_project_args(&build_args) {
                log::info!("Detected React Native project for iOS");
                package_react_native_ios_artifact(
                    target,
                    build_args,
                    environment,
                    output,
                    artifact_name,
                    hooks,
                )
            } else if is_kmp_project_args(&build_args) {
                log::info!("Detected Kotlin Multiplatform project for iOS");
                package_kmp_ios_artifact(
                    target,
                    build_args,
                    environment,
                    output,
                    artifact_name,
                    hooks,
                )
            } else {
                log::info!("Detected native iOS Xcode project");
                package_native_ios_artifact(
                    target,
                    build_args,
                    environment,
                    output,
                    artifact_name,
                    hooks,
                )
            }
        }
        "android" => {
            if is_cross_xcode_project(&build_args, Platform::Android) {
                log::info!("Detected Xcode project for Android via CrossXcodeBuild");
                package_cross_xcode_artifact_with_cache(
                    "android",
                    target,
                    build_args,
                    environment,
                    output,
                    artifact_name,
                    hooks,
                    cached_cross_xcode_build,
                )
            } else if is_react_native_project_args(&build_args) {
                log::info!("Detected React Native project for Android");
                package_react_native_android_artifact(
                    target,
                    build_args,
                    environment,
                    output,
                    artifact_name,
                    hooks,
                )
            } else if is_kmp_project_args(&build_args) {
                log::info!("Detected Kotlin Multiplatform project for Android");
                package_kmp_android_artifact(
                    target,
                    build_args,
                    environment,
                    output,
                    artifact_name,
                    hooks,
                )
            } else {
                log::info!("Detected native Android project");
                package_native_android_artifact(
                    target,
                    build_args,
                    environment,
                    output,
                    artifact_name,
                    hooks,
                )
            }
        }
        "windows" => {
            if is_cross_xcode_project(&build_args, Platform::Windows) {
                log::info!("Detected Xcode project for Windows via CrossXcodeBuild");
                package_cross_xcode_artifact_with_cache(
                    "windows",
                    target,
                    build_args,
                    environment,
                    output,
                    artifact_name,
                    hooks,
                    cached_cross_xcode_build,
                )
            } else if is_cargo_project(&build_args) {
                log::info!("Detected Cargo/Rust project for Windows");
                package_cargo_artifact(
                    "windows",
                    target,
                    build_args,
                    environment,
                    output,
                    artifact_name,
                    hooks,
                )
            } else if is_go_project(&build_args) {
                log::info!("Detected Go project for Windows");
                package_go_artifact(
                    "windows",
                    target,
                    build_args,
                    environment,
                    output,
                    artifact_name,
                    hooks,
                )
            } else if is_electron_project_args(&build_args) {
                log::info!("Detected Electron project for Windows");
                package_electron_artifact(
                    "windows",
                    target,
                    build_args,
                    environment,
                    output,
                    artifact_name,
                    hooks,
                )
            } else if is_kmp_desktop_project_args(&build_args) {
                log::info!("Detected Kotlin Multiplatform project for Windows");
                package_kmp_desktop_artifact(
                    "windows",
                    target,
                    build_args,
                    environment,
                    output,
                    artifact_name,
                    hooks,
                )
            } else {
                log::info!("Detected native Windows .NET project");
                package_native_windows_artifact(
                    target,
                    build_args,
                    environment,
                    output,
                    artifact_name,
                    hooks,
                )
            }
        }
        "linux" | "web" | "ohos" => {
            let parsed = Platform::from_str(platform_str)
                .map_err(|e| anyhow!("Invalid platform '{}': {}", platform_str, e))?;
            if is_cross_xcode_project(&build_args, parsed) {
                log::info!(
                    "Detected Xcode project for {} via CrossXcodeBuild",
                    platform_str
                );
                package_cross_xcode_artifact_with_cache(
                    platform_str,
                    target,
                    build_args,
                    environment,
                    output,
                    artifact_name,
                    hooks,
                    cached_cross_xcode_build,
                )
            } else if parsed == Platform::Linux && is_cargo_project(&build_args) {
                log::info!("Detected Cargo/Rust project for Linux");
                package_cargo_artifact(
                    "linux",
                    target,
                    build_args,
                    environment,
                    output,
                    artifact_name,
                    hooks,
                )
            } else if parsed == Platform::Linux && is_go_project(&build_args) {
                log::info!("Detected Go project for Linux");
                package_go_artifact(
                    "linux",
                    target,
                    build_args,
                    environment,
                    output,
                    artifact_name,
                    hooks,
                )
            } else if parsed == Platform::Linux && is_electron_project_args(&build_args) {
                log::info!("Detected Electron project for Linux");
                package_electron_artifact(
                    "linux",
                    target,
                    build_args,
                    environment,
                    output,
                    artifact_name,
                    hooks,
                )
            } else if parsed == Platform::Linux && is_kmp_desktop_project_args(&build_args) {
                log::info!("Detected Kotlin Multiplatform project for Linux");
                package_kmp_desktop_artifact(
                    "linux",
                    target,
                    build_args,
                    environment,
                    output,
                    artifact_name,
                    hooks,
                )
            } else {
                Err(anyhow!(
                    "No supported project found for `{}`: expected a Flutter, Kotlin Multiplatform (Gradle), Cargo/Go/Electron (desktop), or Xcode (CrossXcodeBuild) project.",
                    platform_str
                ))
            }
        }
        other => Err(anyhow!(
            "No supported project found for `{}`: currently only Flutter projects are supported for this platform.",
            other
        )),
    }
}

/// Whether the current project (or explicit `manifest-path` argument) is a
/// Cargo project and the caller did not explicitly target an Xcode or .NET
/// project via `project`/`workspace`.
pub fn is_cargo_project(build_args: &Map<String, Value>) -> bool {
    if build_args.contains_key("manifest-path") {
        return true;
    }
    if build_args.contains_key("project") || build_args.contains_key("workspace") {
        return false;
    }
    Path::new("Cargo.toml").is_file()
}

/// Whether the current project (or explicit `mod-file` argument) is a Go
/// module project and the caller did not explicitly target an Xcode or .NET
/// project via `project`/`workspace`.
pub fn is_go_project(build_args: &Map<String, Value>) -> bool {
    if build_args.contains_key("mod-file") {
        return true;
    }
    if build_args.contains_key("project") || build_args.contains_key("workspace") {
        return false;
    }
    Path::new("go.mod").is_file()
}

/// Whether the current project (or explicit `package-json` argument) is an
/// Electron project and the caller did not explicitly target an Xcode or .NET
/// project via `project`/`workspace`.
pub fn is_electron_project_args(build_args: &Map<String, Value>) -> bool {
    if build_args.contains_key("project") || build_args.contains_key("workspace") {
        return false;
    }
    let dir = build_args
        .get("package-json")
        .and_then(Value::as_str)
        .map(|p| {
            Path::new(p)
                .parent()
                .filter(|d| !d.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."))
                .to_path_buf()
        })
        .unwrap_or_else(|| PathBuf::from("."));
    is_electron_project(&dir)
}

/// Whether the current directory is a Kotlin Multiplatform (Gradle) project.
pub fn is_kmp_project_args(_build_args: &Map<String, Value>) -> bool {
    is_kmp_project(Path::new("."))
}

/// Whether the current directory is a Kotlin Multiplatform desktop project and
/// the caller did not explicitly pass an Xcode or .NET `project`/`workspace`
/// argument (without KMP `module`/`task`).
fn is_kmp_desktop_project_args(build_args: &Map<String, Value>) -> bool {
    if (build_args.contains_key("project") || build_args.contains_key("workspace"))
        && !build_args.contains_key("module")
        && !build_args.contains_key("task")
    {
        return false;
    }
    is_kmp_project(Path::new("."))
}

/// Whether the current project (or explicit `package-json` argument) is a
/// React Native project.
pub fn is_react_native_project_args(build_args: &Map<String, Value>) -> bool {
    let dir = build_args
        .get("package-json")
        .and_then(Value::as_str)
        .map(|p| {
            Path::new(p)
                .parent()
                .filter(|d| !d.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."))
                .to_path_buf()
        })
        .unwrap_or_else(|| PathBuf::from("."));
    is_react_native_project(&dir)
}

/// Shared packaging pipeline for standalone desktop builders (Cargo, Go, etc.)
/// that produce a staged `(BuildResult, DesktopAppMeta)`.
#[allow(clippy::too_many_arguments)]
fn package_staged_desktop_artifact<F>(
    platform_str: &str,
    target: &str,
    environment: HashMap<String, String>,
    output: &str,
    artifact_name: Option<String>,
    hooks: Option<&HashMap<String, serde_yaml::Value>>,
    build_fn: F,
) -> Result<Vec<PathBuf>>
where
    F: FnOnce(Platform, HashMap<String, String>) -> Result<(BuildResult, DesktopAppMeta)>,
{
    let platform = Platform::from_str(platform_str)
        .map_err(|e| anyhow!("Invalid platform '{}': {}", platform_str, e))?;

    let packager = resolve_packager(platform, target, &default_packaging_root(platform))?;
    if !packager.is_supported_on_current_platform() {
        return Err(anyhow!(
            "Packager '{}' is not supported on the current platform",
            target
        ));
    }

    let (build, meta) = build_fn(platform, environment.clone())?;
    print_build_result(&build)?;

    let package_config = PackageConfig {
        app_name: meta.app_name,
        app_binary_name: meta.binary_name,
        app_version: meta.version,
        build_mode: "release".to_string(),
        platform,
        flavor: None,
        channel: None,
        artifact_name,
        package_format: if target == "direct" {
            String::new()
        } else {
            target.to_string()
        },
        is_installer: is_installer_target(target),
        build_output_dir: build.output_directory,
        build_output_files: build.output_files,
        output_dir: PathBuf::from(output),
        packaging_root: None,
        environment: environment.clone(),
    };

    package_with_hooks(packager.as_ref(), &package_config, hooks, environment)
}

/// Package a native Cargo / Rust desktop application (such as a GPUI app)
/// into the specified format for macOS, Windows, or Linux.
#[allow(clippy::too_many_arguments)]
pub fn package_cargo_artifact(
    platform_str: &str,
    target: &str,
    build_args: Map<String, Value>,
    environment: HashMap<String, String>,
    output: &str,
    artifact_name: Option<String>,
    hooks: Option<&HashMap<String, serde_yaml::Value>>,
) -> Result<Vec<PathBuf>> {
    package_staged_desktop_artifact(
        platform_str,
        target,
        environment,
        output,
        artifact_name,
        hooks,
        |platform, env| {
            let (build, project) = CargoAppBuilder
                .build(platform, build_args, Some(env))
                .map_err(|e| anyhow!("Cargo build failed: {}", e))?;
            Ok((build, project.desktop_meta()))
        },
    )
}

/// Package a native Go desktop application (such as a Fyne, Gio, Wails, or
/// Ebitengine app) into the specified format for macOS, Windows, or Linux.
#[allow(clippy::too_many_arguments)]
pub fn package_go_artifact(
    platform_str: &str,
    target: &str,
    build_args: Map<String, Value>,
    environment: HashMap<String, String>,
    output: &str,
    artifact_name: Option<String>,
    hooks: Option<&HashMap<String, serde_yaml::Value>>,
) -> Result<Vec<PathBuf>> {
    package_staged_desktop_artifact(
        platform_str,
        target,
        environment,
        output,
        artifact_name,
        hooks,
        |platform, env| {
            let (build, project) = GoAppBuilder
                .build(platform, build_args, Some(env))
                .map_err(|e| anyhow!("Go build failed: {}", e))?;
            Ok((build, project.desktop_meta()))
        },
    )
}

/// Package an Electron desktop application into the specified format for
/// macOS, Windows, or Linux.
#[allow(clippy::too_many_arguments)]
pub fn package_electron_artifact(
    platform_str: &str,
    target: &str,
    build_args: Map<String, Value>,
    environment: HashMap<String, String>,
    output: &str,
    artifact_name: Option<String>,
    hooks: Option<&HashMap<String, serde_yaml::Value>>,
) -> Result<Vec<PathBuf>> {
    package_staged_desktop_artifact(
        platform_str,
        target,
        environment,
        output,
        artifact_name,
        hooks,
        |platform, env| {
            let (build, project) = ElectronAppBuilder
                .build(platform, build_args, Some(env))
                .map_err(|e| anyhow!("Electron build failed: {}", e))?;
            Ok((build, project.desktop_meta()))
        },
    )
}

/// Package a Kotlin Multiplatform (Compose Multiplatform) desktop application
/// into the specified format for macOS, Windows, or Linux.
#[allow(clippy::too_many_arguments)]
pub fn package_kmp_desktop_artifact(
    platform_str: &str,
    target: &str,
    build_args: Map<String, Value>,
    environment: HashMap<String, String>,
    output: &str,
    artifact_name: Option<String>,
    hooks: Option<&HashMap<String, serde_yaml::Value>>,
) -> Result<Vec<PathBuf>> {
    package_staged_desktop_artifact(
        platform_str,
        target,
        environment,
        output,
        artifact_name,
        hooks,
        |platform, env| {
            KmpAppBuilder
                .build_desktop(platform, build_args, Some(env))
                .map_err(|e| anyhow!("KMP desktop build failed: {}", e))
        },
    )
}

/// Package a Kotlin Multiplatform Android application (`apk` or `aab`).
#[allow(clippy::too_many_arguments)]
pub fn package_kmp_android_artifact(
    target: &str,
    build_args: Map<String, Value>,
    environment: HashMap<String, String>,
    output: &str,
    artifact_name: Option<String>,
    hooks: Option<&HashMap<String, serde_yaml::Value>>,
) -> Result<Vec<PathBuf>> {
    if target != "aab" && target != "apk" {
        return Err(anyhow!(
            "Kotlin Multiplatform Android packaging only supports 'aab' and 'apk' targets, got '{}'",
            target
        ));
    }

    let packager = android_packager(target)?;
    if !packager.is_supported_on_current_platform() {
        return Err(anyhow!(
            "Packager '{}' is not supported on the current platform",
            target
        ));
    }

    let flavor = build_args
        .get("flavor")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);
    let build_mode = BuildConfig::new(build_args.clone())
        .mode()
        .as_str()
        .to_string();

    let (build, _project, metadata) = KmpAppBuilder
        .build_android(target, build_args, Some(environment.clone()))
        .map_err(|e| anyhow!("KMP Android build failed: {}", e))?;
    print_build_result(&build)?;

    let app_version = format!("{}+{}", metadata.version_name, metadata.version_code);
    let package_config = PackageConfig {
        app_name: metadata.application_id.clone(),
        app_binary_name: metadata.application_id,
        app_version,
        build_mode,
        platform: Platform::Android,
        flavor,
        channel: None,
        artifact_name,
        package_format: target.to_string(),
        is_installer: false,
        build_output_dir: build.output_directory,
        build_output_files: build.output_files,
        output_dir: PathBuf::from(output),
        packaging_root: None,
        environment: environment.clone(),
    };

    package_with_hooks(packager.as_ref(), &package_config, hooks, environment)
}

/// Package a Kotlin Multiplatform iOS application (`ipa` or `custom`).
///
/// Assembles the KMP iOS XCFramework via `GradleKmpIosFrameworkBuilder`
/// (unless `skip-framework` is set), then archives and exports the iOS Xcode
/// host project (`iosApp/*.xcworkspace` / `*.xcodeproj` or explicit
/// `workspace`/`project` build args) into an IPA.
#[allow(clippy::too_many_arguments)]
pub fn package_kmp_ios_artifact(
    target: &str,
    mut build_args: Map<String, Value>,
    environment: HashMap<String, String>,
    output: &str,
    artifact_name: Option<String>,
    hooks: Option<&HashMap<String, serde_yaml::Value>>,
) -> Result<Vec<PathBuf>> {
    let packager = resolve_packager(
        Platform::IOS,
        target,
        &default_packaging_root(Platform::IOS),
    )?;
    if !packager.is_supported_on_current_platform() {
        return Err(anyhow!(
            "Packager '{}' is not supported on the current platform",
            target
        ));
    }

    let skip_framework = build_args.get("skip-framework").is_some_and(|v| match v {
        Value::Bool(b) => *b,
        Value::String(s) => s.eq_ignore_ascii_case("true"),
        _ => false,
    });

    let mut detected_project = None;
    if !skip_framework || target == "custom" {
        let (framework_build, project) = KmpAppBuilder
            .build_ios_framework(build_args.clone(), Some(environment.clone()))
            .map_err(|e| anyhow!("KMP iOS framework build failed: {}", e))?;
        print_build_result(&framework_build)?;
        if target == "custom" {
            let package_config = PackageConfig {
                app_name: project.root_name.clone(),
                app_binary_name: project.root_name,
                app_version: "1.0.0+1".to_string(),
                build_mode: framework_build.config.mode().as_str().to_string(),
                platform: Platform::IOS,
                flavor: None,
                channel: None,
                artifact_name,
                package_format: target.to_string(),
                is_installer: false,
                build_output_dir: framework_build.output_directory,
                build_output_files: framework_build.output_files,
                output_dir: PathBuf::from(output),
                packaging_root: None,
                environment: environment.clone(),
            };
            return package_with_hooks(packager.as_ref(), &package_config, hooks, environment);
        }
        detected_project = Some(project);
    }

    // If caller did not specify `workspace` or `project`, auto-discover the
    // KMP iOS Xcode project under `iosApp/` (or `ios/`).
    if !build_args.contains_key("workspace") && !build_args.contains_key("project") {
        let ios_dir = detected_project
            .and_then(|p| p.ios_app_dir)
            .or_else(|| {
                fastforge_engine::builder::KmpProject::detect(Path::new("."))
                    .ok()
                    .and_then(|p| p.ios_app_dir)
            })
            .ok_or_else(|| {
                anyhow!(
                    "KMP iOS `ipa` packaging requires an Xcode host project in `iosApp/` (or explicit `workspace`/`project` in build-args)."
                )
            })?;
        if let Some((key, container)) = discover_xcode_container_in(&ios_dir) {
            build_args.insert(
                key.to_string(),
                Value::String(container.to_string_lossy().into_owned()),
            );
        }
    }

    package_native_ios_artifact(
        target,
        build_args,
        environment,
        output,
        artifact_name,
        hooks,
    )
}

fn discover_xcode_container_in(dir: &Path) -> Option<(&'static str, PathBuf)> {
    let mut workspaces = Vec::new();
    let mut projects = Vec::new();
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let path = entry.path();
        if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            if ext.eq_ignore_ascii_case("xcworkspace") {
                workspaces.push(path);
            } else if ext.eq_ignore_ascii_case("xcodeproj") {
                projects.push(path);
            }
        }
    }
    workspaces.sort();
    projects.sort();
    if let Some(ws) = workspaces.into_iter().next() {
        return Some(("workspace", ws));
    }
    projects.into_iter().next().map(|p| ("project", p))
}

/// Package a React Native Android application (`apk` or `aab`).
#[allow(clippy::too_many_arguments)]
pub fn package_react_native_android_artifact(
    target: &str,
    build_args: Map<String, Value>,
    environment: HashMap<String, String>,
    output: &str,
    artifact_name: Option<String>,
    hooks: Option<&HashMap<String, serde_yaml::Value>>,
) -> Result<Vec<PathBuf>> {
    if target != "aab" && target != "apk" {
        return Err(anyhow!(
            "React Native Android packaging only supports 'aab' and 'apk' targets, got '{}'",
            target
        ));
    }

    let packager = android_packager(target)?;
    if !packager.is_supported_on_current_platform() {
        return Err(anyhow!(
            "Packager '{}' is not supported on the current platform",
            target
        ));
    }

    let flavor = build_args
        .get("flavor")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);
    let build_mode = BuildConfig::new(build_args.clone())
        .mode()
        .as_str()
        .to_string();

    let (build, _project, metadata) = ReactNativeAppBuilder
        .build_android(target, build_args.clone(), Some(environment.clone()))
        .map_err(|e| anyhow!("React Native Android build failed: {}", e))?;
    print_build_result(&build)?;

    let version_name = build_args
        .get("build-name")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&metadata.version_name);
    let version_code = build_args
        .get("build-number")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&metadata.version_code);
    let app_version = format!("{version_name}+{version_code}");

    let package_config = PackageConfig {
        app_name: metadata.application_id.clone(),
        app_binary_name: metadata.application_id,
        app_version,
        build_mode,
        platform: Platform::Android,
        flavor,
        channel: None,
        artifact_name,
        package_format: target.to_string(),
        is_installer: false,
        build_output_dir: build.output_directory,
        build_output_files: build.output_files,
        output_dir: PathBuf::from(output),
        packaging_root: None,
        environment: environment.clone(),
    };

    package_with_hooks(packager.as_ref(), &package_config, hooks, environment)
}

/// Package a React Native iOS application (`ipa`).
#[allow(clippy::too_many_arguments)]
pub fn package_react_native_ios_artifact(
    target: &str,
    build_args: Map<String, Value>,
    environment: HashMap<String, String>,
    output: &str,
    artifact_name: Option<String>,
    hooks: Option<&HashMap<String, serde_yaml::Value>>,
) -> Result<Vec<PathBuf>> {
    if target != "ipa" {
        return Err(anyhow!(
            "React Native iOS packaging only supports 'ipa' target, got '{}'",
            target
        ));
    }

    let packager = ios_packager(target)?;
    if !packager.is_supported_on_current_platform() {
        return Err(anyhow!(
            "Packager '{}' is not supported on the current platform",
            target
        ));
    }

    let (build, project) = ReactNativeAppBuilder
        .build_ios(build_args.clone(), Some(environment.clone()))
        .map_err(|e| anyhow!("React Native iOS build failed: {}", e))?;
    print_build_result(&build)?;

    let (app_name, version, build_number) = 'meta: {
        if let Some(ipa_path) = build.output_files.first()
            && let Ok(meta) = read_app_name_from_ipa(ipa_path)
        {
            break 'meta meta;
        }
        let build_number = build_args
            .get("build-number")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("1")
            .to_string();
        (project.name.clone(), project.version.clone(), build_number)
    };
    let app_version = format!("{version}+{build_number}");

    let package_config = PackageConfig {
        app_name: app_name.clone(),
        app_binary_name: app_name,
        app_version,
        build_mode: "release".to_string(),
        platform: Platform::IOS,
        flavor: None,
        channel: None,
        artifact_name,
        package_format: target.to_string(),
        is_installer: false,
        build_output_dir: build.output_directory,
        build_output_files: build.output_files,
        output_dir: PathBuf::from(output),
        packaging_root: None,
        environment: environment.clone(),
    };

    package_with_hooks(packager.as_ref(), &package_config, hooks, environment)
}

/// Check whether the current working directory contains a Flutter project
/// (i.e., has a pubspec.yaml file).
pub fn is_flutter_project() -> bool {
    std::path::Path::new("pubspec.yaml").exists()
}

#[derive(Debug, Deserialize)]
struct ProjectPubspec {
    name: String,
    #[serde(default = "default_version")]
    version: String,
}

impl ProjectPubspec {
    fn load() -> Result<Self> {
        let content =
            std::fs::read_to_string("pubspec.yaml").context("Failed to read pubspec.yaml")?;
        let mut pubspec: Self =
            serde_yaml::from_str(&content).context("Failed to parse pubspec.yaml")?;
        pubspec.version = fastforge_core::AppVersion::parse(&pubspec.version)
            .map_err(|e| anyhow!("pubspec.yaml: {e}"))?
            .text;
        Ok(pubspec)
    }

    /// The version the build produces: `build-name` and `build-number`
    /// build arguments override the pubspec's, as they do for
    /// `flutter build`, so artifacts are named and placed by it.
    fn effective_version(&self, arguments: &Map<String, Value>) -> Result<String> {
        effective_version(&self.version, arguments)
    }
}

fn should_build_only_once(platform: Platform) -> bool {
    !matches!(platform, Platform::Android | Platform::Ohos)
}

fn validate_build_name(name: &str) -> Result<()> {
    if name.is_empty()
        || name.chars().any(char::is_whitespace)
        || name.contains(['+', '/', '\\', ':'])
        || name.contains("..")
    {
        return Err(anyhow!(
            "build-name/build-number: Invalid build-name `{name}`"
        ));
    }
    let (core, prerelease) = match name.split_once('-') {
        Some((core, pre)) => (core, Some(pre)),
        None => (name, None),
    };
    if core.is_empty()
        || !core
            .split('.')
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
    {
        return Err(anyhow!(
            "build-name/build-number: Invalid build-name `{name}`. Expected numeric version segments such as `1.2`, `1.2.3`, or `1.2.3.4`."
        ));
    }
    if let Some(pre) = prerelease
        && (pre.is_empty()
            || pre.starts_with('.')
            || pre.ends_with('.')
            || !pre
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_')))
    {
        return Err(anyhow!(
            "build-name/build-number: Invalid build-name `{name}`"
        ));
    }
    Ok(())
}

fn validate_build_number(number: &str) -> Result<()> {
    if number.is_empty()
        || number == "."
        || number.starts_with('.')
        || number.ends_with('.')
        || number.contains("..")
        || number.chars().any(char::is_whitespace)
        || number.contains(['+', '/', '\\', ':'])
        || !number
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
    {
        return Err(anyhow!(
            "build-name/build-number: Invalid build-number `{number}`"
        ));
    }
    Ok(())
}

fn effective_version(pubspec_version: &str, arguments: &Map<String, Value>) -> Result<String> {
    let argument = |key: &str| match arguments.get(key) {
        Some(Value::String(value)) if !value.trim().is_empty() => Some(value.trim().to_string()),
        Some(Value::Number(value)) => Some(value.to_string()),
        _ => None,
    };
    let (build_name, build_number) = (argument("build-name"), argument("build-number"));
    if build_name.is_none() && build_number.is_none() {
        return Ok(pubspec_version.to_string());
    }
    let pubspec = fastforge_core::AppVersion::parse(pubspec_version)
        .map_err(|e| anyhow!("pubspec.yaml: {e}"))?;
    let build_name = match build_name {
        Some(name) => {
            validate_build_name(&name)?;
            name
        }
        None => pubspec.build_name,
    };
    let build_number = match build_number {
        Some(number) => {
            validate_build_number(&number)?;
            Some(number)
        }
        None => pubspec.build_number,
    };
    Ok(match build_number {
        Some(number) => format!("{build_name}+{number}"),
        None => build_name,
    })
}

fn default_version() -> String {
    "0.1.0+1".to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_name_and_number_arguments_override_the_pubspec_version() {
        let args = |pairs: &[(&str, Value)]| {
            pairs
                .iter()
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect::<Map<String, Value>>()
        };
        assert_eq!(effective_version("1.0.0+1", &args(&[])).unwrap(), "1.0.0+1");
        assert_eq!(
            effective_version(
                "1.0.0+1",
                &args(&[
                    ("build-name", Value::String("2.3.4".into())),
                    ("build-number", Value::Number(56.into())),
                ])
            )
            .unwrap(),
            "2.3.4+56"
        );
        assert_eq!(
            effective_version(
                "1.0.0+1",
                &args(&[("build-number", Value::String("7".into()))])
            )
            .unwrap(),
            "1.0.0+7"
        );
        assert_eq!(
            effective_version(
                "1.0.0",
                &args(&[("build-name", Value::String("1.1.0".into()))])
            )
            .unwrap(),
            "1.1.0"
        );
        assert!(
            effective_version(
                "1.0.0",
                &args(&[("build-name", Value::String("v1".into()))])
            )
            .is_err()
        );
    }

    #[test]
    fn build_name_and_number_accept_non_strict_semver_and_reject_unsafe_values() {
        let args = |pairs: &[(&str, Value)]| {
            pairs
                .iter()
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect::<Map<String, Value>>()
        };

        assert_eq!(
            effective_version(
                "1.0.0+1",
                &args(&[("build-name", Value::String("1.2".into()))])
            )
            .unwrap(),
            "1.2+1"
        );
        assert_eq!(
            effective_version(
                "1.0.0+1",
                &args(&[("build-name", Value::String("1.2.3.4".into()))])
            )
            .unwrap(),
            "1.2.3.4+1"
        );
        assert_eq!(
            effective_version(
                "1.0.0+1",
                &args(&[("build-number", Value::String("2026_01".into()))])
            )
            .unwrap(),
            "1.0.0+2026_01"
        );
        assert_eq!(
            effective_version(
                "1.0.0+1",
                &args(&[
                    ("build-name", Value::String("1.2.3.4-beta.1".into())),
                    ("build-number", Value::String("2026_01".into())),
                ])
            )
            .unwrap(),
            "1.2.3.4-beta.1+2026_01"
        );

        for bad_name in [
            "../1.2", "1.2/3", "1.2\\3", "1.2 3", "1.2+3", "1.2..3", "1.2-",
        ] {
            assert!(
                effective_version(
                    "1.0.0",
                    &args(&[("build-name", Value::String(bad_name.into()))])
                )
                .is_err(),
                "expected build-name `{bad_name}` to be rejected"
            );
        }
        for bad_number in ["../1", "1/2", "1\\2", "1 2", "1+2", "..", ".", ".1", "1."] {
            assert!(
                effective_version(
                    "1.0.0",
                    &args(&[("build-number", Value::String(bad_number.into()))])
                )
                .is_err(),
                "expected build-number `{bad_number}` to be rejected"
            );
        }
    }

    #[test]
    fn ohos_and_android_rebuild_per_target() {
        assert!(!should_build_only_once(Platform::Android));
        assert!(!should_build_only_once(Platform::Ohos));
        for platform in [
            Platform::IOS,
            Platform::Linux,
            Platform::MacOS,
            Platform::Web,
            Platform::Windows,
        ] {
            assert!(
                should_build_only_once(platform),
                "{platform:?} should build only once"
            );
        }
    }

    #[test]
    fn build_dart_define_supports_repeated_and_comma_separated_pairs() {
        let defines = parse_dart_defines(&["A=1".into(), "B=2".into()]);
        assert_eq!(defines.get("A"), Some(&Value::String("1".into())));
        assert_eq!(defines.get("B"), Some(&Value::String("2".into())));

        let defines = parse_dart_defines(&["A=1,B=2".into(), "C=3".into()]);
        assert_eq!(defines.get("A"), Some(&Value::String("1".into())));
        assert_eq!(defines.get("B"), Some(&Value::String("2".into())));
        assert_eq!(defines.get("C"), Some(&Value::String("3".into())));

        // Commas inside values stay intact unless followed by a KEY=VALUE pair.
        let defines = parse_dart_defines(&["HOSTS=a,b,c".into(), "ITEMS=1,2,ENV=prod".into()]);
        assert_eq!(defines.get("HOSTS"), Some(&Value::String("a,b,c".into())));
        assert_eq!(defines.get("ITEMS"), Some(&Value::String("1,2".into())));
        assert_eq!(defines.get("ENV"), Some(&Value::String("prod".into())));

        let defines = parse_dart_defines(&[
            "URLS=https://a.example?x=1,https://b.example?y=2".into(),
            "TOKEN=a=b=c".into(),
        ]);
        assert_eq!(
            defines.get("URLS"),
            Some(&Value::String(
                "https://a.example?x=1,https://b.example?y=2".into()
            ))
        );
        assert_eq!(defines.get("TOKEN"), Some(&Value::String("a=b=c".into())));
    }

    #[test]
    fn result_json_keeps_build_numbers_optional_and_reports_effective_common_settings() {
        let mut config = PackageConfig {
            app_name: "demo".into(),
            app_binary_name: "demo_binary".into(),
            app_version: "1.2.3".into(),
            build_mode: "release".into(),
            platform: Platform::Linux,
            flavor: None,
            channel: None,
            artifact_name: None,
            package_format: "pkg.tar.zst".into(),
            is_installer: false,
            build_output_dir: "build/bundle".into(),
            build_output_files: vec![],
            output_dir: "dist".into(),
            packaging_root: None,
            environment: [("PASSWORD".into(), "secret".into())].into(),
        };
        let result = fastforge_core::PackageResult {
            artifacts: vec![],
            config: Some(config.clone()),
        };
        let json = make_result_json(&config, "pacman", &result);
        assert!(json["config"].get("appBuildNumber").is_none());
        assert_eq!(json["config"]["appBuildName"], "1.2.3");
        assert_eq!(json["config"]["appBinaryName"], "demo_binary");
        assert_eq!(json["config"]["packageFormat"], "pkg.tar.zst");
        assert!(!json.to_string().contains("secret"));
        let mut requested = config.clone();
        requested.app_name = "original_name".into();
        requested.package_format = "pacman".into();
        assert_eq!(
            make_result_json(&requested, "pacman", &result)["config"]["appName"],
            "demo"
        );
        config.app_version = "1.2.3-beta.1+7.8".into();
        let result = fastforge_core::PackageResult {
            artifacts: vec![],
            config: Some(config.clone()),
        };
        let json = make_result_json(&config, "pacman", &result);
        assert_eq!(json["config"]["appBuildName"], "1.2.3-beta.1");
        assert_eq!(json["config"]["appBuildNumber"], "7.8");
    }

    #[test]
    fn output_argument_wins_over_distribute_options() {
        let options = DistributeOptions {
            output: "from-file/".to_string(),
            ..DistributeOptions::default()
        };

        assert_eq!(resolve_output(Some("from-cli/"), &options), "from-cli/");
        // An empty or blank argument falls back to the file (and to `dist/`
        // when there is no file).
        assert_eq!(resolve_output(Some(""), &options), "from-file/");
        assert_eq!(resolve_output(Some("   "), &options), "from-file/");
        assert_eq!(resolve_output(None, &options), "from-file/");
        assert_eq!(resolve_output(None, &DistributeOptions::default()), "dist/");
    }

    /// The full (platform, target) matrix registered by Dart's
    /// `FlutterAppPackager` (minus `custom`, which needs a config file).
    #[test]
    fn resolve_packager_covers_dart_maker_matrix() {
        let matrix: &[(&str, &[&str])] = &[
            ("android", &["aab", "apk"]),
            ("ios", &["ipa"]),
            (
                "linux",
                &[
                    "appimage", "deb", "pacman", "rpm", "zip", "tar.gz", "direct",
                ],
            ),
            ("macos", &["dmg", "pkg", "zip", "tar.gz"]),
            ("ohos", &["app", "hap"]),
            ("web", &["zip", "tar.gz", "direct"]),
            ("windows", &["exe", "msix", "zip", "tar.gz", "direct"]),
        ];
        for (platform_str, targets) in matrix {
            let platform = Platform::from_str(platform_str).unwrap();
            for target in *targets {
                let packager =
                    resolve_packager(platform, target, &default_packaging_root(platform))
                        .unwrap_or_else(|e| {
                            panic!("resolve_packager({platform_str}, {target}) failed: {e}")
                        });
                assert_eq!(packager.name(), *target);
            }
        }
    }

    #[test]
    fn resolve_packager_rejects_mismatched_pairs() {
        for (platform_str, target) in [
            ("macos", "apk"),
            ("android", "dmg"),
            ("linux", "msix"),
            ("web", "deb"),
        ] {
            let platform = Platform::from_str(platform_str).unwrap();
            match resolve_packager(platform, target, &default_packaging_root(platform)) {
                Ok(_) => panic!("({platform_str}, {target}) must be rejected"),
                Err(err) => assert!(
                    err.to_string().contains("Unsupported package target"),
                    "unexpected error for ({platform_str}, {target}): {err}"
                ),
            }
        }
    }

    #[test]
    fn native_macos_packaging_root_prefers_the_argument_then_the_project_dir() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("MyApp.xcodeproj");
        std::fs::create_dir_all(&project).unwrap();
        let args = |pairs: &[(&str, &str)]| {
            pairs
                .iter()
                .map(|(k, v)| (k.to_string(), Value::String(v.to_string())))
                .collect::<Map<_, _>>()
        };
        let project_arg = project.to_string_lossy().into_owned();

        // No `packaging/` next to the project: the Flutter layout.
        assert_eq!(
            native_macos_packaging_root(&args(&[("project", &project_arg)])),
            Path::new("macos/packaging")
        );
        assert_eq!(
            native_macos_packaging_root(&args(&[])),
            Path::new("macos/packaging")
        );

        std::fs::create_dir_all(dir.path().join("packaging")).unwrap();
        assert_eq!(
            native_macos_packaging_root(&args(&[("project", &project_arg)])),
            dir.path().join("packaging")
        );

        // `packaging-dir` wins over the project directory.
        assert_eq!(
            native_macos_packaging_root(&args(&[
                ("project", &project_arg),
                ("packaging-dir", "config/macos")
            ])),
            Path::new("config/macos")
        );
    }

    #[test]
    fn resolve_packager_reads_pkg_config_from_the_packaging_root() {
        let dir = tempfile::tempdir().unwrap();
        let pkg_dir = dir.path().join("pkg");
        std::fs::create_dir_all(&pkg_dir).unwrap();
        std::fs::write(pkg_dir.join("make_config.yaml"), "notarize: [\n").unwrap();
        // An unparsable file in the resolved root fails, proving it was read.
        assert!(resolve_packager(Platform::MacOS, "pkg", dir.path()).is_err());
        assert!(resolve_packager(Platform::MacOS, "pkg", &dir.path().join("elsewhere")).is_ok());
    }

    #[test]
    fn native_windows_version_prefers_the_manifest() {
        let project = DotnetProject {
            path: "MyApp.csproj".into(),
            name: "MyApp".into(),
            assembly_name: "MyApp".into(),
            version: Some("2.0.0".into()),
            manifest_path: None,
        };
        let manifest = AppxManifest::parse(
            r#"<Package><Identity Name="a.b" Publisher="CN=X" Version="1.2.3.4"/></Package>"#,
        )
        .unwrap();
        assert_eq!(native_windows_version(&project, Some(&manifest)), "1.2.3+4");
        assert_eq!(native_windows_version(&project, None), "2.0.0");
        let project = DotnetProject {
            version: None,
            ..project
        };
        assert_eq!(native_windows_version(&project, None), "1.0.0");
    }

    #[test]
    fn only_exe_is_an_installer_target() {
        assert!(is_installer_target("exe"));
        for target in ["dmg", "pkg", "deb", "rpm", "pacman", "msix", "apk", "zip"] {
            assert!(
                !is_installer_target(target),
                "{target} must not be an installer"
            );
        }
    }

    #[test]
    fn detects_cross_xcode_projects_without_disrupting_gradle_or_dotnet() {
        let xcode_dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(xcode_dir.path().join("MyApp.xcodeproj")).unwrap();
        let empty = Map::new();

        for platform in [
            Platform::Windows,
            Platform::Linux,
            Platform::Web,
            Platform::Android,
            Platform::Ohos,
        ] {
            assert!(
                is_cross_xcode_project_in(&empty, platform, xcode_dir.path()),
                "{platform:?} should detect xcodeproj"
            );
        }
        assert!(!is_cross_xcode_project_in(
            &empty,
            Platform::MacOS,
            xcode_dir.path()
        ));
        assert!(!is_cross_xcode_project_in(
            &empty,
            Platform::IOS,
            xcode_dir.path()
        ));

        // Explicit .csproj wins over a sibling .xcodeproj on Windows.
        let mut dotnet_args = Map::new();
        dotnet_args.insert("project".into(), Value::String("App.csproj".into()));
        assert!(!is_cross_xcode_project_in(
            &dotnet_args,
            Platform::Windows,
            xcode_dir.path()
        ));

        // Explicit .xcodeproj wins over a sibling Gradle project on Android.
        let gradle_dir = tempfile::tempdir().unwrap();
        std::fs::write(gradle_dir.path().join("gradlew"), "").unwrap();
        assert!(!is_cross_xcode_project_in(
            &empty,
            Platform::Android,
            gradle_dir.path()
        ));
        let mut xcode_args = Map::new();
        xcode_args.insert("project".into(), Value::String("App.xcodeproj".into()));
        assert!(is_cross_xcode_project_in(
            &xcode_args,
            Platform::Android,
            gradle_dir.path()
        ));
    }

    #[test]
    fn discovers_kmp_ios_xcode_container_preferring_workspace() {
        let dir = tempfile::tempdir().unwrap();
        assert!(discover_xcode_container_in(dir.path()).is_none());

        let proj = dir.path().join("iosApp.xcodeproj");
        std::fs::create_dir(&proj).unwrap();
        assert_eq!(
            discover_xcode_container_in(dir.path()),
            Some(("project", proj))
        );

        let ws = dir.path().join("iosApp.xcworkspace");
        std::fs::create_dir(&ws).unwrap();
        assert_eq!(
            discover_xcode_container_in(dir.path()),
            Some(("workspace", ws))
        );
    }
}

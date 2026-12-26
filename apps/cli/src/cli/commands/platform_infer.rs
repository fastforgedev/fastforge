//! Infers the target platform when `--platform` is omitted.
//!
//! Resolution order:
//! 1. The package/build target(s): most targets map to exactly one platform
//!    (e.g. `dmg` → macos, `apk` → android). Multi-target invocations use the
//!    intersection of every target's candidate set.
//! 2. Ambiguous targets (`zip`, `tar.gz`, `direct`, `custom`) or no target at all fall
//!    back to the project layout (which platform directories/markers exist)
//!    plus what the host OS can actually build, preferring the host platform
//!    when several candidates remain.

use anyhow::{Result, anyhow};
use fastforge_engine::builder::{
    KmpProject, Platform, is_electron_project, is_kmp_project, is_react_native_project,
};
use std::path::Path;

/// Platforms a package/build target can belong to, mirroring the
/// `resolve_packager` routing matrix.
fn target_candidates(target: &str) -> &'static [Platform] {
    match target {
        "aab" | "apk" => &[Platform::Android],
        "ipa" => &[Platform::IOS],
        "appimage" | "deb" | "flatpak" | "nix" | "pacman" | "rpm" => &[Platform::Linux],
        "dmg" | "pkg" => &[Platform::MacOS],
        "app" | "hap" => &[Platform::Ohos],
        "exe" | "msix" => &[Platform::Windows],
        "zip" | "tar.gz" => &[
            Platform::Linux,
            Platform::MacOS,
            Platform::Web,
            Platform::Windows,
        ],
        "direct" => &[Platform::Linux, Platform::Web, Platform::Windows],
        // `custom` (and anything unknown) carries no platform information;
        // unknown targets are rejected later by `resolve_packager`.
        _ => Platform::all(),
    }
}

/// Whether the host OS is able to build for `platform`. Desktop platforms are
/// host-locked; android/web/ohos build anywhere; ios needs a macOS host.
pub fn buildable_on_host(platform: Platform, host: Option<Platform>) -> bool {
    match platform {
        Platform::MacOS | Platform::IOS => host == Some(Platform::MacOS),
        Platform::Windows => host == Some(Platform::Windows),
        Platform::Linux => host == Some(Platform::Linux),
        Platform::Android | Platform::Web | Platform::Ohos => true,
    }
}

/// Platforms the project in `root` is set up for.
///
/// Flutter projects (with a `pubspec.yaml`) declare platforms via their
/// platform directories. Native projects are recognized by their build-system
/// markers: gradle files → android, an Xcode project → macos/ios, a .NET
/// project or solution → windows.
fn project_candidates(root: &Path) -> Vec<Platform> {
    if root.join("pubspec.yaml").is_file() {
        return Platform::all()
            .iter()
            .copied()
            .filter(|p| root.join(p.as_str()).is_dir())
            .collect();
    }

    let mut candidates = Vec::new();
    if root.join("gradlew").is_file()
        || root.join("app/build.gradle").is_file()
        || root.join("app/build.gradle.kts").is_file()
    {
        candidates.push(Platform::Android);
    }
    if is_kmp_project(root)
        && let Ok(kmp) = KmpProject::detect(root)
    {
        if kmp.has_android && !candidates.contains(&Platform::Android) {
            candidates.push(Platform::Android);
        }
        if kmp.has_desktop {
            for platform in [Platform::MacOS, Platform::Windows, Platform::Linux] {
                if !candidates.contains(&platform) {
                    candidates.push(platform);
                }
            }
        }
        if kmp.has_ios && !candidates.contains(&Platform::IOS) {
            candidates.push(Platform::IOS);
        }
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
    if extensions
        .iter()
        .any(|ext| matches!(ext.as_str(), "xcodeproj" | "xcworkspace"))
    {
        for platform in [
            Platform::IOS,
            Platform::MacOS,
            Platform::Windows,
            Platform::Linux,
            Platform::Web,
            Platform::Android,
            Platform::Ohos,
        ] {
            if !candidates.contains(&platform) {
                candidates.push(platform);
            }
        }
    }
    if extensions
        .iter()
        .any(|ext| matches!(ext.as_str(), "csproj" | "fsproj" | "vbproj" | "sln"))
        && !candidates.contains(&Platform::Windows)
    {
        candidates.push(Platform::Windows);
    }
    if root.join("Cargo.toml").is_file()
        || root.join("go.mod").is_file()
        || is_electron_project(root)
    {
        for platform in [Platform::MacOS, Platform::Windows, Platform::Linux] {
            if !candidates.contains(&platform) {
                candidates.push(platform);
            }
        }
    }
    if is_react_native_project(root) {
        if root.join("android").is_dir() && !candidates.contains(&Platform::Android) {
            candidates.push(Platform::Android);
        }
        if root.join("ios").is_dir() && !candidates.contains(&Platform::IOS) {
            candidates.push(Platform::IOS);
        }
    }
    candidates
}

/// Infers the platform from the given package/build targets, the project in
/// the current directory, and the host OS.
pub fn infer_platform(targets: &[&str]) -> Result<Platform> {
    let platform = infer_platform_in(targets, Path::new("."), Platform::current())?;
    log::info!(
        "Auto-detected platform '{}' (pass --platform to override)",
        platform.as_str()
    );
    Ok(platform)
}

fn infer_platform_in(targets: &[&str], root: &Path, host: Option<Platform>) -> Result<Platform> {
    // 1. Intersect the candidate sets of every requested target.
    let mut candidates: Vec<Platform> = Platform::all().to_vec();
    for target in targets {
        let allowed = target_candidates(target);
        candidates.retain(|p| allowed.contains(p));
    }
    if candidates.is_empty() {
        return Err(anyhow!(
            "Targets `{}` do not share a common platform. \
             Run one `package` invocation per platform.",
            targets.join(",")
        ));
    }
    if let [platform] = candidates[..] {
        return Ok(platform);
    }

    // 2. Narrow the ambiguous set down by project layout and host OS.
    let project = project_candidates(root);
    candidates.retain(|p| project.contains(p) && buildable_on_host(*p, host));

    match candidates[..] {
        [platform] => Ok(platform),
        // Several candidates left (e.g. `zip` in a project with both a
        // desktop and a web directory): prefer the host platform.
        _ if host.is_some_and(|h| candidates.contains(&h)) => Ok(host.unwrap()),
        [] => Err(anyhow!(
            "Unable to detect the platform{}: no matching platform directory found \
             in this project. Please specify --platform explicitly.",
            fmt_targets(targets),
        )),
        _ => Err(anyhow!(
            "Unable to detect the platform{}: candidates are {}. \
             Please specify --platform explicitly.",
            fmt_targets(targets),
            candidates
                .iter()
                .map(|p| p.as_str())
                .collect::<Vec<_>>()
                .join(", "),
        )),
    }
}

fn fmt_targets(targets: &[&str]) -> String {
    if targets.is_empty() {
        String::new()
    } else {
        format!(" for target(s) `{}`", targets.join(","))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn flutter_project(platform_dirs: &[&str]) -> TempDir {
        let dir = TempDir::new().unwrap();
        std::fs::write(dir.path().join("pubspec.yaml"), "name: app\n").unwrap();
        for platform in platform_dirs {
            std::fs::create_dir(dir.path().join(platform)).unwrap();
        }
        dir
    }

    #[test]
    fn unambiguous_targets_need_no_project() {
        let empty = TempDir::new().unwrap();
        for (target, expected) in [
            ("aab", Platform::Android),
            ("apk", Platform::Android),
            ("ipa", Platform::IOS),
            ("appimage", Platform::Linux),
            ("deb", Platform::Linux),
            ("pacman", Platform::Linux),
            ("rpm", Platform::Linux),
            ("dmg", Platform::MacOS),
            ("pkg", Platform::MacOS),
            ("app", Platform::Ohos),
            ("hap", Platform::Ohos),
            ("exe", Platform::Windows),
            ("msix", Platform::Windows),
        ] {
            let inferred = infer_platform_in(&[target], empty.path(), None)
                .unwrap_or_else(|e| panic!("target {target}: {e}"));
            assert_eq!(inferred, expected, "target {target}");
        }
    }

    #[test]
    fn multi_target_intersection() {
        let empty = TempDir::new().unwrap();
        // `zip` alone is ambiguous, but dmg+zip only fits macos.
        let inferred = infer_platform_in(&["dmg", "zip"], empty.path(), None).unwrap();
        assert_eq!(inferred, Platform::MacOS);
    }

    #[test]
    fn conflicting_targets_are_rejected() {
        let empty = TempDir::new().unwrap();
        let err = infer_platform_in(&["dmg", "apk"], empty.path(), None).unwrap_err();
        assert!(err.to_string().contains("common platform"), "{err}");
    }

    #[test]
    fn ambiguous_zip_resolved_by_project_dir() {
        let dir = flutter_project(&["web"]);
        let inferred = infer_platform_in(&["zip"], dir.path(), Some(Platform::MacOS)).unwrap();
        assert_eq!(inferred, Platform::Web);
    }

    #[test]
    fn tar_gz_uses_archive_platform_candidates() {
        let dir = flutter_project(&["web"]);
        assert_eq!(
            infer_platform_in(&["tar.gz"], dir.path(), Some(Platform::MacOS)).unwrap(),
            Platform::Web
        );
        let empty = tempfile::tempdir().unwrap();
        assert_eq!(
            infer_platform_in(&["dmg", "tar.gz"], empty.path(), None).unwrap(),
            Platform::MacOS
        );
        assert!(infer_platform_in(&["apk", "tar.gz"], empty.path(), None).is_err());
    }

    #[test]
    fn ambiguous_zip_prefers_host_platform() {
        let dir = flutter_project(&["macos", "web", "windows", "linux"]);
        let inferred = infer_platform_in(&["zip"], dir.path(), Some(Platform::MacOS)).unwrap();
        assert_eq!(inferred, Platform::MacOS);
    }

    #[test]
    fn no_target_uses_project_and_host() {
        let dir = flutter_project(&["macos", "ios", "android"]);
        let inferred = infer_platform_in(&[], dir.path(), Some(Platform::MacOS)).unwrap();
        assert_eq!(inferred, Platform::MacOS);

        // On a linux host the same project can only build android.
        let dir = flutter_project(&["android"]);
        let inferred = infer_platform_in(&[], dir.path(), Some(Platform::Linux)).unwrap();
        assert_eq!(inferred, Platform::Android);
    }

    #[test]
    fn undetectable_platform_asks_for_flag() {
        let dir = flutter_project(&[]);
        let err = infer_platform_in(&["zip"], dir.path(), Some(Platform::MacOS)).unwrap_err();
        assert!(err.to_string().contains("--platform"), "{err}");
    }

    #[test]
    fn ambiguous_candidates_ask_for_flag() {
        // android + web both buildable on a linux host with no linux dir:
        // nothing to tie-break on, so the user must decide.
        let dir = flutter_project(&["android", "web"]);
        let err = infer_platform_in(&[], dir.path(), Some(Platform::MacOS)).unwrap_err();
        assert!(err.to_string().contains("--platform"), "{err}");
    }

    #[test]
    fn native_xcode_project_zip_is_macos() {
        let dir = TempDir::new().unwrap();
        std::fs::create_dir(dir.path().join("MyApp.xcodeproj")).unwrap();
        let inferred = infer_platform_in(&["zip"], dir.path(), Some(Platform::MacOS)).unwrap();
        assert_eq!(inferred, Platform::MacOS);
        assert_eq!(
            infer_platform_in(&["zip"], dir.path(), Some(Platform::Windows)).unwrap(),
            Platform::Windows
        );
        assert_eq!(
            infer_platform_in(&["zip"], dir.path(), Some(Platform::Linux)).unwrap(),
            Platform::Linux
        );
    }

    #[test]
    fn native_dotnet_project_zip_is_windows() {
        let dir = TempDir::new().unwrap();
        std::fs::write(dir.path().join("MyApp.csproj"), "<Project/>").unwrap();
        let inferred = infer_platform_in(&["zip"], dir.path(), Some(Platform::Windows)).unwrap();
        assert_eq!(inferred, Platform::Windows);
        // A Mac can't build it locally: the error asks for --platform.
        assert!(infer_platform_in(&["zip"], dir.path(), Some(Platform::MacOS)).is_err());
    }

    #[test]
    fn native_gradle_project_is_android() {
        let dir = TempDir::new().unwrap();
        std::fs::create_dir(dir.path().join("app")).unwrap();
        std::fs::write(dir.path().join("app/build.gradle.kts"), "").unwrap();
        let inferred = infer_platform_in(&[], dir.path(), Some(Platform::MacOS)).unwrap();
        assert_eq!(inferred, Platform::Android);
    }

    #[test]
    fn cargo_project_infers_host_desktop_platform() {
        let dir = TempDir::new().unwrap();
        std::fs::write(
            dir.path().join("Cargo.toml"),
            "[package]\nname = \"demo\"\n",
        )
        .unwrap();
        assert_eq!(
            infer_platform_in(&["zip"], dir.path(), Some(Platform::MacOS)).unwrap(),
            Platform::MacOS
        );
        assert_eq!(
            infer_platform_in(&["zip"], dir.path(), Some(Platform::Windows)).unwrap(),
            Platform::Windows
        );
        assert_eq!(
            infer_platform_in(&["zip"], dir.path(), Some(Platform::Linux)).unwrap(),
            Platform::Linux
        );
        assert_eq!(
            infer_platform_in(&["dmg"], dir.path(), Some(Platform::MacOS)).unwrap(),
            Platform::MacOS
        );
    }

    #[test]
    fn go_project_infers_host_desktop_platform() {
        let dir = TempDir::new().unwrap();
        std::fs::write(dir.path().join("go.mod"), "module example.com/demo\n").unwrap();
        assert_eq!(
            infer_platform_in(&["zip"], dir.path(), Some(Platform::MacOS)).unwrap(),
            Platform::MacOS
        );
        assert_eq!(
            infer_platform_in(&["zip"], dir.path(), Some(Platform::Windows)).unwrap(),
            Platform::Windows
        );
        assert_eq!(
            infer_platform_in(&["zip"], dir.path(), Some(Platform::Linux)).unwrap(),
            Platform::Linux
        );
    }

    #[test]
    fn kmp_project_infers_android_ios_and_host_desktop_platforms() {
        let dir = TempDir::new().unwrap();
        std::fs::write(
            dir.path().join("settings.gradle.kts"),
            "rootProject.name = \"demo\"\ninclude(\":composeApp\")\n",
        )
        .unwrap();
        std::fs::create_dir_all(dir.path().join("composeApp")).unwrap();
        std::fs::write(
            dir.path().join("composeApp/build.gradle.kts"),
            "plugins {\n  kotlin(\"multiplatform\")\n  id(\"org.jetbrains.compose\")\n  id(\"com.android.application\")\n}\nkotlin {\n  androidTarget()\n  jvm(\"desktop\")\n  iosArm64()\n}\ncompose.desktop {}\n",
        )
        .unwrap();

        assert_eq!(
            infer_platform_in(&["zip"], dir.path(), Some(Platform::MacOS)).unwrap(),
            Platform::MacOS
        );
        assert_eq!(
            infer_platform_in(&["zip"], dir.path(), Some(Platform::Windows)).unwrap(),
            Platform::Windows
        );
        assert_eq!(
            infer_platform_in(&["zip"], dir.path(), Some(Platform::Linux)).unwrap(),
            Platform::Linux
        );
        assert_eq!(
            infer_platform_in(&["dmg"], dir.path(), Some(Platform::MacOS)).unwrap(),
            Platform::MacOS
        );
        assert_eq!(
            infer_platform_in(&["deb"], dir.path(), Some(Platform::Linux)).unwrap(),
            Platform::Linux
        );
        assert_eq!(
            infer_platform_in(&["exe"], dir.path(), Some(Platform::Windows)).unwrap(),
            Platform::Windows
        );
        assert_eq!(
            infer_platform_in(&["aab"], dir.path(), Some(Platform::Linux)).unwrap(),
            Platform::Android
        );
    }

    #[test]
    fn electron_project_infers_host_desktop_platform() {
        let dir = TempDir::new().unwrap();
        std::fs::write(
            dir.path().join("package.json"),
            r#"{"name":"demo","devDependencies":{"electron":"^35.0.0"}}"#,
        )
        .unwrap();
        assert_eq!(
            infer_platform_in(&["zip"], dir.path(), Some(Platform::MacOS)).unwrap(),
            Platform::MacOS
        );
        assert_eq!(
            infer_platform_in(&["zip"], dir.path(), Some(Platform::Windows)).unwrap(),
            Platform::Windows
        );
        assert_eq!(
            infer_platform_in(&["zip"], dir.path(), Some(Platform::Linux)).unwrap(),
            Platform::Linux
        );
        assert_eq!(
            infer_platform_in(&["dmg"], dir.path(), Some(Platform::MacOS)).unwrap(),
            Platform::MacOS
        );
    }

    #[test]
    fn react_native_project_infers_mobile_platforms() {
        let dir = TempDir::new().unwrap();
        std::fs::write(
            dir.path().join("package.json"),
            r#"{"name":"rn-demo","dependencies":{"react-native":"0.79.0"}}"#,
        )
        .unwrap();
        std::fs::create_dir(dir.path().join("android")).unwrap();
        std::fs::create_dir(dir.path().join("ios")).unwrap();

        assert_eq!(
            infer_platform_in(&["apk", "aab"], dir.path(), Some(Platform::Linux)).unwrap(),
            Platform::Android
        );
        assert_eq!(
            infer_platform_in(&["ipa"], dir.path(), Some(Platform::MacOS)).unwrap(),
            Platform::IOS
        );
        assert_eq!(
            infer_platform_in(&[], dir.path(), Some(Platform::Linux)).unwrap(),
            Platform::Android
        );
    }
}

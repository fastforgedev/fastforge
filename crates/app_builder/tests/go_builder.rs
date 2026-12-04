//! Real-toolchain integration tests for `GoAppBuilder` (native Go desktop
//! applications).
//!
//! Requires `go` on `PATH`:
//! ```sh
//! cargo test -p fastforge_app_builder --test go_builder -- --ignored --nocapture
//! ```

mod support;

use fastforge_app_builder::{GoAppBuilder, Platform};
use serde_json::{Map, json};
use serial_test::serial;
use support::{WorkingDir, fixture_dir};

fn assert_builds_and_stages(fixture: &str, name: &str, display_name: &str, app_id: &str) {
    let Some(platform) = Platform::current() else {
        return;
    };
    if !matches!(
        platform,
        Platform::MacOS | Platform::Windows | Platform::Linux
    ) {
        return;
    }

    let _cwd = WorkingDir::enter(&fixture_dir(fixture));

    let mut args = Map::new();
    args.insert("version".into(), json!("0.1.0"));

    let (result, project) = GoAppBuilder
        .build(platform, args, None)
        .unwrap_or_else(|e| panic!("go build and staging failed for fixtures/{fixture}: {e}"));

    assert_eq!(project.app_name, name);
    assert_eq!(project.binary_name, name);
    assert_eq!(project.version, "0.1.0");
    assert!(
        result.output_directory.is_dir(),
        "staging directory should exist: {}",
        result.output_directory.display()
    );

    match platform {
        Platform::MacOS => {
            assert_eq!(result.output_files.len(), 1);
            let app_bundle = &result.output_files[0];
            assert_eq!(
                app_bundle.file_name().and_then(|n| n.to_str()),
                Some(format!("{display_name}.app").as_str())
            );
            assert!(app_bundle.join("Contents/MacOS").join(name).is_file());
            let plist = std::fs::read_to_string(app_bundle.join("Contents/Info.plist"))
                .expect("Info.plist should exist");
            assert!(plist.contains(&format!("<string>{app_id}</string>")));
            assert!(plist.contains(&format!("<string>{display_name}</string>")));
        }
        Platform::Windows => {
            assert!(result.output_files.is_empty());
            assert!(
                result
                    .output_directory
                    .join(format!("{name}.exe"))
                    .is_file()
            );
        }
        Platform::Linux => {
            assert!(result.output_files.is_empty());
            assert!(result.output_directory.join(name).is_file());
        }
        _ => unreachable!(),
    }
}

#[test]
#[serial]
#[ignore = "runs go build; needs Go on PATH"]
fn builds_and_stages_go_app_for_current_host() {
    assert_builds_and_stages(
        "go_app",
        "go-app-fixture",
        "Go App Fixture",
        "dev.fastforge.go-app-fixture",
    );
}

#[test]
#[serial]
#[ignore = "runs go build with Fyne; needs Go and CGO toolchain"]
fn builds_and_stages_fyne_app() {
    assert_builds_and_stages(
        "fyne_app",
        "fyne-app-fixture",
        "Fyne App Fixture",
        "dev.fastforge.fyne-app-fixture",
    );
}

#[test]
#[serial]
#[ignore = "runs go build with Gio; needs Go toolchain"]
fn builds_and_stages_gio_app() {
    assert_builds_and_stages(
        "gio_app",
        "gio-app-fixture",
        "Gio App Fixture",
        "dev.fastforge.gio-app-fixture",
    );
}

#[test]
#[serial]
#[ignore = "runs go build with Ebitengine; needs Go toolchain"]
fn builds_and_stages_ebitengine_app() {
    assert_builds_and_stages(
        "ebitengine_app",
        "ebitengine-app-fixture",
        "Ebitengine App Fixture",
        "dev.fastforge.ebitengine-app-fixture",
    );
}

#[test]
#[serial]
#[ignore = "runs go build with Wails v3; needs Go and platform WebView toolchain"]
fn builds_and_stages_wails_app() {
    assert_builds_and_stages(
        "wails_app",
        "wails-app-fixture",
        "Wails App Fixture",
        "dev.fastforge.wails-app-fixture",
    );
}

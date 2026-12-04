//! Real-toolchain integration test for `GoAppBuilder` (native Go desktop
//! applications such as Fyne, Gio, Wails, and Ebitengine apps). Runs the
//! actual `go build` against `fixtures/go_app` and asserts on the staged
//! output for the current host OS.
//!
//! Requires `go` on `PATH`:
//! cargo test -p fastforge_app_builder --test go_builder -- --ignored --nocapture

mod support;

use fastforge_app_builder::{GoAppBuilder, Platform};
use serde_json::{Map, json};
use serial_test::serial;
use support::{WorkingDir, fixture_dir};

#[test]
#[serial]
#[ignore = "runs go build; needs Go on PATH"]
fn builds_and_stages_go_app_for_current_host() {
    let Some(platform) = Platform::current() else {
        return;
    };
    if !matches!(
        platform,
        Platform::MacOS | Platform::Windows | Platform::Linux
    ) {
        return;
    }

    let _cwd = WorkingDir::enter(&fixture_dir("go_app"));

    let mut args = Map::new();
    args.insert("version".into(), json!("0.1.0"));

    let (result, project) = GoAppBuilder
        .build(platform, args, None)
        .expect("go build and staging should succeed for fixtures/go_app");

    assert_eq!(project.app_name, "go-app-fixture");
    assert_eq!(project.binary_name, "go-app-fixture");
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
                Some("Go App Fixture.app")
            );
            assert!(app_bundle.join("Contents/MacOS/go-app-fixture").is_file());
            let plist = std::fs::read_to_string(app_bundle.join("Contents/Info.plist"))
                .expect("Info.plist should exist");
            assert!(plist.contains("<string>dev.fastforge.go-app-fixture</string>"));
            assert!(plist.contains("<string>Go App Fixture</string>"));
        }
        Platform::Windows => {
            assert!(result.output_files.is_empty());
            assert!(result.output_directory.join("go-app-fixture.exe").is_file());
        }
        Platform::Linux => {
            assert!(result.output_files.is_empty());
            assert!(result.output_directory.join("go-app-fixture").is_file());
        }
        _ => unreachable!(),
    }
}

//! Real-toolchain integration tests for `CargoAppBuilder` (native Cargo / Rust
//! desktop applications).
//!
//! `builds_and_stages_cargo_app_for_current_host` runs against the zero-dep
//! `fixtures/cargo_app` fixture by default. The real GUI framework fixtures
//! (`gpui_app`, `iced_app`, `egui_app`, `slint_app`, `dioxus_app`, `rune_app`)
//! are `#[ignore]`d because they compile full native GUI dependency graphs:
//!
//! ```sh
//! cargo test -p fastforge_engine --test cargo_builder -- --ignored --nocapture
//! ```

mod support;

use fastforge_engine::builder::{CargoAppBuilder, Platform};
use serde_json::Map;
use serial_test::serial;
use support::{WorkingDir, fixture_dir};

fn assert_builds_and_stages(
    fixture: &str,
    package: &str,
    display_name: &str,
    app_id: &str,
) -> Option<String> {
    let platform = Platform::current()?;
    if !matches!(
        platform,
        Platform::MacOS | Platform::Windows | Platform::Linux
    ) {
        return None;
    }

    let _cwd = WorkingDir::enter(&fixture_dir(fixture));

    let (result, project) = CargoAppBuilder
        .build(platform, Map::new(), None)
        .unwrap_or_else(|e| panic!("cargo build and staging failed for fixtures/{fixture}: {e}"));

    assert_eq!(project.package_name, package);
    assert_eq!(project.binary_name, package);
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
            assert!(app_bundle.join("Contents/MacOS").join(package).is_file());
            let plist = std::fs::read_to_string(app_bundle.join("Contents/Info.plist"))
                .expect("Info.plist should exist");
            assert!(plist.contains(&format!("<string>{app_id}</string>")));
            assert!(plist.contains(&format!("<string>{display_name}</string>")));
            Some(plist)
        }
        Platform::Windows => {
            assert!(result.output_files.is_empty());
            assert!(
                result
                    .output_directory
                    .join(format!("{package}.exe"))
                    .is_file()
            );
            None
        }
        Platform::Linux => {
            assert!(result.output_files.is_empty());
            assert!(result.output_directory.join(package).is_file());
            None
        }
        _ => unreachable!(),
    }
}

#[test]
#[serial]
fn builds_and_stages_cargo_app_for_current_host() {
    assert_builds_and_stages(
        "cargo_app",
        "cargo-app-fixture",
        "Cargo App Fixture",
        "dev.fastforge.cargo-app-fixture",
    );
}

#[test]
#[serial]
#[ignore = "compiles gpui from crates.io; run with --ignored"]
fn builds_and_stages_gpui_app() {
    assert_builds_and_stages(
        "gpui_app",
        "gpui-app-fixture",
        "GPUI App Fixture",
        "dev.fastforge.gpui-app-fixture",
    );
}

#[test]
#[serial]
#[ignore = "compiles iced from crates.io; run with --ignored"]
fn builds_and_stages_iced_app() {
    assert_builds_and_stages(
        "iced_app",
        "iced-app-fixture",
        "Iced App Fixture",
        "dev.fastforge.iced-app-fixture",
    );
}

#[test]
#[serial]
#[ignore = "compiles eframe/egui from crates.io; run with --ignored"]
fn builds_and_stages_egui_app() {
    assert_builds_and_stages(
        "egui_app",
        "egui-app-fixture",
        "egui App Fixture",
        "dev.fastforge.egui-app-fixture",
    );
}

#[test]
#[serial]
#[ignore = "compiles slint from crates.io; run with --ignored"]
fn builds_and_stages_slint_app() {
    assert_builds_and_stages(
        "slint_app",
        "slint-app-fixture",
        "Slint App Fixture",
        "dev.fastforge.slint-app-fixture",
    );
}

#[test]
#[serial]
#[ignore = "compiles dioxus desktop from crates.io; run with --ignored"]
fn builds_and_stages_dioxus_app() {
    assert_builds_and_stages(
        "dioxus_app",
        "dioxus-app-fixture",
        "Dioxus App Fixture",
        "dev.fastforge.dioxus-app-fixture",
    );
}

#[test]
#[serial]
#[ignore = "compiles rune from github.com/anomalyco/rune; run with --ignored"]
fn builds_and_stages_rune_app() {
    if let Some(plist) = assert_builds_and_stages(
        "rune_app",
        "rune-app-fixture",
        "Rune App Fixture",
        "dev.fastforge.rune-app-fixture",
    ) {
        assert!(
            plist.contains("<key>LSMinimumSystemVersion</key>\n    <string>13.0</string>"),
            "Info.plist should set LSMinimumSystemVersion to 13.0:\n{plist}"
        );
    }
}

//! Native Windows-tool tests. Run on Windows with Inno Setup 6 and Windows
//! SDK makeappx/signtool on PATH:
//! cargo test -p fastforge_engine --test windows_native -- --ignored --nocapture
//!
//! Uses a real Windows executable as the bundle. Installs and uninstalls the
//! generated EXE in a temporary directory; raw EXE is compiled only. MSIX is
//! unpacked and inspected. Optional MSIX_CERTIFICATE_PATH/PASSWORD and
//! MSIX_PUBLISHER enable signing without installing a certificate.
#![cfg(target_os = "windows")]

use std::path::{Path, PathBuf};
use std::process::Command;

use fastforge_core::Platform;
use fastforge_engine::packager::{
    AppPackager, PackageConfig, WindowsExePackager, WindowsMsixPackager,
};

fn write(path: &Path, contents: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, contents).unwrap();
}

fn run(command: &mut Command) -> String {
    let output = command.output().unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        output.status.success(),
        "{:?}: {}",
        command.get_program(),
        text
    );
    text
}

struct WorkingDirectory(PathBuf);
impl Drop for WorkingDirectory {
    fn drop(&mut self) {
        std::env::set_current_dir(&self.0).unwrap();
    }
}

/// Ensure a failed launch/assertion still removes the test installation.
struct InstalledApp(PathBuf);
impl Drop for InstalledApp {
    fn drop(&mut self) {
        let uninstaller = self.0.join("unins000.exe");
        if uninstaller.is_file() {
            let _ = Command::new(uninstaller)
                .args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"])
                .status();
        }
    }
}

#[test]
#[ignore = "installs an EXE in a temporary directory; needs Windows SDK and Inno Setup 6"]
fn native_exe_install_uninstall_and_msix_unpack() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let _cwd = WorkingDirectory(std::env::current_dir().unwrap());
    std::env::set_current_dir(root).unwrap();
    write(
        &root.join("pubspec.yaml"),
        "name: demo\nversion: 1.2.3+4\ndev_dependencies:\n  msix: any\nmsix_config:\n  capabilities: microphone,picturesLibrary,internetClient,runFullTrust\n  trim_logo: true\n",
    );
    write(
        &root.join(".fastforge/config.yaml"),
        &format!(
            "project:\n  display_name: Fastforge Packaging Test\n  app_id: dev.fastforge.smoke.{}\n  description: Native Windows packaging test\n  homepage: https://example.com\n",
            std::process::id()
        ),
    );
    write(
        &root.join(".fastforge/packaging/windows/shared/files/version.txt"),
        "${APP_VERSION}",
    );
    let bundle = root.join("build/windows/x64/runner/Release");
    std::fs::create_dir_all(&bundle).unwrap();
    let executable = Path::new(&std::env::var("SystemRoot").unwrap()).join("System32/whoami.exe");
    std::fs::copy(&executable, bundle.join("demo.exe")).unwrap();
    let artifacts = std::env::var_os("FASTFORGE_NATIVE_ARTIFACTS")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("artifacts"));
    for variant in ["generated", "raw"] {
        if variant == "raw" {
            write(
                &root.join(".fastforge/packaging/windows/exe/setup.iss"),
                include_str!(
                    "../../../examples/hello_world/.fastforge/packaging/windows/exe/setup.iss"
                ),
            );
            write(
                &root.join(".fastforge/packaging/windows/msix/AppxManifest.xml"),
                include_str!(
                    "../../../examples/hello_world/.fastforge/packaging/windows/msix/AppxManifest.xml"
                ),
            );
        }
        let mut config = PackageConfig {
            app_name: "demo".into(),
            app_binary_name: "demo".into(),
            app_version: "1.2.3+4".into(),
            build_mode: "release".into(),
            platform: Platform::Windows,
            flavor: None,
            channel: None,
            layout: None,
            artifact_name: Some(format!("{variant}.{{{{ext}}}}")),
            package_format: "exe".into(),
            is_installer: true,
            build_output_dir: bundle.clone(),
            build_output_files: vec![],
            output_dir: artifacts.clone(),
            packaging_root: None,
            environment: Default::default(),
        };
        if variant == "generated" {
            write(
                &root.join("windows/packaging/exe/make_config.yaml"),
                "privileges_required: lowest\nlocales: [en, pt_BR]\n",
            );
            let old = root.join("legacy");
            write(&old.join("legacy.dll"), "old");
            config.environment.insert(
                "FASTFORGE_WINDOWS_PREVIOUS_DIRS".into(),
                old.display().to_string(),
            );
            write(&bundle.join("旧资源/old.dll"), "original");
            write(&bundle.join("modified.ini"), "default");
            write(&bundle.join("linked/data"), "original");
        }
        let exe = WindowsExePackager
            .package(&config)
            .unwrap()
            .artifacts
            .remove(0);
        assert!(std::fs::metadata(&exe).unwrap().len() > 1024);
        println!("EXE {variant}: {}", exe.display());
        if variant == "generated" {
            let install = root.join("installed");
            let _installed = InstalledApp(install.clone());
            write(&install.join("legacy.dll"), "old");
            write(&install.join("personal.txt"), "mine");
            let inf = root.join("setup.inf");
            run(Command::new(&exe)
                .args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/SP-"])
                .arg("/LANG=brazilianportuguese")
                .arg(format!("/SAVEINF={}", inf.display()))
                .arg(format!("/DIR={}", install.display())));
            // Check the active language, since Setup can fall back to English.
            let settings = std::fs::read(inf).unwrap();
            let settings = String::from_utf8_lossy(&settings).replace('\0', "");
            assert!(settings.contains("Lang=brazilianportuguese"), "{settings}");
            assert_eq!(
                std::fs::read(install.join("demo.exe")).unwrap(),
                std::fs::read(&executable).unwrap()
            );
            assert_eq!(
                std::fs::read_to_string(install.join("version.txt")).unwrap(),
                "1.2.3+4"
            );
            assert!(!install.join("legacy.dll").exists());
            assert!(install.join("旧资源/old.dll").is_file());
            write(&install.join("modified.ini"), "custom");
            let outside = root.join("outside");
            std::fs::rename(install.join("linked"), &outside).unwrap();
            run(Command::new("cmd")
                .args(["/c", "mklink", "/J"])
                .arg(install.join("linked"))
                .arg(&outside));
            std::fs::remove_dir_all(bundle.join("旧资源")).unwrap();
            std::fs::remove_dir_all(bundle.join("linked")).unwrap();
            std::fs::remove_file(bundle.join("modified.ini")).unwrap();

            let mut next = config.clone();
            next.app_version = "1.2.4+5".into();
            next.artifact_name = Some("upgrade.{{ext}}".into());
            next.environment.remove("FASTFORGE_WINDOWS_PREVIOUS_DIRS");
            let upgrade = WindowsExePackager
                .package(&next)
                .unwrap()
                .artifacts
                .remove(0);
            run(Command::new(upgrade)
                .args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/SP-"])
                .arg(format!("/DIR={}", install.display())));
            std::fs::remove_dir(install.join("linked")).unwrap();
            assert!(!install.join("旧资源").exists());
            for (path, value) in [
                (install.join("modified.ini"), "custom"),
                (install.join("personal.txt"), "mine"),
                (outside.join("data"), "original"),
                (install.join("version.txt"), "1.2.4+5"),
            ] {
                assert_eq!(std::fs::read_to_string(path).unwrap(), value);
            }
            run(Command::new(install.join("demo.exe")).arg("/user"));
            run(Command::new(install.join("unins000.exe")).args([
                "/VERYSILENT",
                "/SUPPRESSMSGBOXES",
                "/NORESTART",
            ]));
            for _ in 0..100 {
                if !install.join("demo.exe").exists() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            assert!(
                !install.join("demo.exe").exists(),
                "uninstaller left the application installed"
            );
            println!("EXE install, launch and uninstall passed");
        }
        config.package_format = "msix".into();
        config.is_installer = false;
        let msix = WindowsMsixPackager::default()
            .package(&config)
            .unwrap()
            .artifacts
            .remove(0);
        let unpack = root.join(format!("unpacked-{variant}"));
        run(Command::new("makeappx")
            .arg("unpack")
            .arg("/p")
            .arg(&msix)
            .arg("/d")
            .arg(&unpack)
            .arg("/o"));
        assert_eq!(
            std::fs::read(unpack.join("demo.exe")).unwrap(),
            std::fs::read(&executable).unwrap()
        );
        assert_eq!(
            std::fs::read_to_string(unpack.join("version.txt")).unwrap(),
            "1.2.3+4"
        );
        assert!(unpack.join("AppxManifest.xml").is_file());
        for (name, dimensions) in [
            ("StoreLogo.png", (50, 50)),
            ("Square150x150Logo.png", (150, 150)),
            ("Square44x44Logo.png", (44, 44)),
        ] {
            let icon = image::open(unpack.join("Assets").join(name)).unwrap();
            assert_eq!((icon.width(), icon.height()), dimensions);
        }
        if std::env::var_os("MSIX_CERTIFICATE_PATH").is_some() {
            assert!(unpack.join("AppxSignature.p7x").is_file());
            if std::env::var_os("FASTFORGE_TEST_MSIX_INSTALL").is_some() {
                run(Command::new("signtool").args(["verify", "/pa"]).arg(&msix));
                // This opt-in test requires the caller to trust a disposable
                // development certificate. Packaging itself never installs it.
                run(Command::new("powershell").args(["-NoProfile", "-NonInteractive", "-Command",
                    "$ErrorActionPreference='Stop'; $manifest=[xml](Get-Content -LiteralPath $env:TEST_MANIFEST); $name=$manifest.Package.Identity.Name; try { Add-AppxPackage -Path $env:TEST_MSIX; if (!(Get-AppxPackage -Name $name)) { throw 'MSIX package not registered' } } finally { Get-AppxPackage -Name $name | Remove-AppxPackage }"])
                    .env("TEST_MANIFEST", unpack.join("AppxManifest.xml"))
                    .env("TEST_MSIX", &msix));
            }
        }
        println!(
            "MSIX {variant} pack, sign (when configured) and unpack: {}",
            msix.display()
        );
    }
}

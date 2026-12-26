//! Real-tool tests of the Linux packagers.
//!
//! Each test packages a small fake bundle (an ELF binary and a shared
//! library copied from the host) with the generated defaults plus shared
//! templates (named freely: they are installed under the app ID), inspects
//! the package with the format's own tools, and, when the host allows
//! unprivileged user namespaces (`unshare -r`), installs,
//! upgrades and removes it in a temporary root to check what the package
//! manager does with it (files, the `/usr/bin` link, configuration files).
//!
//! They are `#[ignore]`d: they need a Linux host with the format's tools
//! (`dpkg-deb`/`dpkg`, `rpmbuild`/`rpm`, `bsdtar`/`pacman`, `appimagetool`).
//! A test whose packaging tool is missing is skipped with a message; install
//! checks are skipped when the package manager or `unshare` is missing.
//!
//! ```sh
//! cargo test -p fastforge_engine --test linux_packagers -- --ignored --test-threads=1
//! ```

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

use fastforge_core::Platform;
use fastforge_engine::packager::{
    AppPackager, LinuxAppImagePackager, LinuxDebPackager, LinuxPacmanPackager, LinuxRpmPackager,
    PackageConfig,
};

/// The packagers read the project from the working directory.
static CWD: Mutex<()> = Mutex::new(());

const APP_ID: &str = "dev.example.hola";
const CONF: &str = "etc/dev.example.hola/app.conf";

struct Project {
    _tmp: tempfile::TempDir,
    root: PathBuf,
}

fn write(path: &Path, content: impl AsRef<[u8]>) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

/// The first existing file among `candidates`.
fn host_file(candidates: &[&str]) -> Option<PathBuf> {
    candidates.iter().map(PathBuf::from).find(|p| p.is_file())
}

fn project() -> Project {
    let tmp = tempfile::tempdir().unwrap();
    let root = std::path::absolute(tmp.path().join("hola")).unwrap();
    write(
        &root.join(".fastforge/config.yaml"),
        "project:\n  display_name: Hola\n  description: A packaging test app\n  \
         homepage: https://example.com\n  app_id: dev.example.hola\n  icon: icon.png\n  \
         license: MIT\n  maintainer: Test <test@example.com>\n",
    );
    let linux = root.join(".fastforge/packaging/linux/shared");
    write(
        &linux.join("hola.desktop"),
        "[Desktop Entry]\nType=Application\nName=${APP_DISPLAY_NAME}\n\
         Comment=${APP_DESCRIPTION}\nExec=${APP_BINARY_NAME}\nIcon=${APP_ID}\n\
         Categories=Development;\n",
    );
    write(
        &linux.join("${APP_ID}.metainfo.xml"),
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<component type=\"desktop-application\">\n  \
         <id>${APP_ID}</id>\n  <name>${APP_DISPLAY_NAME}</name>\n  \
         <launchable type=\"desktop-id\">${APP_ID}.desktop</launchable>\n</component>\n",
    );
    write(
        &linux.join("files/etc/${APP_ID}/app.conf"),
        "version=${APP_VERSION}\n",
    );
    image::DynamicImage::ImageRgba8(image::RgbaImage::new(300, 200))
        .save_with_format(root.join("icon.png"), image::ImageFormat::Png)
        .unwrap();

    // The bundle: an ELF binary (it needs libc, a system library that must
    // stay a dependency) and a shared library (private to the bundle).
    let bundle = root.join("build/bundle");
    std::fs::create_dir_all(bundle.join("lib")).unwrap();
    std::fs::create_dir_all(bundle.join("data")).unwrap();
    let binary = host_file(&["/usr/bin/true", "/bin/true"]).expect("no `true` binary");
    std::fs::copy(binary, bundle.join("hola")).unwrap();
    let library = host_file(&[
        "/usr/lib/libz.so.1",
        "/usr/lib64/libz.so.1",
        "/usr/lib/x86_64-linux-gnu/libz.so.1",
        "/lib/x86_64-linux-gnu/libz.so.1",
        "/usr/lib/aarch64-linux-gnu/libz.so.1",
    ]);
    match library {
        Some(library) => std::fs::copy(library, bundle.join("lib/libapp.so")).map(|_| ()),
        None => std::fs::write(bundle.join("lib/libapp.so"), "not an ELF file"),
    }
    .unwrap();
    write(&bundle.join("data/app.txt"), "data");
    Project { _tmp: tmp, root }
}

fn config(project: &Project, format: &str, version: &str) -> PackageConfig {
    PackageConfig {
        app_name: "hola".into(),
        app_binary_name: "hola".into(),
        app_version: version.into(),
        build_mode: "release".into(),
        platform: Platform::Linux,
        flavor: None,
        channel: None,
        layout: None,
        artifact_name: None,
        package_format: format.into(),
        is_installer: false,
        build_output_dir: project.root.join("build/bundle"),
        build_output_files: vec![],
        output_dir: project.root.join("dist"),
        packaging_root: None,
        environment: Default::default(),
    }
}

/// Packages `project` in its directory and returns the artifact.
fn package(project: &Project, packager: &dyn AppPackager, format: &str, version: &str) -> PathBuf {
    package_with_config(project, packager, config(project, format, version))
}

fn package_with_config(
    project: &Project,
    packager: &dyn AppPackager,
    cfg: PackageConfig,
) -> PathBuf {
    let _guard = CWD.lock().unwrap_or_else(|e| e.into_inner());
    let previous = std::env::current_dir().unwrap();
    std::env::set_current_dir(&project.root).unwrap();
    let result = packager.package(&cfg);
    std::env::set_current_dir(previous).unwrap();
    let artifact = result.unwrap().artifacts.remove(0);
    std::path::absolute(project.root.join(artifact)).unwrap()
}

fn has(tool: &str) -> bool {
    Command::new("sh")
        .args(["-c", &format!("command -v {} >/dev/null", tool)])
        .status()
        .is_ok_and(|s| s.success())
}

fn is_root() -> bool {
    Command::new("id")
        .arg("-u")
        .output()
        .is_ok_and(|out| out.status.success() && out.stdout == b"0\n")
}

fn userns() -> bool {
    if is_root() {
        return true;
    }
    Command::new("unshare")
        .args(["-r", "true"])
        .status()
        .is_ok_and(|s| s.success())
}

/// Runs `program args` and returns stdout, failing the test on an error.
fn run(program: &str, args: &[&str]) -> String {
    let out = Command::new(program).args(args).output().unwrap();
    assert!(
        out.status.success(),
        "{} {:?} failed:\n{}{}",
        program,
        args,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Runs `program args` as root in a user namespace; returns (success, output).
fn as_root(program: &str, args: &[&str]) -> (bool, String) {
    let mut command = if is_root() {
        Command::new(program)
    } else {
        let mut command = Command::new("unshare");
        command.args(["-r", program]);
        command
    };
    let out = command.args(args).output().unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out.status.success(), text)
}

fn as_root_ok(program: &str, args: &[&str]) -> String {
    let (ok, text) = as_root(program, args);
    assert!(ok, "{} {:?} failed:\n{}", program, args, text);
    text
}

fn skip(what: &str) {
    assert!(
        std::env::var_os("FASTFORGE_REQUIRE_NATIVE_TESTS").is_none(),
        "required native check skipped: {what}"
    );
    eprintln!("skipped: {}", what);
}

fn s(path: &Path) -> &str {
    path.to_str().unwrap()
}

/// Maintainer scripts run inside the temporary dpkg root, including Dart's
/// `/usr/bin/env sh` scripts. Never use --force-script-chrootless here: their
/// absolute paths must not reach the host's /usr/bin.
fn deb_root() -> tempfile::TempDir {
    let target = tempfile::tempdir().unwrap();
    let root = target.path();
    for dir in [
        "var/lib/dpkg/info",
        "var/lib/dpkg/updates",
        "bin",
        "usr/bin",
    ] {
        std::fs::create_dir_all(root.join(dir)).unwrap();
    }
    write(&root.join("var/lib/dpkg/status"), "");
    for name in ["sh", "env", "ln", "chmod", "rm"] {
        let source = host_file(&[&format!("/bin/{name}"), &format!("/usr/bin/{name}")])
            .unwrap_or_else(|| panic!("missing {name}"));
        let destination = if name == "sh" {
            root.join("bin/sh")
        } else {
            root.join(format!("usr/bin/{name}"))
        };
        std::fs::copy(&source, destination).unwrap();
        // Copy both shared libraries and the ELF interpreter, preserving
        // their absolute locations within the chroot.
        for library in run("ldd", &[s(&source)])
            .split_whitespace()
            .filter(|word| word.starts_with('/'))
        {
            let destination = root.join(library.trim_start_matches('/'));
            std::fs::create_dir_all(destination.parent().unwrap()).unwrap();
            std::fs::copy(library, destination).unwrap();
        }
    }
    // env inherits PATH; Arch's PATH can omit /bin entirely.
    std::fs::copy(root.join("bin/sh"), root.join("usr/bin/sh")).unwrap();
    target
}

#[test]
#[ignore = "needs Linux with dpkg-deb (and dpkg, ldd + unshare for install checks)"]
fn deb_follows_debian_conventions() {
    if !has("dpkg-deb") {
        return skip("dpkg-deb not found");
    }
    let project = project();
    let v1 = package(&project, &LinuxDebPackager, "deb", "1.2.3-beta.1+4");

    let fields = run("dpkg-deb", &["-f", s(&v1)]);
    assert!(fields.contains("Package: hola\n"), "{}", fields);
    // A pre-release sorts before the release.
    assert!(fields.contains("Version: 1.2.3~beta.1+4\n"), "{}", fields);
    assert!(fields.contains("Maintainer: Test <test@example.com>\n"));
    // The configured GTK dependency first, then what dpkg-shlibdeps finds
    // for the bundle's binaries (on a Debian-based host).
    let depends = fields
        .lines()
        .find(|line| line.starts_with("Depends: "))
        .unwrap_or_default();
    assert!(depends.starts_with("Depends: libgtk-3-0"), "{}", fields);
    if has("dpkg-shlibdeps") && std::path::Path::new("/var/lib/dpkg/status").exists() {
        assert!(depends.contains(", libc6 (>= "), "{}", fields);
    }
    assert!(fields.contains("Installed-Size: "));
    assert!(fields.contains("Description: A packaging test app\n"));

    let contents = run("dpkg-deb", &["-c", s(&v1)]);
    for line in contents.lines() {
        assert!(line.contains(" root/root "), "not owned by root: {}", line);
    }
    assert!(contents.contains("./usr/bin/hola -> /opt/hola/hola"));
    assert!(contents.contains("./usr/share/applications/dev.example.hola.desktop"));
    assert!(contents.contains("./usr/share/metainfo/dev.example.hola.metainfo.xml"));
    assert!(contents.contains("./usr/share/icons/hicolor/256x256/apps/dev.example.hola.png"));
    assert!(contents.contains(&format!("./{}", CONF)));

    let control = tempfile::tempdir().unwrap();
    run("dpkg-deb", &["-e", s(&v1), s(control.path())]);
    assert_eq!(
        std::fs::read_to_string(control.path().join("conffiles")).unwrap(),
        format!("/{}\n", CONF)
    );
    let md5sums = std::fs::read_to_string(control.path().join("md5sums")).unwrap();
    assert!(md5sums.contains("  opt/hola/hola\n"));
    assert!(md5sums.contains(&format!("  {}\n", CONF)));
    assert!(control.path().join("postinst").is_file());
    assert!(!control.path().join("postrm").exists());
    if !has("dpkg") || !has("ldd") || !userns() {
        return skip("deb install checks (dpkg, ldd or unshare missing)");
    }
    let target = deb_root();
    let root = target.path();
    let dpkg = |args: &[&str]| -> (bool, String) {
        let mut all = vec!["--root", s(root), "--log=/dev/null"];
        all.extend_from_slice(args);
        as_root("dpkg", &all)
    };

    // The GTK dependency is enforced ...
    let (ok, out) = dpkg(&["-i", s(&v1)]);
    assert!(!ok && out.contains("libgtk-3-0"), "{}", out);
    // ... and, forced past it, the package installs.
    let (ok, out) = dpkg(&["--force-depends", "-i", s(&v1)]);
    assert!(ok, "{}", out);
    assert!(root.join("opt/hola/hola").is_file());
    assert_eq!(
        std::fs::read_link(root.join("usr/bin/hola")).unwrap(),
        Path::new("/opt/hola/hola")
    );
    assert_eq!(
        std::fs::read_to_string(root.join(CONF)).unwrap(),
        "version=1.2.3-beta.1+4\n"
    );

    // A local change to a configuration file survives an upgrade.
    std::fs::write(root.join(CONF), "local=1\n").unwrap();
    let v2 = package(&project, &LinuxDebPackager, "deb", "1.2.3+5");
    let (ok, out) = dpkg(&["--force-depends", "--force-confold", "-i", s(&v2)]);
    assert!(ok, "{}", out);
    assert_eq!(
        std::fs::read_to_string(root.join(CONF)).unwrap(),
        "local=1\n"
    );
    let status = std::fs::read_to_string(root.join("var/lib/dpkg/status")).unwrap();
    assert!(status.contains("Version: 1.2.3+5\n"), "{}", status);

    // Removing keeps configuration files; purging deletes them.
    let (ok, out) = dpkg(&["-r", "hola"]);
    assert!(ok, "{}", out);
    assert!(!root.join("opt/hola").exists());
    assert!(root.join("usr/bin/hola").symlink_metadata().is_err());
    assert!(root.join(CONF).is_file());
    let (ok, out) = dpkg(&["-P", "hola"]);
    assert!(ok, "{}", out);
    assert!(!root.join(CONF).exists());
}

#[test]
#[ignore = "needs Linux with dpkg-deb, dpkg, ldd, chroot and root or unshare"]
fn deb_upgrades_dart_layout_and_restores_the_launch_command() {
    if !has("dpkg-deb") || !has("dpkg") || !has("ldd") || !has("chroot") || !userns() {
        return skip("legacy DEB upgrade needs dpkg-deb, dpkg, ldd, chroot and root or unshare");
    }
    let project = project();
    let legacy = project.root.join("legacy");
    write(
        &legacy.join("DEBIAN/control"),
        format!(
            "Package: hola\nVersion: 1.0.0\nArchitecture: {}\n\
             Maintainer: Test <test@example.com>\nDescription: Dart legacy package\n",
            run("dpkg", &["--print-architecture"]).trim(),
        ),
    );
    std::fs::create_dir_all(legacy.join("opt/hola")).unwrap();
    std::fs::copy(
        project.root.join("build/bundle/hola"),
        legacy.join("opt/hola/hola"),
    )
    .unwrap();
    // Exact default commands from Dart's MakeDebConfig. The link is made
    // by postinst, and old postrm removes it even when invoked for upgrade.
    for (name, script) in [
        (
            "postinst",
            "#!/usr/bin/env sh\nln -s /opt/hola/hola /usr/bin/hola\nchmod +x /usr/bin/hola\nexit 0\n",
        ),
        ("postrm", "#!/usr/bin/env sh\nrm /usr/bin/hola\nexit 0\n"),
    ] {
        let path = legacy.join("DEBIAN").join(name);
        write(&path, script);
        run("chmod", &["755", s(&path)]);
    }
    let legacy_deb = project.root.join("legacy.deb");
    run(
        "dpkg-deb",
        &["--build", "--root-owner-group", s(&legacy), s(&legacy_deb)],
    );
    let native = package(&project, &LinuxDebPackager, "deb", "1.2.3+4");
    let target = deb_root();
    let root = target.path();
    let dpkg = |args: &[&str]| {
        let mut all = vec!["--root", s(root), "--log=/dev/null", "--force-depends"];
        all.extend_from_slice(args);
        as_root_ok("dpkg", &all)
    };
    dpkg(&["-i", s(&legacy_deb)]);
    assert_eq!(
        std::fs::read_link(root.join("usr/bin/hola")).unwrap(),
        Path::new("/opt/hola/hola")
    );
    dpkg(&["-i", s(&native)]);
    assert_eq!(
        std::fs::read_link(root.join("usr/bin/hola"))
            .expect("Dart postrm removed the native launch command"),
        Path::new("/opt/hola/hola"),
    );
    as_root_ok("chroot", &[s(root), "/usr/bin/hola"]);
    // The restored link stays package-owned: another native upgrade must
    // retain it, and remove/purge must clean it without an rm script.
    let native_v2 = package(&project, &LinuxDebPackager, "deb", "1.2.3+5");
    dpkg(&["-i", s(&native_v2)]);
    assert_eq!(
        std::fs::read_link(root.join("usr/bin/hola")).unwrap(),
        Path::new("/opt/hola/hola")
    );
    dpkg(&["-r", "hola"]);
    assert!(root.join("usr/bin/hola").symlink_metadata().is_err());
    assert!(!root.join("opt/hola").exists());
    dpkg(&["-P", "hola"]);
}

#[test]
#[cfg(unix)]
#[ignore = "needs Linux with dpkg-deb"]
fn deb_preserves_raw_postinst_and_overlay_links() {
    if !has("dpkg-deb") {
        return skip("dpkg-deb not found");
    }
    let project = project();
    let directory = project.root.join(".fastforge/packaging/linux/deb");
    let raw_script = "#!/bin/sh\n# Project-owned lifecycle\nexit 0\n";
    write(&directory.join("postinst"), raw_script);
    let artifact = package(&project, &LinuxDebPackager, "deb", "1.2.3+4");
    let control = tempfile::tempdir().unwrap();
    run("dpkg-deb", &["-e", s(&artifact), s(control.path())]);
    assert_eq!(
        std::fs::read_to_string(control.path().join("postinst")).unwrap(),
        raw_script
    );

    std::fs::remove_file(directory.join("postinst")).unwrap();
    let overlay_link = directory.join("files/usr/bin/hola");
    std::fs::create_dir_all(overlay_link.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink("../../opt/custom/hola", &overlay_link).unwrap();
    let artifact = package(&project, &LinuxDebPackager, "deb", "1.2.3+5");
    let payload = tempfile::tempdir().unwrap();
    run("dpkg-deb", &["-x", s(&artifact), s(payload.path())]);
    assert_eq!(
        std::fs::read_link(payload.path().join("usr/bin/hola")).unwrap(),
        Path::new("../../opt/custom/hola")
    );
    let control = tempfile::tempdir().unwrap();
    run("dpkg-deb", &["-e", s(&artifact), s(control.path())]);
    let postinst = std::fs::read_to_string(control.path().join("postinst")).unwrap();
    assert!(postinst.contains("'../../opt/custom/hola'"));
    assert!(!postinst.contains("'/opt/hola/hola'"));
}

#[test]
#[ignore = "needs Linux with rpmbuild (and rpm + unshare for install checks)"]
fn rpm_follows_rpm_conventions() {
    if !has("rpmbuild") {
        return skip("rpmbuild not found");
    }
    let project = project();
    let v1 = package(&project, &LinuxRpmPackager, "rpm", "1.2.3-beta.1+4");

    let info = run(
        "rpm",
        &[
            "-qp",
            "--qf",
            "%{NAME}|%{VERSION}|%{RELEASE}|%{LICENSE}|%{SUMMARY}|%{PACKAGER}\n",
            s(&v1),
        ],
    );
    let release_prefix = "hola|1.2.3~beta.1|4";
    assert!(info.starts_with(release_prefix), "{}", info);
    assert!(info.contains("|MIT|A packaging test app|Test <test@example.com>"));

    // The bundle's own libraries are neither provided nor required, while
    // system libraries (libc here) stay required.
    let provides = run("rpm", &["-qp", "--provides", s(&v1)]);
    assert!(!provides.contains("libz"), "{}", provides);
    let requires = run("rpm", &["-qp", "--requires", s(&v1)]);
    assert!(requires.contains("libc.so.6"), "{}", requires);
    assert!(!requires.contains("libapp"), "{}", requires);

    let files = run("rpm", &["-qlvp", s(&v1)]);
    for line in files.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        assert_eq!((cols[2], cols[3]), ("root", "root"), "{}", line);
        assert!(!cols[0].contains('s'), "setuid/setgid: {}", line);
    }
    assert!(files.contains("/usr/bin/hola -> /opt/hola/hola"));
    assert!(files.contains("/usr/share/applications/dev.example.hola.desktop"));
    // The package owns the directories it creates, not the system's.
    let dirs: Vec<&str> = files
        .lines()
        .filter(|l| l.starts_with('d'))
        .map(|l| l.split_whitespace().last().unwrap())
        .collect();
    assert!(dirs.contains(&"/etc/dev.example.hola"), "{:?}", dirs);
    assert!(dirs.contains(&"/opt/hola"), "{:?}", dirs);
    assert!(!dirs.contains(&"/usr/share/applications"), "{:?}", dirs);
    let config = run("rpm", &["-qcp", s(&v1)]);
    assert_eq!(config.trim(), format!("/{}", CONF));

    if !has("rpm") || !userns() {
        return skip("rpm install checks (rpm or unshare missing)");
    }
    let target = tempfile::tempdir().unwrap();
    let root = target.path();
    // fastforge does not sign packages; rpm 6 refuses unsigned ones unless told.
    let rpm = |args: &[&str]| -> (bool, String) {
        let mut all = vec!["--root", s(root), "--nosignature"];
        all.extend_from_slice(args);
        as_root("rpm", &all)
    };
    as_root_ok("rpm", &["--root", s(root), "--initdb"]);
    let (ok, out) = rpm(&["-i", s(&v1)]);
    assert!(!ok && out.contains("libc.so.6"), "{}", out);
    let (ok, out) = rpm(&["-i", "--nodeps", s(&v1)]);
    assert!(ok, "{}", out);
    assert!(root.join("opt/hola/hola").is_file());
    assert!(root.join("usr/bin/hola").symlink_metadata().is_ok());

    std::fs::write(root.join(CONF), "local=1\n").unwrap();
    let v2 = package(&project, &LinuxRpmPackager, "rpm", "1.2.3+5");
    let (ok, out) = rpm(&["-U", "--nodeps", s(&v2)]);
    assert!(ok, "{}", out);
    // %config(noreplace): the local change stays, the new file is .rpmnew.
    assert_eq!(
        std::fs::read_to_string(root.join(CONF)).unwrap(),
        "local=1\n"
    );
    assert!(root.join(format!("{}.rpmnew", CONF)).is_file());

    let (ok, out) = rpm(&["-e", "hola"]);
    assert!(ok, "{}", out);
    assert!(!root.join("opt/hola").exists());
    assert!(root.join("usr/bin/hola").symlink_metadata().is_err());
    assert!(root.join(format!("{}.rpmsave", CONF)).is_file());
}

#[test]
#[ignore = "needs Linux with bsdtar (and pacman + unshare for install checks)"]
fn pacman_follows_makepkg_conventions() {
    if !has("bsdtar") {
        return skip("bsdtar not found");
    }
    let project = project();
    let v1 = package(&project, &LinuxPacmanPackager, "pacman", "1.2.3-beta.1+4");
    assert!(s(&v1).ends_with(".pkg.tar.zst"), "{}", v1.display());

    let listing = run("bsdtar", &["-tvf", s(&v1)]);
    for line in listing.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        assert_eq!((cols[2], cols[3]), ("root", "root"), "{}", line);
    }
    let pkginfo = run("bsdtar", &["-xOf", s(&v1), ".PKGINFO"]);
    assert!(pkginfo.contains("pkgname = hola\n"), "{}", pkginfo);
    assert!(pkginfo.contains("pkgver = 1.2.3beta.1-4\n"));
    assert!(pkginfo.contains("license = MIT\n"));
    assert!(pkginfo.contains("depend = gtk3\n"));
    assert!(pkginfo.contains(&format!("backup = {}\n", CONF)));
    assert!(pkginfo.contains("\nsize = "));
    assert!(pkginfo.contains("\nbuilddate = "));
    let entries = run("bsdtar", &["-tf", s(&v1)]);
    assert!(entries.starts_with(".MTREE\n.PKGINFO\n"), "{}", entries);
    assert!(!entries.contains(".INSTALL"));

    if !has("pacman") || !userns() {
        return skip("pacman install checks (pacman or unshare missing)");
    }
    let target = tempfile::tempdir().unwrap();
    let root = target.path();
    std::fs::create_dir_all(root.join("var/lib/pacman")).unwrap();
    std::fs::create_dir_all(root.join("hooks")).unwrap();
    let dbpath = root.join("var/lib/pacman");
    let logfile = root.join("pacman.log");
    let hookdir = root.join("hooks");
    let cachedir = root.join("cache");
    std::fs::create_dir_all(&cachedir).unwrap();
    let supports_sandbox = Command::new("pacman")
        .args(["--disable-sandbox", "--version"])
        .output()
        .is_ok_and(|out| out.status.success());
    let pacman = |args: &[&str]| -> (bool, String) {
        let mut all = vec![
            "--root",
            s(root),
            "--dbpath",
            s(&dbpath),
            "--logfile",
            s(&logfile),
            "--hookdir",
            s(&hookdir),
            "--cachedir",
            s(&cachedir),
            // The download sandbox switches users, which a user namespace
            // cannot do.
            "--noconfirm",
            "--noscriptlet",
        ];
        if supports_sandbox {
            all.push("--disable-sandbox");
        }
        all.extend_from_slice(args);
        as_root("pacman", &all)
    };
    let (ok, out) = pacman(&["-U", "--nodeps", "--nodeps", s(&v1)]);
    assert!(ok, "{}", out);
    assert!(root.join("opt/hola/hola").is_file());
    assert!(root.join("usr/bin/hola").symlink_metadata().is_ok());

    std::fs::write(root.join(CONF), "local=1\n").unwrap();
    let v2 = package(&project, &LinuxPacmanPackager, "pacman", "1.2.3+5");
    let (ok, out) = pacman(&["-U", "--nodeps", "--nodeps", s(&v2)]);
    assert!(ok, "{}", out);
    // `backup`: the local change stays, the new file is .pacnew.
    assert_eq!(
        std::fs::read_to_string(root.join(CONF)).unwrap(),
        "local=1\n"
    );
    assert!(root.join(format!("{}.pacnew", CONF)).is_file());

    let (ok, out) = pacman(&["-R", "hola"]);
    assert!(ok, "{}", out);
    assert!(!root.join("opt/hola").exists());
    assert!(root.join("usr/bin/hola").symlink_metadata().is_err());
    assert!(root.join(format!("{}.pacsave", CONF)).is_file());
}

/// Reproduce Dart's installed RPM layout, then upgrade with the native
/// packager. Package identity differs from the binary name deliberately.
#[test]
#[ignore = "needs Linux with rpmbuild, rpm and root or unshare"]
fn rpm_upgrades_dart_layout_and_preserves_the_old_launch_command() {
    if !has("rpmbuild") || !has("rpm") || !userns() {
        return skip("legacy RPM upgrade needs rpmbuild, rpm and root or unshare");
    }
    let project = project();
    let legacy_build = project.root.join("legacy");
    for dir in ["BUILD", "BUILDROOT", "RPMS", "SOURCES", "SPECS", "SRPMS"] {
        std::fs::create_dir_all(legacy_build.join(dir)).unwrap();
    }
    let spec = legacy_build.join("SPECS/legacy.spec");
    write(
        &spec,
        format!(
            r#"%global debug_package %{{nil}}
%global _build_id_links none
Name: hola-package
Version: 1.2.2
Release: 1
Summary: Legacy Dart layout
License: MIT
%description
Legacy Dart layout
%install
mkdir -p %{{buildroot}}/usr/share/hola-package %{{buildroot}}/usr/bin
cp -a {}/. %{{buildroot}}/usr/share/hola-package/
ln -s /usr/share/hola-package/hola %{{buildroot}}/usr/bin/hola-package
%files
/usr/share/hola-package
/usr/bin/hola-package
"#,
            project.root.join("build/bundle").display()
        ),
    );
    run(
        "rpmbuild",
        &[
            "--define",
            &format!("_topdir {}", legacy_build.display()),
            "-bb",
            s(&spec),
        ],
    );
    let legacy = std::fs::read_dir(legacy_build.join("RPMS"))
        .unwrap()
        .flatten()
        .flat_map(|dir| std::fs::read_dir(dir.path()).unwrap().flatten())
        .map(|entry| entry.path())
        .find(|path| path.extension().is_some_and(|ext| ext == "rpm"))
        .unwrap();
    write(
        &project.root.join("linux/packaging/rpm/make_config.yaml"),
        "package_name: hola-package\n",
    );
    let native = package(&project, &LinuxRpmPackager, "rpm", "1.2.3+4");
    let target = tempfile::tempdir().unwrap();
    let root = target.path();
    as_root_ok("rpm", &["--root", s(root), "--initdb"]);
    as_root_ok(
        "rpm",
        &[
            "--root",
            s(root),
            "--nosignature",
            "-i",
            "--nodeps",
            s(&legacy),
        ],
    );
    assert!(root.join("usr/share/hola-package/hola").is_file());
    as_root_ok(
        "rpm",
        &[
            "--root",
            s(root),
            "--nosignature",
            "-U",
            "--nodeps",
            s(&native),
        ],
    );
    assert!(
        !root.join("usr/share/hola-package").exists(),
        "legacy bundle was left behind"
    );
    for command in ["hola", "hola-package"] {
        assert_eq!(
            std::fs::read_link(root.join("usr/bin").join(command)).unwrap(),
            Path::new("/opt/hola/hola")
        );
    }
    assert!(root.join("opt/hola/hola").is_file());
    as_root_ok(
        "rpm",
        &["--root", s(root), "--nosignature", "-e", "hola-package"],
    );
    for path in ["opt/hola", "usr/bin/hola", "usr/bin/hola-package"] {
        assert!(
            root.join(path).symlink_metadata().is_err(),
            "left behind {path}"
        );
    }
}

#[test]
#[ignore = "needs Linux with appimagetool"]
fn appimage_lays_out_the_app_dir() {
    if !has("appimagetool") {
        return skip("appimagetool not found");
    }
    let project = project();
    let image = package(&project, &LinuxAppImagePackager, "appimage", "1.2.3+4");
    let extract = tempfile::tempdir().unwrap();
    let out = Command::new(&image)
        .arg("--appimage-extract")
        .current_dir(extract.path())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let app_dir = extract.path().join("squashfs-root");
    assert!(app_dir.join(format!("{}.desktop", APP_ID)).is_file());
    assert!(app_dir.join(format!("{}.png", APP_ID)).is_file());
    assert!(app_dir.join("AppRun").is_file());
    assert!(
        app_dir
            .join("usr/share/metainfo/dev.example.hola.metainfo.xml")
            .is_file()
    );
    // Only `usr/` of the shared overlay goes into an AppDir.
    assert!(!app_dir.join("etc").exists());
    let desktop = std::fs::read_to_string(app_dir.join(format!("{}.desktop", APP_ID))).unwrap();
    assert!(desktop.contains("Exec=hola\n"), "{}", desktop);
    assert!(desktop.contains("Icon=dev.example.hola\n"));
}

fn project_with_custom_install_dir() -> Project {
    let project = project();
    write(
        &project.root.join(".fastforge/config.yaml"),
        "project:\n  display_name: Hola\n  description: A packaging test app\n  \
         homepage: https://example.com\n  app_id: dev.example.hola\n  \
         package_name: com.example.hola\n  install_dir: /opt/apps/${PACKAGE_NAME}\n  \
         icon: icon.png\n  license: MIT\n  maintainer: Test <test@example.com>\n",
    );
    write(
        &project
            .root
            .join(".fastforge/packaging/linux/shared/files/etc/${APP_ID}/install.conf"),
        "dir=${INSTALL_DIR}\n",
    );
    project
}

#[test]
#[ignore = "needs Linux with dpkg-deb"]
fn deb_uses_custom_install_dir() {
    if !has("dpkg-deb") {
        return skip("dpkg-deb not found");
    }
    let project = project_with_custom_install_dir();
    let artifact = package(&project, &LinuxDebPackager, "deb", "1.2.3+4");

    let contents = run("dpkg-deb", &["-c", s(&artifact)]);
    assert!(
        contents.contains("./opt/apps/com.example.hola/hola"),
        "{contents}"
    );
    assert!(
        contents.contains("./usr/bin/hola -> /opt/apps/com.example.hola/hola"),
        "{contents}"
    );
    assert!(!contents.contains("./opt/hola/"), "{contents}");

    let payload = tempfile::tempdir().unwrap();
    run("dpkg-deb", &["-x", s(&artifact), s(payload.path())]);
    assert_eq!(
        std::fs::read_to_string(payload.path().join("etc/dev.example.hola/install.conf")).unwrap(),
        "dir=/opt/apps/com.example.hola\n"
    );

    let control = tempfile::tempdir().unwrap();
    run("dpkg-deb", &["-e", s(&artifact), s(control.path())]);
    let md5sums = std::fs::read_to_string(control.path().join("md5sums")).unwrap();
    assert!(
        md5sums.contains("  opt/apps/com.example.hola/hola\n"),
        "{md5sums}"
    );
    let postinst = std::fs::read_to_string(control.path().join("postinst")).unwrap();
    assert!(
        postinst.contains("'/opt/apps/com.example.hola/hola'"),
        "{postinst}"
    );
}

#[test]
#[ignore = "needs Linux with rpmbuild and rpm"]
fn rpm_uses_custom_install_dir() {
    if !has("rpmbuild") {
        return skip("rpmbuild not found");
    }
    let project = project_with_custom_install_dir();
    let artifact = package(&project, &LinuxRpmPackager, "rpm", "1.2.3+4");

    // Dots in the custom install_dir are regex-escaped in __provides_exclude_from.
    let provides = run("rpm", &["-qp", "--provides", s(&artifact)]);
    assert!(!provides.contains("libz"), "{provides}");
    let requires = run("rpm", &["-qp", "--requires", s(&artifact)]);
    assert!(requires.contains("libc.so.6"), "{requires}");
    assert!(!requires.contains("libapp"), "{requires}");

    let files = run("rpm", &["-qlvp", s(&artifact)]);
    assert!(files.contains("/opt/apps/com.example.hola/hola"), "{files}");
    assert!(
        files.contains("/usr/bin/hola -> /opt/apps/com.example.hola/hola"),
        "{files}"
    );
    assert!(
        files.contains("/usr/bin/com.example.hola -> /opt/apps/com.example.hola/hola"),
        "{files}"
    );
    assert!(!files.contains("/opt/hola"), "{files}");
    let dirs: Vec<&str> = files
        .lines()
        .filter(|l| l.starts_with('d'))
        .map(|l| l.split_whitespace().last().unwrap())
        .collect();
    assert!(dirs.contains(&"/opt/apps/com.example.hola"), "{dirs:?}");
    assert!(!dirs.contains(&"/opt/apps"), "{dirs:?}");
}

#[test]
#[ignore = "needs Linux with bsdtar"]
fn pacman_follows_custom_install_dir() {
    if !has("bsdtar") {
        return skip("bsdtar not found");
    }
    let project = project_with_custom_install_dir();
    let artifact = package(&project, &LinuxPacmanPackager, "pacman", "1.2.3+4");

    let listing = run("bsdtar", &["-tvf", s(&artifact)]);
    assert!(
        listing.contains("opt/apps/com.example.hola/hola"),
        "{listing}"
    );
    assert!(
        listing.contains("usr/bin/hola -> /opt/apps/com.example.hola/hola"),
        "{listing}"
    );
    assert!(!listing.contains("opt/hola/"), "{listing}");

    let pkginfo = run("bsdtar", &["-xOf", s(&artifact), ".PKGINFO"]);
    assert!(
        pkginfo.contains("pkgname = com.example.hola\n"),
        "{pkginfo}"
    );
    let conf = run(
        "bsdtar",
        &["-xOf", s(&artifact), "etc/dev.example.hola/install.conf"],
    );
    assert_eq!(conf, "dir=/opt/apps/com.example.hola\n");
}

#[test]
#[ignore = "needs Linux with dpkg-deb (and dpkg, ldd + unshare for install checks)"]
fn deb_uos_layout_follows_store_spec() {
    if !has("dpkg-deb") {
        return skip("dpkg-deb not found");
    }
    // Start from the project that has shared/files/etc/... AND custom
    // project.install_dir + package_name to prove UOS ignores both and does
    // not leak shared/ files or /usr/.
    let project = project_with_custom_install_dir();
    write(
        &project.root.join("linux/packaging/deb/make_config.yaml"),
        "postinstall_scripts:\n  - echo should-be-ignored\npostuninstall_scripts:\n  - echo should-be-ignored\n",
    );

    let mut cfg = config(&project, "deb", "1.2.3+4");
    cfg.layout = Some("uos".into());
    let v1 = package_with_config(&project, &LinuxDebPackager, cfg.clone());

    let fields = run("dpkg-deb", &["-f", s(&v1)]);
    assert!(fields.contains(&format!("Package: {APP_ID}\n")), "{fields}");
    assert!(fields.contains("Version: 1.2.3.4\n"), "{fields}");
    assert!(fields.contains("Installed-Size: "), "{fields}");
    assert!(
        fields.contains("Maintainer: Test <test@example.com>\n"),
        "{fields}"
    );

    // Verify archive contents stay strictly under ./opt/apps/<appid>/ with no
    // ./usr/ or ./etc/ entries.
    let contents = run("dpkg-deb", &["-c", s(&v1)]);
    for line in contents.lines() {
        assert!(line.contains(" root/root "), "not owned by root: {line}");
        let path = line.split_whitespace().last().unwrap_or_default();
        assert!(
            path == "./"
                || path == "./opt/"
                || path == "./opt/apps/"
                || path.starts_with(&format!("./opt/apps/{APP_ID}")),
            "unexpected path outside /opt/apps/{APP_ID}: {line}"
        );
    }
    assert!(!contents.contains("./usr/"), "{contents}");
    assert!(!contents.contains("./etc/"), "{contents}");
    assert!(
        contents.contains(&format!("./opt/apps/{APP_ID}/files/hola")),
        "{contents}"
    );
    assert!(
        contents.contains(&format!("./opt/apps/{APP_ID}/info")),
        "{contents}"
    );
    assert!(
        contents.contains(&format!(
            "./opt/apps/{APP_ID}/entries/applications/{APP_ID}.desktop"
        )),
        "{contents}"
    );
    assert!(
        contents.contains(&format!(
            "./opt/apps/{APP_ID}/entries/icons/hicolor/256x256/apps/{APP_ID}.png"
        )),
        "{contents}"
    );

    // Control archive: has control & md5sums, NO postinst/postrm.
    let control = tempfile::tempdir().unwrap();
    run("dpkg-deb", &["-e", s(&v1), s(control.path())]);
    let md5sums = std::fs::read_to_string(control.path().join("md5sums")).unwrap();
    assert!(
        md5sums.contains(&format!("  opt/apps/{APP_ID}/files/hola\n")),
        "{md5sums}"
    );
    assert!(
        md5sums.contains(&format!("  opt/apps/{APP_ID}/info\n")),
        "{md5sums}"
    );
    assert!(!control.path().join("postinst").exists());
    assert!(!control.path().join("postrm").exists());
    assert!(!control.path().join("preinst").exists());
    assert!(!control.path().join("prerm").exists());

    // Extract payload and verify info JSON and .desktop entry.
    let payload = tempfile::tempdir().unwrap();
    run("dpkg-deb", &["-x", s(&v1), s(payload.path())]);
    let info_raw =
        std::fs::read_to_string(payload.path().join(format!("opt/apps/{APP_ID}/info"))).unwrap();
    let info: serde_json::Value = serde_json::from_str(&info_raw).unwrap();
    assert_eq!(info["appid"], APP_ID);
    assert_eq!(info["name"], "Hola");
    assert_eq!(info["version"], "1.2.3.4");
    assert!(info["arch"].as_array().is_some_and(|a| !a.is_empty()));
    assert_eq!(info["permissions"]["autostart"], false);

    let desktop = std::fs::read_to_string(payload.path().join(format!(
        "opt/apps/{APP_ID}/entries/applications/{APP_ID}.desktop"
    )))
    .unwrap();
    assert!(
        desktop.contains(&format!("Exec=/opt/apps/{APP_ID}/files/hola %U")),
        "{desktop}"
    );
    assert!(desktop.contains(&format!("Icon={APP_ID}")), "{desktop}");

    // Custom `.fastforge/packaging/linux/deb-uos/info` template rendering.
    write(
        &project.root.join(".fastforge/packaging/linux/deb-uos/info"),
        r#"{
  "appid": "${APP_ID}",
  "name": "${APP_DISPLAY_NAME}",
  "version": "${PACKAGE_VERSION}",
  "arch": ["${PACKAGE_ARCH}"],
  "permissions": {
    "trayicon": true
  }
}
"#,
    );
    let mut cfg_custom = cfg.clone();
    cfg_custom.app_version = "1.2.3+5".into();
    let v2 = package_with_config(&project, &LinuxDebPackager, cfg_custom);
    let payload2 = tempfile::tempdir().unwrap();
    run("dpkg-deb", &["-x", s(&v2), s(payload2.path())]);
    let info2_raw =
        std::fs::read_to_string(payload2.path().join(format!("opt/apps/{APP_ID}/info"))).unwrap();
    let info2: serde_json::Value = serde_json::from_str(&info2_raw).unwrap();
    assert_eq!(info2["appid"], APP_ID);
    assert_eq!(info2["version"], "1.2.3.5");
    assert_eq!(info2["permissions"]["trayicon"], true);

    if !has("dpkg") || !has("ldd") || !userns() {
        return skip("deb uos install checks (dpkg, ldd or unshare missing)");
    }
    let target = deb_root();
    let root = target.path();
    let dpkg = |args: &[&str]| -> (bool, String) {
        let mut all = vec!["--root", s(root), "--log=/dev/null"];
        all.extend_from_slice(args);
        as_root("dpkg", &all)
    };
    let (ok, out) = dpkg(&["--force-depends", "-i", s(&v2)]);
    assert!(ok, "{out}");
    assert!(root.join(format!("opt/apps/{APP_ID}/files/hola")).is_file());
    assert!(root.join(format!("opt/apps/{APP_ID}/info")).is_file());
    assert!(!root.join("usr/share/applications").exists());

    let (ok, out) = dpkg(&["-r", APP_ID]);
    assert!(ok, "{out}");
    assert!(!root.join(format!("opt/apps/{APP_ID}")).exists());
}

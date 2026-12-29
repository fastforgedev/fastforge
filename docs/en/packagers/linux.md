# Linux

English | [简体中文](../../zh-Hans/packagers/linux.md)

Fastforge packages Flutter Linux applications as [AppImage](#appimage), [DEB](#deb), [RPM](#rpm), [Pacman](#pacman), [Flatpak](#flatpak), [Nix](#nix), [ZIP, or a direct copy](#zip-and-direct).

Also supports [tar.gz](tar-gz.md) archives without external compression tools.

## Supported Formats

| Build system    | `package` status                                              |
| --------------- | ------------------------------------------------------------- |
| Flutter Builder | AppImage, DEB, RPM, Pacman, Flatpak, Nix, ZIP, and direct through CLI/action |

Linux packaging requires a Flutter project (`pubspec.yaml`). The build runs only on a Linux host; on other hosts `fastforge package` skips the target with a warning. The packagers use the bundle directory `build/linux/<x64|arm64>[/<flavor>]/<mode>/bundle/` (Linux flavors require Flutter 3.47+), and artifacts are written to `dist/<version>/`.

```bash
fastforge package --targets deb,appimage
```

The executable name is read from `set(BINARY_NAME "...")` in `linux/CMakeLists.txt`, falling back to the `pubspec.yaml` name.

## Configuration

Fastforge builds every Linux package in two steps. First it stages the **package root**, everything that gets installed, at its installed path:

- the bundle in `/opt/<binary>` (or `project.install_dir` for DEB, RPM, and Pacman; the root itself for an AppImage) and a `/usr/bin/<binary>` link to the binary;
- the desktop entry, `${APP_ID}.desktop`;
- the icon, as `${APP_ID}`, in the hicolor theme;
- the AppStream metainfo, `${APP_ID}.metainfo.xml`;
- the `files/` overlays.

Then it adds the format's metadata: `DEBIAN/control`, the RPM spec, `.PKGINFO`, or `AppRun`. Both steps can be customized with the format's own files in `.fastforge/packaging/linux/`, rendered with the [packaging variables](../packaging.md#packaging-variables). Each raw file replaces only the file Fastforge would otherwise generate, so you can start with one file and leave the rest to the defaults.

| Directory  | Raw files                                                                                                   |
| ---------- | ----------------------------------------------------------------------------------------------------------- |
| `shared/`  | one `*.desktop` file, one `*.metainfo.xml` file, and a `files/` overlay, used by standard formats           |
| `deb/`     | `control`, `preinst`, `postinst`, `prerm`, `postrm`, `config`, `conffiles`, `triggers`, `templates`, `shlibs`, `symbols` |
| `deb-uos/` | `info`, `control`, one `*.desktop` file, optional maintainer scripts, and a `files/` overlay for `deb --layout uos` (does not inherit `shared/`) |
| `rpm/`     | one `*.spec` file, under any name                                                                           |
| `pacman/`  | `PKGINFO`, `INSTALL` (`.PKGINFO` and `.INSTALL` work too)                                                    |
| `appimage/` | `AppRun`                                                                                                   |

Every format directory may also hold its own `*.desktop` file, `*.metainfo.xml` file, and `files/` overlay, which win over the shared ones.

```text
.fastforge/packaging/linux/
├── shared/
│   ├── ${APP_ID}.desktop
│   └── ${APP_ID}.metainfo.xml
├── deb/
│   ├── control
│   └── files/usr/share/doc/${PACKAGE_NAME}/copyright
├── rpm/${PACKAGE_NAME}.spec
├── pacman/PKGINFO
└── appimage/AppRun
```

[`examples/hello_world`](../../../examples/hello_world/.fastforge/packaging/linux/) uses this layout without any `make_config.yaml`.

Project metadata shared by the formats goes in `project:` in `.fastforge/config.yaml`; see [Packaging variables](../packaging.md#packaging-variables):

```yaml
project:
  display_name: Hello World
  description: A Flutter counter demo packaged with fastforge
  homepage: https://example.com
  app_id: com.example.hello_world
  package_name: hello-world
  install_dir: /opt/apps/${PACKAGE_NAME} # optional; default is /opt/<binary>
  icon: assets/logo.png
  license: MIT
  maintainer: Jane Doe <jane@example.com>
```

- **Rendering.** `${NAME}` is replaced only when `NAME` is a packaging variable. Everything else is kept, so shell expansions such as `$1` or `${HOME}`, RPM macros such as `%{buildroot}`, and desktop field codes such as `%U` need no escaping. Write `$${` for a literal `${`. Overlay file and directory names are rendered too, such as `files/usr/share/doc/${PACKAGE_NAME}/copyright`.
- **Overlays.** The shared `files/` is copied into the package root first, then the format's own, whose files win. An AppImage only takes the shared overlay's `usr/`, since it installs nothing in `/etc` or `/opt`. Text files are rendered; binary files are copied unchanged. Permissions and symlinks are kept.
- **Stripping.** In release builds, the bundle's ELF files are stripped of symbols they don't need at run time (`strip --strip-unneeded`), as `dh_strip` and makepkg do. Flutter already strips the engine and `libapp.so`, but not the runner or plugin libraries built by CMake, which typically shrink by a fifth. Set `STRIP=false` in `.fastforge/config.yaml` `env:` or the environment to keep them, for example to symbolize crash reports. Without `strip` (binutils), a warning is printed and the files are kept.
- **Filled in automatically.** DEB gets `Installed-Size` when the control file has none, `md5sums`, and every `/etc` file in `conffiles`. Pacman gets `size`, `builddate`, and a `backup` entry for every `/etc` file. RPM lists `/etc` files as `%config(noreplace)`. Values you write yourself are kept.
- **Desktop entry and metainfo.** The templates can have any name: one `*.desktop` file and one `*.metainfo.xml` (or `*.appdata.xml`) file. Whatever their names, they are installed as `${APP_ID}.desktop` and `usr/share/metainfo/${APP_ID}.metainfo.xml`, as the desktop entry and AppStream specifications expect. In the desktop entry, refer to the program as `${APP_BINARY_NAME}` and to the icon as `${APP_ID}`. On Linux `APP_ID` always has a value: `project.app_id`, else `APPLICATION_ID` from `linux/CMakeLists.txt`, else the binary name.
- **Wayland.** The desktop file is matched to the window's app ID, and GTK reports the program name as the app ID. Keep `APPLICATION_ID` in `linux/CMakeLists.txt` equal to `project.app_id`, or leave `project.app_id` unset. Also call `g_set_prgname(APPLICATION_ID)` in `my_application_new()`, as current Flutter templates do; otherwise the window reports the binary name. When they differ, Fastforge prints a note and adds `StartupWMClass=` with the ID the window reports to a generated desktop entry, which GNOME, KDE, and other docks also match on; a desktop template must set it itself.
- **Window position.** Under Wayland, applications cannot place their own windows, so calls such as `window_manager`'s `setPosition` have no effect when the package is launched from the desktop, even though the same bundle positions its window when started from an X11 terminal or IDE. The package contents are the bundle itself; only the session differs. An app that must position its window can run under XWayland with `Exec=env GDK_BACKEND=x11 ${APP_BINARY_NAME} %U` in its desktop template.
- **Icon.** The icon is `project.icon`, unless a `make_config.yaml` sets `icon`. An SVG is installed as scalable. A PNG is padded to a square and resized to every standard size up to its own, from 16 to 512 px. Other formats fail packaging. To ship hand-drawn sizes, put them in a `files/` overlay instead.
- **Install directory.** DEB, RPM, and Pacman default to `/opt/<binary>`, which `project.install_dir` can override (an absolute path other than `/`; supports packaging variables such as `/opt/apps/${PACKAGE_NAME}`), updating `/usr/bin/<binary>` and `${INSTALL_DIR}` to match.
- **Package name and version.** `PACKAGE_NAME` is `package_name` from `make_config.yaml`, else `project.package_name`, else the format's default. `PACKAGE_VERSION` is the version in the format's syntax, with pre-releases such as `1.2.3-beta.1` ordered before the release.
- **Several templates of one kind** in one directory, such as two `*.desktop` files or two `*.spec` files, fail packaging, since Fastforge cannot tell which one to use.

For backward compatibility, `linux/packaging/<format>/make_config.yaml` is still read and generates every file that has no raw counterpart; new projects do not need it. Common keys include `display_name`, `package_name`, `icon`, `metainfo`, `categories`, `keywords`, `generic_name`, and `startup_notify`. A missing file means defaults; a file that cannot be parsed fails packaging. Without a raw file or `make_config.yaml`, the generated metadata comes from `project:`, and a missing license is written as `LicenseRef-Unknown`.

## AppImage

Requires `appimagetool` and `ldd`. `appimagetool` needs an icon at the AppDir root: without `project.icon`, Fastforge uses a hicolor icon from a `files/` overlay, else a placeholder, with a warning. An AppImage runs on systems whose glibc is at least as new as the build host's, so build it on the oldest distribution you support. The default `AppRun` puts the bundled libraries first and starts the binary with the given arguments, in the current directory. Shared objects the plugins need are copied into `usr/lib`, one per file name, unless a `files/` overlay already provides them; a library `ldd` cannot inspect is skipped with a warning. Additional `make_config.yaml` keys include `include` (extra shared objects: an absolute path is expanded as a glob and every match is bundled, such as `/usr/lib/x86_64-linux-gnu/libgphoto2/*/*.so`; any other entry is resolved with `locate`, which must then be installed, keeping the first result, or every result for a wildcard pattern), `actions` (entries with `label`, `name`, and `arguments`, written as `[Desktop Action]` sections), and `supported_mime_type`. The AppImage `make_config.yaml` has no `package_name`.

To embed [update information](https://github.com/AppImage/AppImageSpec/blob/master/draft.md#update-information), set `UPDATE_INFORMATION` in `.fastforge/config.yaml` `env:` or in the environment. `appimagetool` also writes a `.zsync` file next to the AppImage when `zsyncmake` is installed. To use another AppImage runtime, set `APPIMAGETOOL_RUNTIME_FILE` the same way.

GTK, X11 and Wayland libraries, including the cursor libraries, are not bundled, and the default `AppRun` only changes `LD_LIBRARY_PATH`, so the app uses the host's GTK and cursor theme. A warning such as `Unable to load ... from the cursor theme` therefore comes from the host's theme, as it does for other GTK apps: check that the theme (for example `/usr/share/icons/Adwaita/cursors`) is installed, or set `XCURSOR_THEME`.

```yaml
env:
  UPDATE_INFORMATION: gh-releases-zsync|owner|repo|latest|*x86_64.AppImage.zsync
```

## DEB

Requires `dpkg-deb` (`dpkg-dev` on Debian/Ubuntu). Files are owned by root. The package is compressed with xz rather than zstd, so older dpkg releases such as Debian 11, deepin, and UOS can install it. Architecture mapping supports `amd64`, `arm64`, `loong64` (`loongarch64`), `mips64el` (`mips64`), `sw_64`, and `riscv64`. The default package name is the binary name, lowercased, with characters Debian does not allow, such as `_`, replaced by `-`. `Version` keeps the build number (`1.2.3+4`) and writes a pre-release's `-` as `~`. Without `dependencies` in `make_config.yaml`, the package depends on `libgtk-3-0`; an empty list opts out. When `dpkg-shlibdeps` (from `dpkg-dev`) is available, the generated control file also depends on the system libraries the binaries link against, with versions, as debhelper's `${shlibs:Depends}` would; configured entries win for the same package, and on hosts where it fails, such as non-Debian distributions, a warning is printed and only the configured dependencies are used. A raw `control` file can write `${shlibs:Depends}` in a field such as `Depends: ${shlibs:Depends}, libmpv2`; it is then required to succeed. The `/usr/bin` link is owned and removed by the package manager. Generated `postinst` restores it only when missing during configuration, before `postinstall_scripts`, because older packages’ `postrm` scripts can delete it during upgrade. Existing files and symlinks are kept, including dangling links, and symlink targets supplied by overlays are preserved. A raw `postinst` replaces the generated script and must handle this migration itself; `postrm` is only generated for configured `postuninstall_scripts`. Maintainer scripts run as root, with the package manager's action as `$1` (such as `remove`, `purge`, or `upgrade` for `postrm`), so `~` is root's home rather than the user's: they cannot clean up per-user data such as `~/.local/share/<app>`, which Debian policy leaves to the user. Remove system-wide files only, and check `$1` to skip upgrades, for example `[ "$1" = purge ] && rm -rf /var/lib/<app>`. Additional `make_config.yaml` keys include `maintainer`, `co_authors`, `priority`, `section`, `essential`, `installed_size`, `postinstall_scripts`, `postuninstall_scripts`, `supported_mime_type`, `actions`, `startup_wm_class`, and the relationship lists `dependencies`, `pre_dependencies`, `recommended_dependencies`, `suggested_dependencies`, `enhances`, `breaks`, `conflicts`, `provides`, `replaces`, `build_dependencies`, and `build_dependencies_indep`.

### UOS / deepin App Store Layout (`--layout uos`)

Pass `--layout uos` with `--platform linux --targets deb` to build a `.deb` package following the UOS / deepin App Store specification (default layout is `standard`). You can reuse a single build with `--skip-build` to produce both a standard DEB and a UOS store DEB from the same project:

```bash
# 1. Build and produce the standard DEB
fastforge package --platform linux --targets deb

# 2. Reuse the build output to produce the UOS App Store DEB
fastforge package --platform linux --targets deb --skip-build --layout uos \
  --artifact-name '{{name}}_{{build_name}}.{{build_number}}_{{layout}}.{{ext}}'
```

Key differences from the `standard` DEB layout:

- **Self-contained `/opt/apps/<appid>/` tree.** All installed files are placed strictly under `/opt/apps/<appid>/{info,entries,files}`: the bundle in `files/`, the desktop entry in `entries/applications/<appid>.desktop` (with `Exec=/opt/apps/<appid>/files/<binary> %U`), and hicolor icons in `entries/icons/hicolor/`. No `/usr/`, `/etc/`, or `/var/` files or symlinks are generated. Any `project.install_dir` in `.fastforge/config.yaml` is ignored with a note so one config can serve multiple layouts.
- **Strict reverse-DNS `APP_ID`.** Resolved from `project.app_id` or `APPLICATION_ID` in `linux/CMakeLists.txt` (never falling back to the binary name). It must be lowercase reverse-DNS using only `a-z`, `0-9`, `.`, and `-` (no uppercase letters or underscores). `PACKAGE_NAME` is locked to `APP_ID`.
- **Four-segment numeric version.** `PACKAGE_VERSION` (used for both `DEBIAN/control` and `info`) is normalized to `{MAJOR}.{MINOR}.{PATCH}.{BUILD}` (for example `1.2.3+4` → `1.2.3.4`, `1.2.3` → `1.2.3.0`). Pre-release suffixes or non-numeric build segments are stripped with a note.
- **Store metadata (`info`) and isolated templates.** Fastforge generates `/opt/apps/<appid>/info` (JSON with `appid`, `name`, `version`, `arch`, and `permissions`) automatically. Place optional overrides (`info`, `control`, `*.desktop`, and `files/` overlay) in `.fastforge/packaging/linux/deb-uos/`; `shared/` templates and overlays are not inherited. Both `UOS_APP_DIR` (`/opt/apps/<appid>`) and `INSTALL_DIR` (`/opt/apps/<appid>/files`) are available as packaging variables.
- **Maintainer scripts & static compliance checks.** Fastforge does not generate `launcher_repair` `postinst` and ignores `postinstall_scripts`/`postuninstall_scripts` in `make_config.yaml`. Explicit scripts in `deb-uos/` are allowed with a store review warning. Before invoking `dpkg-deb --build`, Fastforge verifies directory isolation (no `/usr/`, `/etc/`, or sibling paths), non-empty `files/`, valid `info` JSON matching `APP_ID` and `PACKAGE_ARCH`, and a valid `/opt/apps/<appid>/...` `Exec=` path in the `.desktop` entry.

## RPM

Requires `rpmbuild` and `patchelf`. The package root is at `${PACKAGING_DIRECTORY}` and its `%files` list at `${RPM_FILE_LIST}`, so a spec installs it in two lines. The spec is written as `SPECS/${PACKAGE_NAME}.spec`, whatever its own name.

```spec
%global __provides_exclude_from ^${INSTALL_DIR}/.*$
%global __requires_exclude ^(${RPM_PRIVATE_LIBS})

%install
cp -a ${PACKAGING_DIRECTORY}/. %{buildroot}/

%files -f ${RPM_FILE_LIST}
```

The list owns the files, links, and every directory the package creates, such as `/opt/<binary>` or `/etc/<app id>`, but not system directories such as `/usr/share/applications`. The two `%global` lines keep the bundled Flutter engine and plugins out of the automatic `Provides` and `Requires`. System libraries such as GTK and glibc stay required. `RPM_PRIVATE_LIBS` lists the bundle's libraries, escaped for a spec. The generated spec does this too, and turns off debuginfo packages and `.build-id` links, which would clash between apps that ship the same engine. The default package name is the `pubspec.yaml` name. `Version` is the build name, with `-` turned into `~`, and `Release` is the first dot-separated part of the build number (`1` without one) followed by `%{?dist}`. The variables are also set in rpmbuild's environment, so `%{getenv:APP_VERSION}` works. The artifact is taken from any `RPMS/<arch>/` directory, so a spec may set its own `BuildArch`. Additional `make_config.yaml` keys include `summary`, `description`, `group`, `vendor`, `packager`, `packager_email`, `license`, `url`, `requires`, `build_requires`, `build_arch`, `postinstall_scripts` (`%post`), `postun` and `postuninstall_scripts` (`%postun`), `spec_macros` (extra lines after the generated `%global` macros), `supported_mime_type`, and `actions`.

RPM defaults to `/opt/<binary>` (or `project.install_dir`) as the bundle directory. When the package name differs from the binary, both `/usr/bin/<binary>` and the legacy `/usr/bin/<package>` command point to the native bundle. Keep the package name unchanged during migration so RPM can remove the old owned `/usr/share/<package>` files on upgrade. Custom unowned files or uninstall scripts require project-specific migration.

## Pacman

Requires `bsdtar` with zstd support (`libarchive-tools` on Debian/Ubuntu, `bsdtar` on Fedora, `libarchive` on Arch); `makepkg` is not used. The artifact is a `.pkg.tar.zst` archive owned by root, with `.MTREE`, `.PKGINFO`, `.INSTALL` when there is one, and the package root. The generated `.PKGINFO` uses makepkg's format, one `key = value` line per value. The default package name is the binary name. `pkgver` is `<build name>-<release>`, with `-` removed from the build name; the release is the first dot-separated part of the build number, `1` without one. `builddate` uses `SOURCE_DATE_EPOCH` when it is set. Without `dependencies` in `make_config.yaml`, the package depends on `gtk3`; an empty list opts out. Additional `make_config.yaml` keys include `maintainer`, `licenses`, `groups`, `dependencies`, `optional_dependencies`, `conflicts`, `provides`, `replaces`, `supported_mime_type`, `actions`, and `postinstall_scripts`, `postupgrade_scripts`, and `postuninstall_scripts`, which generate `.INSTALL`.

The legacy Pacman `installed_size` and `options` settings now produce migration warnings. `size` is measured from the staged payload in bytes; `options` belongs to makepkg and cannot be represented in PKGINFO. Move required preprocessing to hooks or workflows.

## Flatpak

Requires `flatpak` and `flatpak-builder`. The artifact is a single-file bundle (`.flatpak`) that users install with `flatpak install --user <file>.flatpak`; it names Flathub as the runtime's repository, so the runtime is installed with it.

The app is staged as the contents of `/app`: the bundle in `/app/lib/<binary>`, `/app/bin/<binary>`, and the desktop entry, icons, and metainfo named after the app ID, which Flatpak exports to the host. Only `usr/` of the shared `files/` overlay applies, as `/app`. `APP_ID` must be a valid Flatpak ID with at least three segments, such as `com.example.App`; set `project.app_id` and keep `APPLICATION_ID` in `linux/CMakeLists.txt` equal to it.

The generated manifest runs the app on the GNOME runtime (`org.gnome.Platform` 48, which provides GTK 3) with access to Wayland, X11 as a fallback, the GPU, IPC, and the network. Fastforge adds Flathub as a user remote when it is missing, and `flatpak-builder` installs the runtime and SDK for the user. Set `FLATPAK_RUNTIME`, `FLATPAK_RUNTIME_VERSION`, and `FLATPAK_SDK` in `.fastforge/config.yaml` `env:` or the environment to change them. For other permissions or modules, put a manifest (`*.yml`, `*.yaml`, or `*.json`) in `.fastforge/packaging/linux/flatpak/`; it replaces the generated one and can copy the staged tree from `${PACKAGING_DIRECTORY}`:

```yaml
id: ${APP_ID}
runtime: org.gnome.Platform
runtime-version: '48'
sdk: org.gnome.Sdk
command: ${APP_BINARY_NAME}
finish-args: [--share=ipc, --socket=fallback-x11, --socket=wayland, --device=dri, --filesystem=xdg-download]
modules:
  - name: ${APP_BINARY_NAME}
    buildsystem: simple
    build-commands: [cp -a . /app/]
    sources:
      - type: dir
        path: ${PACKAGING_DIRECTORY}
```

The bundle is built from the prebuilt Flutter output, so it suits distributing the file directly; Flathub itself requires building from source.

## Nix

`nix` needs no tools at packaging time. The artifact is a directory, `<artifact name>.nix/`, with the staged application in `usr/` and a `default.nix`. The derivation installs the prebuilt bundle in `$out/lib/<binary>`, patches its ELF files against nixpkgs' GTK and the other libraries a Flutter app usually links against with `autoPatchelfHook`, and wraps the binary in `$out/bin` with the GTK environment. The desktop entry, icons, and metainfo are installed in `$out/share`.

```bash
fastforge package --targets nix
nix-build dist/1.2.3+4/hello-1.2.3+4-linux.nix
nix profile install --file dist/1.2.3+4/hello-1.2.3+4-linux.nix
```

Libraries the plugins need beyond the defaults go in `extraBuildInputs`, for example `nix-build <dir> --arg extraBuildInputs 'with import <nixpkgs> {}; [ mpv ]'`, or in a `default.nix` in `.fastforge/packaging/linux/nix/`, which replaces the generated one. The version is the app version with `+` replaced by `-`. The bundle is built on the packaging host, so build the package for the architecture of the systems that use it; packaging for nixpkgs itself requires building from source.

## ZIP and direct

`zip` archives the bundle directory; `direct` copies it to a directory named after the artifact (without an extension) in `dist/<version>/`. Both need no extra tools.

Return to the [packager overview](README.md).

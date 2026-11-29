# desktop_flavors

Minimal Flutter desktop example demonstrating `--build-flavor` support for Windows and Linux in the Fastforge Rust CLI (requires Flutter 3.47+).

## Flavor Configuration

- **Dart**: reads `appFlavor` from `package:flutter/services.dart` and displays the active flavor and `APP_ENV`.
- **Windows** (`windows/CMakeLists.txt`): checks `FLUTTER_APP_FLAVOR` after `add_subdirectory(${FLUTTER_MANAGED_DIR})` to customize the window title for `dev` and `prod` while keeping `BINARY_NAME` unchanged.
- **Linux** (`linux/CMakeLists.txt`): checks `FLUTTER_APP_FLAVOR` after `add_subdirectory(${FLUTTER_MANAGED_DIR})` to set `APPLICATION_ID` to `dev.fastforge.desktop_flavors.dev` for `dev` and `dev.fastforge.desktop_flavors` for `prod`.

## Usage

### Windows

```sh
fastforge build --platform windows --build-flavor dev --build-dart-define APP_ENV=dev
fastforge package --platform windows --targets zip --build-flavor dev --build-dart-define APP_ENV=dev
fastforge package --platform windows --targets zip --build-flavor prod --build-dart-define APP_ENV=prod
```

### Linux

```sh
fastforge build --platform linux --build-flavor dev --build-dart-define APP_ENV=dev
fastforge package --platform linux --targets deb,zip --build-flavor dev --build-dart-define APP_ENV=dev
fastforge package --platform linux --targets deb,zip --build-flavor prod --build-dart-define APP_ENV=prod
```

### Workflow

```sh
fastforge workflow run --file .fastforge/workflows/package.yml --input flavor=dev
```

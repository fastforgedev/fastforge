import 'dart:io';

import 'package:flutter_app_packager/src/flutter_app_packager.dart';
import 'package:test/test.dart';

void main() {
  test(
    'pkg embeds preinstall and postinstall into component package',
    () async {
      final current = Directory.current;
      final temp = Directory.systemTemp.createTempSync('fastforge_pkg_test_');
      try {
        Directory.current = temp;
        File('pubspec.yaml')
            .writeAsStringSync('name: demo\nversion: 1.0.0+1\n');

        final contentsDir = Directory('build/Demo.app/Contents')
          ..createSync(recursive: true);
        File('${contentsDir.path}/Info.plist').writeAsStringSync(
          '<?xml version="1.0" encoding="UTF-8"?>\n'
          '<plist version="1.0"><dict>'
          '<key>CFBundleIdentifier</key><string>com.example.demo</string>'
          '<key>CFBundleName</key><string>Demo</string>'
          '<key>CFBundleVersion</key><string>1</string>'
          '<key>CFBundleShortVersionString</key><string>1.0</string>'
          '<key>CFBundlePackageType</key><string>APPL</string>'
          '</dict></plist>',
        );

        final scriptsDir = Directory('macos/packaging/pkg/scripts')
          ..createSync(recursive: true);
        for (final name in ['preinstall', 'postinstall']) {
          final script = File('${scriptsDir.path}/$name')
            ..writeAsStringSync('#!/bin/sh\necho $name\n');
          Process.runSync('chmod', ['755', script.path]);
        }
        File('macos/packaging/pkg/make_config.yaml').writeAsStringSync(
          'install-path: /Applications\nscripts: macos/packaging/pkg/scripts\n',
        );

        final result = await FlutterAppPackager().package(
          'macos',
          'pkg',
          {'build_mode': 'release'},
          Directory('dist/'),
          buildOutputDirectory: Directory('build'),
          buildOutputFiles: [File('build/Demo.app')],
        );

        final pkgFile = File(result.artifacts.single.path);
        expect(pkgFile.existsSync(), isTrue);
        expect(
          pkgFile.parent
              .listSync()
              .any((e) => e.path.endsWith('-component.pkg')),
          isFalse,
        );

        final expanded = Directory('expanded');
        final expandResult = Process.runSync(
          'pkgutil',
          ['--expand-full', pkgFile.path, expanded.path],
        );
        expect(expandResult.exitCode, equals(0));
        expect(Directory('${expanded.path}/Scripts').existsSync(), isFalse);

        expect(
          File('${expanded.path}/Distribution').readAsStringSync(),
          contains('<title>Demo</title>'),
        );

        final componentDir = expanded
            .listSync()
            .whereType<Directory>()
            .firstWhere((d) => d.path.endsWith('.pkg'));
        final packageInfo =
            File('${componentDir.path}/PackageInfo').readAsStringSync();
        expect(packageInfo, contains('<preinstall file="./preinstall"'));
        expect(packageInfo, contains('<postinstall file="./postinstall"'));
        expect(
          File('${componentDir.path}/Scripts/preinstall').existsSync(),
          isTrue,
        );
        expect(
          File('${componentDir.path}/Scripts/postinstall').existsSync(),
          isTrue,
        );
      } finally {
        Directory.current = current;
        temp.deleteSync(recursive: true);
      }
    },
    skip: !Platform.isMacOS,
  );
}

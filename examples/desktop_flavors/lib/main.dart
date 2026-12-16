import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

const String _appEnv = String.fromEnvironment('APP_ENV', defaultValue: 'unset');

void main() {
  runApp(const DesktopFlavorsApp());
}

class DesktopFlavorsApp extends StatelessWidget {
  const DesktopFlavorsApp({super.key});

  Color _seedColorForFlavor(String? flavor) {
    switch (flavor) {
      case 'dev':
        return Colors.deepOrange;
      case 'prod':
        return Colors.blue;
      default:
        return Colors.indigo;
    }
  }

  @override
  Widget build(BuildContext context) {
    const String activeFlavor = appFlavor ?? 'default';
    return MaterialApp(
      title: 'Desktop Flavors ($activeFlavor)',
      theme: ThemeData(
        colorScheme: ColorScheme.fromSeed(
          seedColor: _seedColorForFlavor(appFlavor),
        ),
      ),
      home: const FlavorHomePage(flavor: activeFlavor),
    );
  }
}

class FlavorHomePage extends StatelessWidget {
  const FlavorHomePage({super.key, required this.flavor});

  final String flavor;

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(
        backgroundColor: Theme.of(context).colorScheme.inversePrimary,
        title: Text('Desktop Flavors ($flavor)'),
      ),
      body: Center(
        child: Column(
          mainAxisAlignment: MainAxisAlignment.center,
          children: <Widget>[
            Text(
              'Flavor: $flavor',
              style: Theme.of(context).textTheme.headlineMedium,
            ),
            const SizedBox(height: 12),
            Text(
              'APP_ENV: $_appEnv',
              style: Theme.of(context).textTheme.titleMedium,
            ),
          ],
        ),
      ),
    );
  }
}

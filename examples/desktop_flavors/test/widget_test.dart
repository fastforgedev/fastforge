import 'package:desktop_flavors/main.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  testWidgets('Displays active flavor', (WidgetTester tester) async {
    await tester.pumpWidget(const DesktopFlavorsApp());

    expect(find.text('Flavor: default'), findsOneWidget);
    expect(find.text('APP_ENV: unset'), findsOneWidget);
  });
}

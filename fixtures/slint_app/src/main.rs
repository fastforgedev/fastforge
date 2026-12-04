#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

slint::slint! {
    export component AppWindow inherits Window {
        title: "Slint App Fixture";
        preferred-width: 400px;
        preferred-height: 300px;

        Text {
            text: "Hello, Slint!";
            font-size: 24px;
            horizontal-alignment: center;
            vertical-alignment: center;
        }
    }
}

fn main() -> Result<(), slint::PlatformError> {
    let ui = AppWindow::new()?;
    ui.run()
}

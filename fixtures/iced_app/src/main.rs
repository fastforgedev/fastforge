#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use iced::Element;
use iced::widget::{center, text};

fn main() -> iced::Result {
    iced::run(App::update, App::view)
}

#[derive(Default)]
struct App;

#[derive(Debug, Clone)]
enum Message {}

impl App {
    fn update(&mut self, _message: Message) {}

    fn view(&self) -> Element<'_, Message> {
        center(text("Hello, Iced!").size(32)).into()
    }
}

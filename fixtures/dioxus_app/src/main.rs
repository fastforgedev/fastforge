#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use dioxus::prelude::*;

fn main() {
    dioxus::launch(App);
}

#[component]
fn App() -> Element {
    rsx! {
        div {
            style: "display:flex;align-items:center;justify-content:center;height:100vh;font-family:sans-serif;",
            h1 { "Hello, Dioxus!" }
        }
    }
}

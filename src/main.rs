// Hide the console window on Windows release builds; the app is a GUI.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod settings;

fn main() -> Result<(), slint::PlatformError> {
    app::run()
}

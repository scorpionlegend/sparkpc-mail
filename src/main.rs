// Hide the console window on Windows release builds; the app is a GUI.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod accounts;
mod app;
mod composer;
mod contacts;
mod database;
mod mail;
mod oauth;
mod security;
mod settings;

fn main() -> Result<(), slint::PlatformError> {
    app::run()
}

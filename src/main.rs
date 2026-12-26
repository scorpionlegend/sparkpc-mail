// Hide the console window on Windows release builds; the app is a GUI.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() -> Result<(), slint::PlatformError> {
    sparkpc_mail::app::run()
}

// Prevents an additional console window on Windows in release.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    let args: Vec<String> = std::env::args().collect();
    // One-shot elevated helper mode (started through UAC by the UI process).
    if let Some(code) = wincore_lib::try_helper(&args) {
        std::process::exit(code);
    }
    wincore_lib::run();
}

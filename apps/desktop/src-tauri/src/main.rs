// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // Self-spawned Process Loopback WASAPI helper fast-path:
    // skips Tauri GUI, WebView2, and single-instance lock completely (~4 MiB RAM, zero window).
    // If `--audio-helper` is present with a missing/invalid PID, exit(1) immediately instead of
    // accidentally opening a duplicate GUI window!
    #[cfg(target_os = "windows")]
    if std::env::args().any(|a| a == "--audio-helper") {
        if let Some(pid) = firefly_audiocap::parse_audio_helper_args(std::env::args()) {
            std::process::exit(firefly_audiocap::run_audio_helper_stdio(pid));
        } else {
            std::process::exit(1);
        }
    }

    firefly_stage_desktop_lib::run();
}

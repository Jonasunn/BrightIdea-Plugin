// A Windows program without a console window behind it (the release build).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod bsn;
mod discovery;
mod host;
mod library;
mod login;
mod net;
mod secret;
mod updater;
mod viewer;

use std::path::PathBuf;

/// The program's name, shown in the window title, menus and installers.
pub const APP_NAME: &str = "BrightIdea";

/// Where BrightIdea keeps its files: `%APPDATA%\BrightIdea` (settings) or
/// `%LOCALAPPDATA%\BrightIdea` (`local`: caches, browser data) on Windows,
/// `~/Library/Application Support/BrightIdea` on a Mac.
pub fn data_dir(local: bool) -> PathBuf {
    let base = if cfg!(windows) {
        std::env::var_os(if local { "LOCALAPPDATA" } else { "APPDATA" }).map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library").join("Application Support"))
    } else {
        std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local").join("share")))
    };
    base.unwrap_or_else(std::env::temp_dir).join(APP_NAME)
}

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().collect();
    // The BrightSign sign-in window runs as its own small process.
    if let Some(i) = args.iter().position(|a| a == "--bsn-login") {
        login::run(args.get(i + 1).map(String::as_str).unwrap_or(""));
    }
    // The preview window (pictures, videos, presentations) runs as its own small process too.
    if let Some(i) = args.iter().position(|a| a == "--viewer") {
        viewer::run(args.get(i + 1).map(String::as_str).unwrap_or(""), args.get(i + 2).map(String::as_str).unwrap_or(""));
    }
    let screenshot: Option<PathBuf> = args
        .iter()
        .position(|a| a == "--screenshot")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from);
    // `--demo` opens with a practice screen so the controls can be tried without a player.
    let demo = args.iter().any(|a| a == "--demo");

    let mut viewport = egui::ViewportBuilder::default()
        .with_title(APP_NAME)
        .with_inner_size([1440.0, 880.0])
        .with_min_inner_size([860.0, 560.0]);

    if screenshot.is_some() {
        viewport = viewport.with_active(false);
        #[cfg(windows)]
        {
            viewport = viewport.with_window_level(egui::WindowLevel::AlwaysOnBottom);
        }
    }

    // Settings (saved screens, chosen network, sign-in) live in their own file. The window's
    // size is never remembered: a window closed while minimised would otherwise come back
    // as an invisible 0×0 window. A screenshot run reads and writes a throw-away file.
    let settings_file = if screenshot.is_some() {
        std::env::temp_dir().join("brightidea-mynd.ron")
    } else {
        let file = data_dir(false).join("stillingar.ron");
        // Settings from when the program was called Skjástjórn come along once.
        if !file.exists() {
            if let Some(old) = std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("Skjastjorn").join("stillingar.ron")).filter(|p| p.exists()) {
                let _ = std::fs::create_dir_all(data_dir(false));
                let _ = std::fs::copy(old, &file);
            }
        }
        file
    };
    if screenshot.is_some() {
        let _ = std::fs::remove_file(&settings_file);
    }

    let options = eframe::NativeOptions {
        viewport,
        persist_window: false,
        persistence_path: Some(settings_file),
        ..Default::default()
    };

    eframe::run_native(
        APP_NAME,
        options,
        Box::new(move |cc| Ok(Box::new(app::App::new(cc, screenshot, demo)))),
    )
}

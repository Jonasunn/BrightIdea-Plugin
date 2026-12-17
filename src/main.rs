// brightidea-helper: the BrightSign sign-in window and the preview window, each a small
// program of its own (a web view) started by the BrightIdea tab in ReelNotes.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod login;
mod viewer;

use std::path::PathBuf;

/// Where BrightIdea keeps its files (the same as the tab's; see lib.rs).
pub fn data_dir(local: bool) -> PathBuf {
    let base = if cfg!(windows) {
        std::env::var_os(if local { "LOCALAPPDATA" } else { "APPDATA" }).map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library").join("Application Support"))
    } else {
        std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local").join("share")))
    };
    base.unwrap_or_else(std::env::temp_dir).join("BrightIdea")
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if let Some(i) = args.iter().position(|a| a == "--bsn-login") {
        login::run(args.get(i + 1).map(String::as_str).unwrap_or(""));
    }
    if let Some(i) = args.iter().position(|a| a == "--viewer") {
        viewer::run(args.get(i + 1).map(String::as_str).unwrap_or(""), args.get(i + 2).map(String::as_str).unwrap_or(""));
    }
}

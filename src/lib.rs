//! BrightIdea as a tab in ReelNotes: BrightSign screens, screen groups and presentations
//! (BSN.cloud), drawn inside ReelNotes' window with ReelNotes' library on the left.
//!
//! ReelNotes loads this library and calls it through `reelnotes_plugin_api` (see
//! ReelNotes' docs/PLUGINS.md). The sign-in and preview windows are a helper program next to
//! it (`brightidea-helper`).


mod app;
mod i18n;
mod bsn;
mod discovery;
mod library;
mod net;
mod secret;
mod store;
mod updater;
#[allow(dead_code)]
mod viewer;
mod tab;

use std::path::PathBuf;

/// The program's name.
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

/// The helper program (sign-in and preview windows), next to this library.
pub fn helper_exe() -> PathBuf {
    let name = if cfg!(windows) { "brightidea-helper.exe" } else { "brightidea-helper" };
    let exe = tab::plugin_dir().join(name);
    // Mac: ReelNotes up to 0.6.5 unpacks the plugin without the helper's "program" mark, so
    // starting it fails with "Permission denied"; set the mark here.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(m) = std::fs::metadata(&exe) {
            if m.permissions().mode() & 0o111 == 0 {
                let _ = std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755));
            }
        }
    }
    exe
}

reelnotes_plugin_api::export_plugin!(tab::create);

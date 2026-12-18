//! The BrightIdea tab: what ReelNotes calls (reelnotes_plugin_api::Plugin).

use crate::app::{App, Out};
use reelnotes_plugin_api::{Host, Plugin};
use std::path::PathBuf;
use std::sync::OnceLock;

static PLUGIN_DIR: OnceLock<PathBuf> = OnceLock::new();

/// The folder the plugin is installed in (the helper program is there).
pub fn plugin_dir() -> PathBuf {
    PLUGIN_DIR.get().cloned().unwrap_or_default()
}

pub fn create(ctx: &egui::Context, host: &mut dyn Host) -> Box<dyn Plugin> {
    // First of all: wait for locks in ReelNotes' parking lot, not in this library's own copy
    // (two tables of parked threads made the program freeze; see vendor/parking_lot_core).
    unsafe { parking_lot_core::set_host(host.parking_lot() as *const parking_lot_core::HostParkingLot) };
    let _ = PLUGIN_DIR.set(host.plugin_dir());
    crate::i18n::set_english(host.english());
    // synidaemi.txt in the plugin data folder (a profile made for pictures): sample mode, with
    // "open" in it the sample presentation opens
    let sample = std::fs::read_to_string(host.data_dir().join("synidaemi.txt")).ok().map(|t| t.trim().to_string());
    Box::new(Tab { app: App::new(ctx, crate::store::Store::open(), sample) })
}

struct Tab {
    app: App,
}

impl Tab {
    /// Hands what BrightIdea asked of ReelNotes (notices, open / show a file) to ReelNotes.
    fn flush(&mut self, host: &mut dyn Host) {
        for o in std::mem::take(&mut self.app.outbox) {
            match o {
                Out::Toast(text, error) => host.toast(&text, error),
                Out::Open(p) => host.open_in_review(&p),
                Out::Reveal(p) => host.show_in_library(&p),
            }
        }
    }
}

impl Plugin for Tab {
    fn ui(&mut self, ui: &mut egui::Ui, host: &mut dyn Host) {
        // ReelNotes' language (Help › Íslenska / English) is BrightIdea's too
        crate::i18n::set_english(host.english());
        self.app.tab_ui(ui, host);
        self.flush(host);
    }

    fn tick(&mut self, ctx: &egui::Context, host: &mut dyn Host) {
        crate::i18n::set_english(host.english());
        self.app.tick(ctx);
        self.flush(host);
    }

    fn action(&mut self, action: &str, files: Vec<PathBuf>, host: &mut dyn Host) {
        if action == "upload" {
            self.app.upload_from_reelnotes(files);
        }
        self.flush(host);
    }

    fn save(&mut self) {
        self.app.save_store();
    }
}

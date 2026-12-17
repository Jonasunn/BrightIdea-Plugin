//! BrightIdea as a ReelNotes plugin: the connection to ReelNotes.
//!
//! ReelNotes starts BrightIdea with `--reelnotes-plugin` and talks to it with one JSON object
//! per line (ReelNotes' docs/PLUGINS.md): ReelNotes writes to our standard input, we write to
//! our standard output. Without ReelNotes (started on its own) there is no connection and
//! BrightIdea works as before.

use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver};
use std::sync::Mutex;

/// Started by ReelNotes?
pub fn is_plugin() -> bool {
    std::env::args().any(|a| a == "--reelnotes-plugin") || std::env::var_os("REELNOTES_PLUGIN_API").is_some()
}

/// A message from ReelNotes.
pub enum FromHost {
    /// The first message: ReelNotes' version and the folder open in its library.
    Hello { version: String, library_folder: Option<PathBuf> },
    /// The BrightIdea tab was clicked: come forward.
    Show,
    /// "Senda í BrightSign efnissafn" in ReelNotes' library: upload these files.
    Upload(Vec<PathBuf>),
    /// Close now (being updated or removed).
    Quit,
}

pub struct HostLink {
    rx: Receiver<FromHost>,
    /// ReelNotes' version (from its hello).
    pub version: String,
}

static OUT: Mutex<()> = Mutex::new(());

fn folder(v: &Value) -> Option<PathBuf> {
    v.get("library_folder").and_then(|f| f.as_str()).filter(|s| !s.is_empty()).map(PathBuf::from)
}

/// Starts listening to ReelNotes (only when started as a plugin).
pub fn start(ctx: &egui::Context) -> Option<HostLink> {
    if !is_plugin() {
        return None;
    }
    let (tx, rx) = channel();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            let Ok(v) = serde_json::from_str::<Value>(line.trim()) else { continue };
            let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
            let msg = match s("type").as_str() {
                "hello" => FromHost::Hello { version: s("host_version"), library_folder: folder(&v) },
                "show" => FromHost::Show,
                "action" if s("action") == "upload" => {
                    let files: Vec<PathBuf> = v.get("files").and_then(|f| f.as_array()).map(|a| a.iter().filter_map(|x| x.as_str()).map(PathBuf::from).collect()).unwrap_or_default();
                    FromHost::Upload(files)
                }
                "quit" => FromHost::Quit,
                _ => continue,
            };
            if tx.send(msg).is_err() {
                break;
            }
            ctx.request_repaint();
        }
        // ReelNotes closed: BrightIdea keeps working on its own.
    });
    Some(HostLink { rx, version: String::new() })
}

impl HostLink {
    /// Messages since the last frame.
    pub fn poll(&mut self) -> Vec<FromHost> {
        let mut v = Vec::new();
        while let Ok(m) = self.rx.try_recv() {
            if let FromHost::Hello { version, .. } = &m {
                self.version = version.clone();
            }
            v.push(m);
        }
        v
    }
}

fn send(msg: Value) {
    let _g = OUT.lock();
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{msg}").and_then(|_| out.flush());
}

/// Opens a file in ReelNotes (Review).
pub fn open_in_reelnotes(path: &std::path::Path) {
    send(json!({"type": "open", "path": path.display().to_string()}));
}

/// Shows a file or folder in ReelNotes' library.
pub fn reveal_in_reelnotes(path: &std::path::Path) {
    send(json!({"type": "reveal", "path": path.display().to_string()}));
}

/// A short notice in ReelNotes.
pub fn toast(text: &str, error: bool) {
    send(json!({"type": "toast", "text": text, "error": error}));
}

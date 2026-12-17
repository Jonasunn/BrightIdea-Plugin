use crate::bsn::{self, CloudDevice, PendingLogin, Tokens};
use crate::discovery::{self, DiscoveryMsg, FoundPlayer};
use crate::net::{self, Credentials};
use base64::Engine as _;
use egui::{Align, Color32, CornerRadius, Layout, RichText, Stroke, Vec2};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
#[path = "explorer.rs"]
mod explorer;
#[path = "images.rs"]
mod images;
use images::{ImageCache, Source, ViewItem, ViewerJob};
#[path = "library_ui.rs"]
mod library_ui;
#[path = "files.rs"]
mod files;
#[path = "undo.rs"]
mod undo;
use library_ui::{LibMsg, Library, View};

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

// ---------- colours (dark theme by default, light theme on request) ----------
static DARK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
fn dark() -> bool {
    DARK.load(std::sync::atomic::Ordering::Relaxed)
}
fn set_dark(on: bool) {
    DARK.store(on, std::sync::atomic::Ordering::Relaxed)
}
fn pick(d: (u8, u8, u8), l: (u8, u8, u8)) -> Color32 {
    let (r, g, b) = if dark() { d } else { l };
    Color32::from_rgb(r, g, b)
}
// ReelNotes' palette (its app.rs and cutline/theme.rs): neutral dark greys, a light grey
// accent with dark text on it, green for "done / on", red for problems.
fn c_bg() -> Color32 { pick((0x12, 0x13, 0x16), (243, 245, 249)) } // ReelNotes BG
fn c_card() -> Color32 { pick((0x1B, 0x1C, 0x1F), (255, 255, 255)) } // PANEL
fn c_border() -> Color32 { pick((0x2C, 0x2D, 0x30), (222, 227, 236)) }
fn c_text() -> Color32 { pick((0xE4, 0xE5, 0xE8), (28, 34, 46)) }
fn c_muted() -> Color32 { pick((0x9A, 0x9B, 0xA0), (105, 114, 130)) } // TEXT_DIM
fn c_accent() -> Color32 { pick((0xC9, 0xCB, 0xD0), (37, 99, 235)) } // cutline ACCENT
fn c_on_accent() -> Color32 { pick((0x12, 0x13, 0x16), (255, 255, 255)) } // ON_ACCENT
fn c_accent_soft() -> Color32 { pick((0x34, 0x35, 0x38), (226, 236, 254)) }
fn c_accent_text() -> Color32 { pick((0xE0, 0xE2, 0xE6), (37, 99, 235)) }
fn c_green() -> Color32 { pick((0x4C, 0xAF, 0x50), (22, 150, 85)) } // DONE
fn c_green_soft() -> Color32 { pick((0x1E, 0x33, 0x22), (220, 245, 230)) }
fn c_orange() -> Color32 { pick((0xC9, 0x95, 0x2F), (214, 120, 20)) } // READY yellow
fn c_orange_soft() -> Color32 { pick((0x38, 0x2E, 0x1A), (253, 238, 220)) }
fn c_red() -> Color32 { pick((0xFF, 0x7A, 0x73), (210, 50, 50)) } // OPEN_RED
fn c_red_soft() -> Color32 { pick((0x3A, 0x22, 0x22), (253, 230, 230)) }
fn c_button() -> Color32 { pick((0x2C, 0x2D, 0x30), (238, 241, 246)) } // BUTTON
fn c_choice() -> Color32 { pick((0x24, 0x25, 0x27), (246, 248, 251)) } // PANEL_2
fn c_step() -> Color32 { pick((0x17, 0x18, 0x1B), (250, 251, 253)) } // PANEL_DARK
fn c_neutral_soft() -> Color32 { pick((0x2C, 0x2D, 0x30), (236, 239, 244)) }
fn c_line() -> Color32 { Color32::from_rgb(0x24, 0x25, 0x27) }

const SEARCH_SECONDS: u64 = 8;
const PING_EVERY: Duration = Duration::from_secs(20);
const DEMO_IP: &str = "sýnidæmi";

#[derive(Serialize, Deserialize, Clone)]
struct Saved {
    ip: String,
    name: String,
    serial: String,
    user: String,
    password: String,
}

#[derive(Clone, Default)]
struct Display {
    power: String,
    brightness: f32,
    volume: f32,
    contrast: f32,
    output: String,
    #[allow(dead_code)]
    standby_secs: i64,
}

struct Player {
    ip: String,
    name: String,
    description: String,
    serial: String,
    model: String,
    firmware: String,
    presentation: String,
    uptime: String,
    user: String,
    password: String,
    demo: bool,
    online: Option<bool>,
    display: Option<Display>,
    display_error: Option<String>,
    loading_display: bool,
    busy: u32,
    snapshot: Option<egui::TextureHandle>,
    snapshot_info: String,
    snapshot_loading: bool,
    /// The last snapshot as the player sent it (JPEG/PNG), for the preview window.
    snapshot_bytes: Option<Vec<u8>>,
    udp_text: String,
    show_password: bool,
    /// True while the player is reached through BSN.cloud instead of the local network
    /// (set by the worker threads).
    via_cloud: Arc<AtomicBool>,
    /// `status.health` from the BrightSign account, when known.
    health: String,
    /// HDMI power-save state (true = HDMI signal off), used on players without display control.
    hdmi_off: Option<bool>,
    /// The BSN.cloud screen group it belongs to (from the account), when known.
    group_id: String,
    group_name: String,
    /// Its device id in BSN.cloud (to move it to another group).
    bsn_id: String,
    /// The screen's settings as last read or sent (what an undo goes back to).
    sent: Option<Display>,
}

/// Where a request for one player goes: straight to it on the local network, or through
/// the BSN.cloud relay when it can't be reached locally and the person is signed in.
#[derive(Clone)]
struct Target {
    ip: String,
    serial: String,
    creds: Credentials,
    session: bsn::Session,
    via_cloud: Arc<AtomicBool>,
}

impl Target {
    fn signed_in(&self) -> bool {
        self.session.lock().map(|g| g.is_some()).unwrap_or(false)
    }

    /// True when requests should go through BSN.cloud (decided once per request).
    fn use_cloud(&self) -> bool {
        if self.serial.is_empty() || !self.signed_in() {
            return false;
        }
        if self.via_cloud.load(Ordering::Relaxed) {
            return true;
        }
        !net::reachable(&self.ip)
    }

    fn dws(&self, method: &str, route: &str, body: Option<&Value>, timeout_secs: u64) -> Result<Value, String> {
        if self.use_cloud() {
            self.via_cloud.store(true, Ordering::Relaxed);
            let t = bsn::session_tokens(&self.session)?;
            bsn::relay(&t, &self.serial, method, route, body, timeout_secs)
        } else {
            self.via_cloud.store(false, Ordering::Relaxed);
            net::dws(&self.ip, method, route, &self.creds, body, timeout_secs)
        }
    }

    /// Whether the player answers at all: locally first, then through BSN.cloud.
    fn ping(&self) -> bool {
        if net::reachable(&self.ip) {
            self.via_cloud.store(false, Ordering::Relaxed);
            return true;
        }
        if self.serial.is_empty() || !self.signed_in() {
            return false;
        }
        let ok = bsn::session_tokens(&self.session)
            .and_then(|t| bsn::relay(&t, &self.serial, "GET", "/v1/health", None, 15))
            .is_ok();
        if ok {
            self.via_cloud.store(true, Ordering::Relaxed);
        }
        ok
    }
}

impl Player {
    fn target(&self, session: &bsn::Session) -> Target {
        Target {
            ip: self.ip.clone(),
            serial: self.serial.clone(),
            creds: self.creds(),
            session: session.clone(),
            via_cloud: self.via_cloud.clone(),
        }
    }

    fn cloud(&self) -> bool {
        self.via_cloud.load(Ordering::Relaxed)
    }

    fn new(ip: String, name: String, serial: String) -> Self {
        Player {
            password: serial.clone(),
            ip,
            name,
            description: String::new(),
            serial,
            model: String::new(),
            firmware: String::new(),
            presentation: String::new(),
            uptime: String::new(),
            user: "admin".into(),
            demo: false,
            online: None,
            display: None,
            display_error: None,
            loading_display: false,
            busy: 0,
            snapshot: None,
            snapshot_info: String::new(),
            snapshot_loading: false,
            snapshot_bytes: None,
            udp_text: String::new(),
            show_password: false,
            via_cloud: Arc::new(AtomicBool::new(false)),
            health: String::new(),
            hdmi_off: None,
            group_id: String::new(),
            group_name: String::new(),
            bsn_id: String::new(),
            sent: None,
        }
    }

    fn demo() -> Self {
        let mut p = Player::new(DEMO_IP.into(), "Sýniskjár í móttöku".into(), "DEMO00001".into());
        p.demo = true;
        p.description = "Prufuskjár – engin raunveruleg tenging".into();
        p.model = "XT1144".into();
        p.firmware = "9.0.145".into();
        p.presentation = "Móttaka – opnunartímar".into();
        p.uptime = "3 dagar, 4 klst".into();
        p.online = Some(true);
        p.display = Some(Display {
            power: "on".into(),
            brightness: 80.0,
            volume: 35.0,
            contrast: 50.0,
            output: "HDMI1".into(),
            standby_secs: 0,
        });
        p.sent = p.display.clone();
        p
    }

    fn creds(&self) -> Credentials {
        Credentials { user: self.user.clone(), password: self.password.clone() }
    }

    fn title(&self) -> String {
        if !self.name.trim().is_empty() {
            self.name.clone()
        } else if !self.serial.is_empty() {
            format!("Spilari {}", self.serial)
        } else {
            format!("Spilari {}", self.ip)
        }
    }

    fn saved(&self) -> Saved {
        Saved {
            ip: self.ip.clone(),
            name: self.name.clone(),
            serial: self.serial.clone(),
            user: self.user.clone(),
            password: self.password.clone(),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Level {
    Brightness,
    Volume,
    Contrast,
}

impl Level {
    fn route(self) -> &'static str {
        match self {
            Level::Brightness => "/v1/display-control/brightness",
            Level::Volume => "/v1/display-control/volume",
            Level::Contrast => "/v1/display-control/contrast",
        }
    }
    fn key(self) -> &'static str {
        match self {
            Level::Brightness => "brightness",
            Level::Volume => "volume",
            Level::Contrast => "contrast",
        }
    }
    fn label(self) -> &'static str {
        match self {
            Level::Brightness => "Birta",
            Level::Volume => "Hljóðstyrkur",
            Level::Contrast => "Skerpa",
        }
    }
}

enum Action {
    Select(usize),
    Refresh(usize),
    Power(usize, bool),
    SetLevel(usize, Level, f32),
    Output(usize, &'static str),
    AskReboot(usize),
    Reboot(usize),
    RestartPresentation(usize),
    Snapshot(usize),
    Udp(usize),
    Remove(usize),
    PowerAll(bool),
    Search,
    OpenAdd,
    AddDemo,
    PreviewSnapshot(usize),
    /// Turn the picture on the screen upside down (or back).
    Rotate(usize),
    /// A presentation dropped on a screen: make it play there.
    AssignPresentation(usize, crate::library::Presentation),
    #[allow(dead_code)]
    ToggleTheme,
    OpenAccount,
    Login,
    Logout,
    ChooseNetwork(String),
    LoadCloudDevices,
    AddCloud(usize),
    AddAllCloud,
}

/// The person's BrightSign (BSN.cloud) account.
#[derive(Default)]
struct Account {
    tokens: Option<Tokens>,
    pending: Option<PendingLogin>,
    waiting: bool,
    working: bool,
    networks: Vec<String>,
    network: Option<String>,
    devices: Vec<CloudDevice>,
    loaded_devices: bool,
    error: Option<String>,
    saved_network: Option<String>,
}

struct Info {
    model: Option<String>,
    serial: Option<String>,
    firmware: Option<String>,
    name: Option<String>,
    description: Option<String>,
    presentation: Option<String>,
    uptime: Option<String>,
}

/// A screen being dragged (onto a screen group's tile), by its place in the list.
#[derive(Clone, Copy)]
struct ScreenDrag(usize);

/// Where "Leita að uppfærslum" is.
#[derive(Clone)]
enum UpdateUi {
    Checking,
    UpToDate,
    Available(crate::updater::Release),
    Downloading(crate::updater::Release, f32),
    Failed(String),
}

enum Msg {
    /// The answer to "is there an update?" (`quiet`: the check at start, only a note when there is).
    UpdateChecked { quiet: bool, result: Result<Option<crate::updater::Release>, String> },
    UpdateProgress(f32),
    /// A content-library file copied onto this computer (Safn).
    LocalCopied(Result<PathBuf, String>, Option<(crate::library::ContentItem, PathBuf)>),
    UpdateDownloaded(Result<PathBuf, String>),
    Reach { ip: String, ok: bool },
    Display { ip: String, result: Result<Value, String> },
    Info { ip: String, info: Info },
    Done { ip: String, ok_text: String, result: Result<(), String>, refresh: bool },
    Snapshot { ip: String, result: Result<(egui::ColorImage, String, Vec<u8>), String> },
    Viewer { job: usize, text: String, frac: f32, done: Option<Result<(), String>> },
    LoginRedirect(String),
    LoginClosed(Option<String>),
    LoginDone(Result<Tokens, String>),
    Networks(Result<(Tokens, Vec<String>), String>),
    CloudDevices(Result<(Tokens, Vec<CloudDevice>), String>),
    Lib(LibMsg),
    PowerSave { ip: String, off: Option<bool> },
}

#[derive(Clone, Copy, PartialEq)]
enum ToastKind {
    Ok,
    Error,
    Info,
}

struct Toast {
    text: String,
    kind: ToastKind,
    born: Instant,
}

struct AddDialog {
    ip: String,
    name: String,
    password: String,
    error: Option<String>,
}

pub struct App {
    players: Vec<Player>,
    selected: Option<usize>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    disc_tx: Sender<DiscoveryMsg>,
    disc_rx: Receiver<DiscoveryMsg>,
    searching: bool,
    last_ping: Instant,
    add_dialog: Option<AddDialog>,
    confirm_reboot: Option<usize>,
    toasts: Vec<Toast>,
    screenshot: Option<PathBuf>,
    frame: u64,
    shot_requested: bool,
    started: bool,
    account: Account,
    show_account: bool,
    /// The Safn library (files on this computer) on the left, and whether it's shown.
    files: files::FileBrowser,
    show_files: bool,
    /// Signed in at the last frame (to notice the sign-in going away).
    was_signed_in: bool,
    /// The update check and whether its window is open.
    update: Option<UpdateUi>,
    update_open: bool,
    /// Afturkalla / Endurgera: what can be undone, what can be done again, and whether an
    /// undo or redo is running (then nothing new is recorded).
    history: Vec<undo::Step>,
    future: Vec<undo::Step>,
    replaying: bool,
    /// The signed-in BrightSign account, shared with worker threads.
    session: bsn::Session,
    view: View,
    lib: Library,
    images: ImageCache,
    viewer_jobs: Vec<Option<ViewerJob>>,
    /// Started by ReelNotes as a plugin: the connection to it.
    host: Option<crate::host::HostLink>,
}

impl App {
    /// Messages from ReelNotes (when BrightIdea runs as a ReelNotes plugin).
    fn host_messages(&mut self, ctx: &egui::Context) {
        let Some(link) = self.host.as_mut() else { return };
        for m in link.poll() {
            match m {
                crate::host::FromHost::Hello { library_folder, .. } => {
                    // the Safn library opens where ReelNotes' library is
                    if let Some(d) = library_folder.filter(|d| d.is_dir()) {
                        self.files.go_to(d);
                    }
                }
                crate::host::FromHost::Show => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                crate::host::FromHost::Upload(files) => {
                    let files: Vec<PathBuf> = files.into_iter().filter(|f| f.is_file()).collect();
                    if files.is_empty() {
                        continue;
                    }
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                    if !self.signed_in() {
                        self.toast("Skráðu þig inn á BrightSign aðganginn til að hlaða upp skrám.", ToastKind::Error);
                        crate::host::toast("Skráðu þig inn á BrightSign aðganginn í BrightIdea fyrst.", true);
                        self.show_account = true;
                        continue;
                    }
                    let n = files.len();
                    self.view = View::Content;
                    self.load_library(ctx, View::Content);
                    self.upload_files(ctx, files);
                    crate::host::toast(&format!("Hleð {n} skrám upp í efnissafnið…"), false);
                }
                crate::host::FromHost::Quit => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            }
        }
    }

    pub fn new(cc: &eframe::CreationContext<'_>, screenshot: Option<PathBuf>, demo: bool) -> Self {
        if let Some(storage) = cc.storage {
            // ReelNotes' look is dark only (an old light-theme choice is not used).
            let _ = eframe::get_value::<bool>(storage, "dark").map(|_| set_dark(true));
        }
        setup_style(&cc.egui_ctx);
        let (tx, rx) = channel();
        let (disc_tx, disc_rx) = channel();
        let mut players = Vec::new();
        if let Some(storage) = cc.storage {
            if let Some(saved) = eframe::get_value::<Vec<Saved>>(storage, "players") {
                for s in saved {
                    let mut p = Player::new(s.ip, s.name, s.serial);
                    p.user = if s.user.is_empty() { "admin".into() } else { s.user };
                    p.password = s.password;
                    players.push(p);
                }
            }
        }
        if demo {
            players.push(Player::demo());
        }
        // A sign-in kept from last time (sealed with the Windows user's key; see secret.rs).
        let mut restored = None;
        if let Some(storage) = cc.storage {
            if let Some(refresh) = eframe::get_value::<String>(storage, "bsn_login").and_then(|s| crate::secret::open(&s)) {
                if !refresh.is_empty() {
                    restored = Some(Tokens {
                        access: String::new(),
                        refresh,
                        expires_at: Instant::now(),
                        email: eframe::get_value::<String>(storage, "bsn_email").unwrap_or_default(),
                    });
                }
            }
        }
        App {
            images: ImageCache::default(),
            viewer_jobs: Vec::new(),
            host: crate::host::start(&cc.egui_ctx),
            // `--tab efni|kynningar|timaaaetlun` opens on that view.
            view: {
                let args: Vec<String> = std::env::args().collect();
                match args.iter().position(|a| a == "--tab").and_then(|i| args.get(i + 1)).map(String::as_str) {
                    Some("efni") => View::Content,
                    Some("kynningar") => View::Screens,
                    Some("timaaaetlun") => View::Schedule,
                    _ => View::default(),
                }
            },
            lib: {
                let mut l = Library::default();
                if std::env::args().any(|a| a == "--sample-library") {
                    l.sample = true;
                    l.content = Some(library_ui::sample_content());
                    let (pres, groups) = library_ui::sample_plan();
                    l.set_sample_plan(pres, groups);
                    if std::env::args().any(|a| a == "--open-sample") {
                        l.open_sample();
                    }
                }
                l
            },
            session: Arc::new(Mutex::new(restored)),
            selected: if players.is_empty() { None } else { Some(0) },
            players,
            tx,
            rx,
            disc_tx,
            disc_rx,
            searching: false,
            last_ping: Instant::now(),
            add_dialog: None,
            confirm_reboot: None,
            toasts: Vec::new(),
            screenshot,
            frame: 0,
            shot_requested: false,
            started: false,
            account: Account {
                saved_network: cc.storage.and_then(|s| eframe::get_value::<String>(s, "bsn_network")),
                ..Default::default()
            },
            // `--account` opens straight to the BrightSign account window.
            show_account: std::env::args().any(|a| a == "--account"),
            files: {
                let args: Vec<String> = std::env::args().collect();
                let mut f = match args.iter().position(|a| a == "--files-dir").and_then(|i| args.get(i + 1)) {
                    Some(d) => files::FileBrowser::at(PathBuf::from(d)),
                    None => files::FileBrowser::default(),
                };
                if let Some(p) = cc.storage.and_then(|s| eframe::get_value::<Vec<String>>(s, "files_pinned")) {
                    f.pinned = p.into_iter().map(PathBuf::from).collect();
                }
                if let Some(h) = cc.storage.and_then(|s| eframe::get_value::<f32>(s, "files_tree_h")) {
                    f.tree_h = h;
                }
                f
            },
            show_files: cc.storage.and_then(|s| eframe::get_value::<bool>(s, "show_files")).unwrap_or(true),
            was_signed_in: false,
            update: None,
            update_open: false,
            history: Vec::new(),
            future: Vec::new(),
            replaying: false,
        }
    }

    fn toast(&mut self, text: impl Into<String>, kind: ToastKind) {
        self.toasts.push(Toast { text: text.into(), kind, born: Instant::now() });
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
    }

    fn spawn(&self, ctx: &egui::Context, f: impl FnOnce() -> Msg + Send + 'static) {
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let msg = f();
            let _ = tx.send(msg);
            ctx.request_repaint();
        });
    }

    fn find(&self, ip: &str) -> Option<usize> {
        self.players.iter().position(|p| p.ip == ip)
    }

    // ---------- network actions ----------

    fn start_search(&mut self, ctx: &egui::Context) {
        if self.searching {
            return;
        }
        self.searching = true;
        let c = ctx.clone();
        discovery::search(self.disc_tx.clone(), SEARCH_SECONDS, move || c.request_repaint());
    }

    fn ping_all(&mut self, ctx: &egui::Context) {
        self.last_ping = Instant::now();
        for p in &self.players {
            if p.demo {
                continue;
            }
            let target = p.target(&self.session);
            self.spawn(ctx, move || {
                let ok = target.ping();
                Msg::Reach { ip: target.ip, ok }
            });
        }
    }

    fn refresh(&mut self, ctx: &egui::Context, i: usize) {
        let session = self.session.clone();
        let p = &mut self.players[i];
        if p.demo {
            return;
        }
        p.loading_display = true;
        let target = p.target(&session);
        let ip = p.ip.clone();
        let creds2 = p.creds();
        let ip2 = ip.clone();
        let target2 = target.clone();
        let ip3 = ip.clone();
        self.spawn(ctx, move || {
            let result = target.dws("GET", "/v1/display-control", None, 15);
            Msg::Display { ip, result }
        });
        // HDMI power-save (the original's powerSaveApi), for players without display control.
        self.spawn(ctx, move || {
            let off = target2.dws("GET", "/v1/video/hdmi/output/0/power-save", None, 15).ok().and_then(|v| {
                v.get("enabled").or_else(|| v.pointer("/powerSaveStatus/enabled")).and_then(|x| x.as_bool())
            });
            Msg::PowerSave { ip: ip3, off }
        });
        self.spawn(ctx, move || Msg::Info { info: fetch_info(&ip2, &creds2), ip: ip2 });
    }

    /// Sends one DWS command; shows `ok_text` when it worked.
    #[allow(clippy::too_many_arguments)]
    fn command(&mut self, ctx: &egui::Context, i: usize, method: &'static str, route: &'static str, body: Value, ok_text: String, refresh: bool) {
        let p = &mut self.players[i];
        p.busy += 1;
        let ip = p.ip.clone();
        if p.demo {
            self.spawn(ctx, move || {
                thread::sleep(Duration::from_millis(350));
                Msg::Done { ip, ok_text, result: Ok(()), refresh: false }
            });
            return;
        }
        let target = p.target(&self.session);
        self.spawn(ctx, move || {
            let result = target.dws(method, route, Some(&body), 15).map(|_| ());
            Msg::Done { ip, ok_text, result, refresh }
        });
    }

    fn apply(&mut self, ctx: &egui::Context, action: Action) {
        match action {
            Action::Select(i) => {
                self.selected = Some(i);
                if self.players[i].display.is_none() && !self.players[i].loading_display {
                    self.refresh(ctx, i);
                }
            }
            Action::Refresh(i) => {
                self.refresh(ctx, i);
                if !self.players[i].demo {
                    let target = self.players[i].target(&self.session);
                    self.spawn(ctx, move || {
                        let ok = target.ping();
                        Msg::Reach { ip: target.ip, ok }
                    });
                }
            }
            Action::Power(i, on) => {
                let name = self.players[i].title();
                let ip = self.players[i].ip.clone();
                self.record(if on { format!("Kveikt á „{name}“") } else { format!("„{name}“ í biðstöðu") }, vec![undo::Op::Power { ip, on: !on }], None);
                if let Some(d) = &mut self.players[i].display {
                    d.power = if on { "on".into() } else { "standby".into() };
                }
                let text = if on { format!("Kveikt á skjánum „{name}“") } else { format!("„{name}“ settur í biðstöðu") };
                if self.players[i].display.is_none() && !self.players[i].demo {
                    // No display control on this player: turn the HDMI signal off/on instead
                    // (PUT /v1/video/hdmi/output/0/power-save {enabled}).
                    self.players[i].hdmi_off = Some(!on);
                    self.command(ctx, i, "PUT", "/v1/video/hdmi/output/0/power-save", json!({ "enabled": !on }), text, false);
                } else {
                    let setting = if on { "on" } else { "standby" };
                    self.command(ctx, i, "PUT", "/v1/display-control/power-settings", json!({ "setting": setting }), text, on);
                }
            }
            Action::SetLevel(i, level, v) => {
                let v = v.round();
                // what it was before (the slider already shows the new value)
                let before = self.players[i].sent.as_ref().map(|d| match level {
                    Level::Brightness => d.brightness,
                    Level::Volume => d.volume,
                    Level::Contrast => d.contrast,
                });
                if let Some(b) = before.filter(|b| (*b - v).abs() > 0.5) {
                    let (ip, name) = (self.players[i].ip.clone(), self.players[i].title());
                    self.record(format!("{} á „{name}“ {}%", level.label(), v as i64), vec![undo::Op::Level { ip, level, v: b }], None);
                }
                let pl = &mut self.players[i];
                for d in [&mut pl.display, &mut pl.sent].into_iter().flatten() {
                    match level {
                        Level::Brightness => d.brightness = v,
                        Level::Volume => d.volume = v,
                        Level::Contrast => d.contrast = v,
                    }
                }
                let text = format!("{} stillt á {}%", level.label(), v as i64);
                self.command(ctx, i, "PUT", level.route(), json!({ level.key(): v as i64 }), text, false);
            }
            Action::Output(i, out) => {
                if let Some(d) = &self.players[i].display {
                    let before: &'static str = if d.output == "HDMI2" { "HDMI2" } else { "HDMI1" };
                    if before != out {
                        let (ip, name) = (self.players[i].ip.clone(), self.players[i].title());
                        self.record(format!("Inntak á „{name}“"), vec![undo::Op::Output { ip, out: before }], None);
                    }
                }
                if let Some(d) = &mut self.players[i].display {
                    d.output = out.into();
                }
                let text = if out == "HDMI1" { "Skjárinn sýnir nú efni spilarans".to_string() } else { "Skjárinn sýnir nú HDMI-inntak".to_string() };
                self.command(ctx, i, "PUT", "/v1/display-control/video-output", json!({ "output": out }), text, false);
            }
            Action::Rotate(i) => {
                {
                    let (ip, name) = (self.players[i].ip.clone(), self.players[i].title());
                    self.record(format!("Mynd snúið á „{name}“"), vec![undo::Op::Rotate { ip }], None);
                }
                // The DWS screen configuration (the original's screenModesApi):
                // GET /v1/video/screen/modes → [{outputName, screenX, screenY, transform, enabled, videoMode}],
                // PUT the same list back as {screenConfigs} with transform "180" (or "normal").
                // On its own the player turns it back when it restarts (the presentation sets the
                // screen's orientation each time it starts), so the presentations in the
                // screen's group get Skjástjórn's video-mode plugin, which keeps it turned
                // (library::ensure_rotation_plugin), and the player's registry remembers it.
                let pres = self.screen_presentations(i);
                let signed_in = self.signed_in();
                let session = self.session.clone();
                let p = &mut self.players[i];
                p.busy += 1;
                let ip = p.ip.clone();
                let name = p.title();
                let demo = p.demo;
                let target = p.target(&self.session);
                self.spawn(ctx, move || {
                    if demo {
                        thread::sleep(Duration::from_millis(350));
                        return Msg::Done { ip, ok_text: format!("Myndinni á „{name}“ var snúið um 180°"), result: Ok(()), refresh: false };
                    }
                    let mut note = String::new();
                    let result = (|| -> Result<bool, String> {
                        let v = target.dws("GET", "/v1/video/screen/modes", None, 15)?;
                        let list = v.as_array().cloned().ok_or("Spilarinn sagði ekki hvernig skjárinn er stilltur.")?;
                        if list.is_empty() {
                            return Err("Spilarinn fann engan skjá til að snúa.".into());
                        }
                        // Upside down now when the first screen in use is turned 180°.
                        let first = list.iter().find(|s| s.get("enabled").and_then(|e| e.as_bool()).unwrap_or(true)).unwrap_or(&list[0]);
                        let flipped = first.get("transform").and_then(|t| t.as_str()) == Some("180");
                        let new_transform = if flipped { "normal" } else { "180" };
                        // Remember it on the player (read by the plugin when the presentation starts).
                        let reg = format!("/v1/registry/{}/{}", crate::library::ROTATE_REGISTRY_SECTION, crate::library::ROTATE_REGISTRY_KEY);
                        let _ = target.dws("PUT", &reg, Some(&json!({ "value": new_transform })), 15);
                        // Keep it turned after restarts: the plugin in every presentation the group plays.
                        if new_transform == "180" {
                            if !signed_in || pres.is_empty() {
                                note = " Skjárinn er ekki í skjáahópi með kynningu í BrightSign aðganginum, svo myndin gæti snúist aftur þegar spilarinn endurræsir sig.".into();
                            } else {
                                let mut failed = Vec::new();
                                match bsn::session_tokens(&session) {
                                    Ok(t) => {
                                        for (id, pname) in &pres {
                                            if let Err(e) = crate::library::ensure_rotation_plugin(&t, id) {
                                                failed.push(format!("{pname}: {e}"));
                                            }
                                        }
                                    }
                                    Err(e) => failed.push(e),
                                }
                                note = if failed.is_empty() {
                                    " Spilarinn endurræsir sig og snúningurinn helst eftir það.".into()
                                } else {
                                    format!(" Ekki tókst að festa snúninginn í kynningunni ({}), svo hann gæti horfið þegar spilarinn endurræsir sig.", failed.join("; "))
                                };
                            }
                        }
                        let configs: Vec<Value> = list
                            .iter()
                            .map(|s| {
                                let mut c = s.clone();
                                if c.get("enabled").and_then(|e| e.as_bool()).unwrap_or(true) {
                                    c["transform"] = json!(new_transform);
                                }
                                c
                            })
                            .collect();
                        target.dws("PUT", "/v1/video/screen/modes", Some(&json!({ "screenConfigs": configs })), 30)?;
                        Ok(!flipped)
                    })();
                    let ok_text = match result {
                        Ok(true) => format!("Myndinni á „{name}“ var snúið um 180°.{note}"),
                        _ => format!("Myndin á „{name}“ snýr aftur rétt. Spilarinn endurræsir sig."),
                    };
                    Msg::Done { ip, ok_text, result: result.map(|_| ()), refresh: false }
                });
            }
            Action::AskReboot(i) => self.confirm_reboot = Some(i),
            Action::Reboot(i) => {
                let name = self.players[i].title();
                if !self.players[i].demo {
                    self.players[i].online = None;
                }
                self.command(ctx, i, "PUT", "/v1/control/reboot", json!({}), format!("„{name}“ er að endurræsa sig. Það tekur um eina mínútu."), false);
            }
            Action::RestartPresentation(i) => {
                let p = &mut self.players[i];
                p.busy += 1;
                let ip = p.ip.clone();
                let demo = p.demo;
                let ok_text = format!("Kynningin á „{}“ var endurræst", p.title());
                self.spawn(ctx, move || {
                    let result = if demo {
                        thread::sleep(Duration::from_millis(300));
                        Ok(())
                    } else {
                        net::lws_get(&ip, "/RestartScript").map(|_| ())
                    };
                    Msg::Done { ip, ok_text, result, refresh: false }
                });
            }
            Action::Snapshot(i) => {
                let session = self.session.clone();
                let p = &mut self.players[i];
                p.snapshot_loading = true;
                let ip = p.ip.clone();
                let demo = p.demo;
                let target = p.target(&session);
                self.spawn(ctx, move || {
                    let result = if demo {
                        thread::sleep(Duration::from_millis(500));
                        Ok((demo_picture(), "Sýnimynd".to_string(), Vec::new()))
                    } else {
                        take_snapshot(&target)
                    };
                    Msg::Snapshot { ip, result }
                });
            }
            Action::Udp(i) => {
                let p = &mut self.players[i];
                let text = p.udp_text.trim().to_string();
                if text.is_empty() {
                    return;
                }
                let result = if p.demo { Ok(()) } else { net::send_udp(&p.ip, &text) };
                match result {
                    Ok(()) => self.toast(format!("Skipunin „{text}“ var send"), ToastKind::Ok),
                    Err(e) => self.toast(format!("Gat ekki sent skipun: {e}"), ToastKind::Error),
                }
            }
            Action::Remove(i) => {
                let name = self.players[i].title();
                self.players.remove(i);
                self.selected = if self.players.is_empty() { None } else { Some(i.min(self.players.len() - 1)) };
                self.toast(format!("„{name}“ var fjarlægður af listanum"), ToastKind::Info);
            }
            Action::PowerAll(on) => {
                let n = self.players.len();
                for i in 0..n {
                    if let Some(d) = &mut self.players[i].display {
                        d.power = if on { "on".into() } else { "standby".into() };
                    }
                    let name = self.players[i].title();
                    let text = if on { format!("Kveikt á „{name}“") } else { format!("„{name}“ í biðstöðu") };
                    let setting = if on { "on" } else { "standby" };
                    self.command(ctx, i, "PUT", "/v1/display-control/power-settings", json!({ "setting": setting }), text, false);
                }
            }
            Action::OpenAccount => self.show_account = true,
            Action::Login => self.start_login(ctx),
            Action::Logout => {
                let taken = self.session.lock().ok().and_then(|mut g| g.take());
                if let Some(t) = taken {
                    thread::spawn(move || bsn::logout(&t));
                }
                self.on_signed_out();
                self.toast("Þú ert skráð(ur) út af BrightSign aðganginum", ToastKind::Info);
            }
            Action::ChooseNetwork(name) => {
                self.account.network = Some(name.clone());
                self.account.saved_network = Some(name);
                self.load_cloud_devices(ctx);
            }
            Action::LoadCloudDevices => self.load_cloud_devices(ctx),
            Action::AddCloud(k) => {
                if let Some(d) = self.account.devices.get(k).cloned() {
                    if let Some(i) = self.add_cloud_device(&d) {
                        self.selected = Some(i);
                        self.refresh(ctx, i);
                        let title = self.players[i].title();
                        self.toast(format!("„{title}“ bætt á listann"), ToastKind::Ok);
                    }
                }
            }
            Action::AddAllCloud => {
                let devices = self.account.devices.clone();
                let mut added = 0;
                for d in &devices {
                    if let Some(i) = self.add_cloud_device(d) {
                        self.refresh(ctx, i);
                        added += 1;
                    }
                }
                if self.selected.is_none() && !self.players.is_empty() {
                    self.selected = Some(0);
                }
                self.toast(format!("{added} skjám bætt á listann"), ToastKind::Ok);
            }
            Action::Search => self.start_search(ctx),
            Action::ToggleTheme => {
                set_dark(!dark());
                setup_style(ctx);
            }
            Action::OpenAdd => {
                self.add_dialog = Some(AddDialog { ip: String::new(), name: String::new(), password: String::new(), error: None })
            }
            Action::AssignPresentation(i, pres) => self.assign_to_screen(ctx, i, pres),
            Action::PreviewSnapshot(i) => {
                let p = &self.players[i];
                if let Some(bytes) = p.snapshot_bytes.clone() {
                    let ext = if bytes.starts_with(&[0x89, b'P', b'N', b'G']) { "png" } else { "jpg" };
                    let name = format!("Skjámynd {}", p.title());
                    self.open_viewer(ctx, name.clone(), vec![ViewItem { name, kind: "Image".into(), secs: None, source: Source::Bytes(bytes, ext) }]);
                }
            }
            Action::AddDemo => {
                if self.find(DEMO_IP).is_none() {
                    self.players.push(Player::demo());
                }
                self.selected = self.find(DEMO_IP);
            }
        }
    }

    // ---------- BrightSign account ----------

    fn start_login(&mut self, ctx: &egui::Context) {
        if self.account.waiting {
            return;
        }
        let pending = bsn::start_login();
        let url = pending.url.clone();
        self.account.pending = Some(pending);
        self.account.waiting = true;
        self.account.error = None;
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let msg = run_login_window(&url);
            let _ = tx.send(msg);
            ctx.request_repaint();
        });
    }

    fn signed_in(&self) -> bool {
        self.session.lock().map(|g| g.is_some()).unwrap_or(false)
    }

    /// Shows an account error; a sign-in that ran out is dropped so the person can sign in again.
    fn account_failed(&mut self, e: String) {
        if e.contains("Skráðu þig inn aftur") {
            if let Ok(mut g) = self.session.lock() {
                *g = None;
            }
            self.account.tokens = None;
            for p in &self.players {
                p.via_cloud.store(false, Ordering::Relaxed);
            }
        }
        self.account.error = Some(e);
    }

    fn load_networks(&mut self, ctx: &egui::Context) {
        if !self.signed_in() {
            return;
        }
        let session = self.session.clone();
        self.account.working = true;
        self.spawn(ctx, move || Msg::Networks(bsn::session_tokens(&session).and_then(|t| bsn::networks(&t).map(|n| (t, n)))));
    }

    fn load_cloud_devices(&mut self, ctx: &egui::Context) {
        let Some(net) = self.account.network.clone() else { return };
        if !self.signed_in() {
            return;
        }
        let session = self.session.clone();
        self.account.working = true;
        self.spawn(ctx, move || {
            Msg::CloudDevices(bsn::session_tokens(&session).and_then(|t| {
                bsn::open_network(&t, &net)?;
                bsn::devices(&t).map(|d| (t, d))
            }))
        });
    }

    /// Puts a player from the account on the list (or updates it) and returns its place.
    /// Players without a known local address are reached through BSN.cloud only.
    fn add_cloud_device(&mut self, d: &CloudDevice) -> Option<usize> {
        let i = match self.players.iter().position(|p| !d.serial.is_empty() && p.serial == d.serial) {
            Some(i) => i,
            None => {
                let ip = d.local_ip.clone().unwrap_or_else(|| format!("bsn:{}", d.serial));
                match self.find(&ip) {
                    Some(i) => i,
                    None => {
                        self.players.push(Player::new(ip, String::new(), d.serial.clone()));
                        self.players.len() - 1
                    }
                }
            }
        };
        self.update_from_cloud(i, d);
        Some(i)
    }

    /// Fills in what the account knows about a player already on the list.
    fn update_from_cloud(&mut self, i: usize, d: &CloudDevice) {
        let p = &mut self.players[i];
        if let Some(ip) = &d.local_ip {
            p.ip = ip.clone();
        }
        let generic = p.name.is_empty() || p.name.starts_with("Spilari ");
        if generic && !d.name.is_empty() {
            p.name = d.name.clone();
        }
        if !d.description.is_empty() {
            p.description = d.description.clone();
        }
        if !d.model.is_empty() {
            p.model = d.model.clone();
        }
        if !d.firmware.is_empty() {
            p.firmware = d.firmware.clone();
        }
        if !d.uptime.is_empty() && p.uptime.is_empty() {
            p.uptime = d.uptime.clone();
        }
        p.health = d.health.clone();
        if !d.group_id.is_empty() {
            p.group_id = d.group_id.clone();
            p.group_name = d.group_name.clone();
        }
        if !d.id.is_empty() {
            p.bsn_id = d.id.clone();
        }
        if p.serial.is_empty() {
            p.serial = d.serial.clone();
        }
    }

    fn handle_messages(&mut self, ctx: &egui::Context) {
        while let Ok(m) = self.disc_rx.try_recv() {
            match m {
                DiscoveryMsg::Found(f) => self.on_found(ctx, f),
                DiscoveryMsg::Finished => {
                    self.searching = false;
                }
                DiscoveryMsg::Failed(e) => {
                    self.searching = false;
                    self.toast(e, ToastKind::Error);
                }
            }
        }
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Reach { ip, ok } => {
                    if let Some(i) = self.find(&ip) {
                        self.players[i].online = Some(ok);
                    }
                }
                Msg::Display { ip, result } => {
                    if let Some(i) = self.find(&ip) {
                        let p = &mut self.players[i];
                        p.loading_display = false;
                        match result {
                            Ok(v) => {
                                p.online = Some(true);
                                p.display = Some(parse_display(&v));
                                p.sent = p.display.clone();
                                p.display_error = None;
                            }
                            Err(e) => {
                                p.display_error = Some(e);
                            }
                        }
                    }
                }
                Msg::Info { ip, info } => {
                    if let Some(i) = self.find(&ip) {
                        let p = &mut self.players[i];
                        fn set(dst: &mut String, v: Option<String>) {
                            if let Some(v) = v.filter(|s| !s.is_empty()) {
                                *dst = v;
                            }
                        }
                        if p.name.is_empty() {
                            set(&mut p.name, info.name);
                        }
                        set(&mut p.model, info.model);
                        set(&mut p.firmware, info.firmware);
                        set(&mut p.description, info.description);
                        set(&mut p.presentation, info.presentation);
                        set(&mut p.uptime, info.uptime);
                        if p.serial.is_empty() {
                            if let Some(s) = info.serial.filter(|s| !s.is_empty()) {
                                if p.password.is_empty() {
                                    p.password = s.clone();
                                }
                                p.serial = s;
                            }
                        }
                    }
                }
                Msg::Done { ip, ok_text, result, refresh } => {
                    if let Some(i) = self.find(&ip) {
                        self.players[i].busy = self.players[i].busy.saturating_sub(1);
                        match result {
                            Ok(()) => {
                                self.toast(ok_text, ToastKind::Ok);
                                if refresh {
                                    self.refresh(ctx, i);
                                }
                            }
                            Err(e) => {
                                let name = self.players[i].title();
                                self.toast(format!("{name}: {e}"), ToastKind::Error);
                                self.refresh(ctx, i);
                            }
                        }
                    }
                }
                Msg::Lib(m) => self.on_lib(ctx, m),
                Msg::UpdateChecked { quiet, result } => match (quiet, result) {
                    (true, Ok(Some(r))) => {
                        self.toast(format!("Ný útgáfa af BrightIdea ({}) er komin – Hjálp › Leita að uppfærslum", r.version), ToastKind::Info);
                        self.update = Some(UpdateUi::Available(r));
                        self.update_open = false;
                    }
                    (true, _) => {}
                    (false, Ok(Some(r))) => self.update = Some(UpdateUi::Available(r)),
                    (false, Ok(None)) => self.update = Some(UpdateUi::UpToDate),
                    (false, Err(e)) => self.update = Some(UpdateUi::Failed(e)),
                },
                Msg::LocalCopied(result, from) => self.on_local_copied(result, from),
                Msg::UpdateProgress(f) => {
                    if let Some(UpdateUi::Downloading(r, _)) = self.update.take() {
                        self.update = Some(UpdateUi::Downloading(r, f));
                    }
                }
                Msg::UpdateDownloaded(result) => match result {
                    Ok(path) => match crate::updater::install(&path) {
                        Ok(()) => {
                            // The installer (or, on a Mac, the swap script) takes it from here.
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        Err(e) => self.update = Some(UpdateUi::Failed(e)),
                    },
                    Err(e) => self.update = Some(UpdateUi::Failed(e)),
                },
                Msg::Viewer { job, text, frac, done } => match done {
                    None => {
                        if let Some(Some(j)) = self.viewer_jobs.get_mut(job) {
                            j.text = text;
                            j.frac = frac;
                        }
                    }
                    Some(r) => {
                        if let Some(slot) = self.viewer_jobs.get_mut(job) {
                            *slot = None;
                        }
                        if let Err(e) = r {
                            self.toast(format!("Forskoðun tókst ekki: {e}"), ToastKind::Error);
                        }
                    }
                },
                Msg::PowerSave { ip, off } => {
                    if let Some(i) = self.find(&ip) {
                        self.players[i].hdmi_off = off;
                    }
                }
                Msg::LoginRedirect(url) => {
                    self.account.waiting = false;
                    if let Some(p) = self.account.pending.take() {
                        self.account.working = true;
                        self.spawn(ctx, move || Msg::LoginDone(bsn::finish_login(&p, &url)));
                    }
                }
                Msg::LoginClosed(err) => {
                    self.account.waiting = false;
                    self.account.pending = None;
                    if let Some(e) = err {
                        self.account.error = Some(e);
                    }
                }
                Msg::LoginDone(r) => {
                    self.account.working = false;
                    match r {
                        Ok(t) => {
                            let who = if t.email.is_empty() { "BrightSign aðganginn".to_string() } else { t.email.clone() };
                            self.toast(format!("Skráð inn sem {who}"), ToastKind::Ok);
                            if let Ok(mut g) = self.session.lock() {
                                *g = Some(t.clone());
                            }
                            self.account.tokens = Some(t);
                            self.load_networks(ctx);
                        }
                        Err(e) => self.account.error = Some(e),
                    }
                }
                Msg::Networks(r) => {
                    self.account.working = false;
                    match r {
                        Ok((t, nets)) => {
                            self.account.tokens = Some(t);
                            let pick = self.account.saved_network.clone().filter(|s| nets.contains(s)).or_else(|| nets.first().cloned());
                            self.account.networks = nets;
                            if let Some(n) = pick {
                                self.account.network = Some(n);
                                self.load_cloud_devices(ctx);
                            } else {
                                self.account.error = Some("Aðgangurinn þinn tilheyrir engu neti á BSN.cloud.".into());
                            }
                        }
                        Err(e) => self.account_failed(e),
                    }
                }
                Msg::CloudDevices(r) => {
                    self.account.working = false;
                    match r {
                        Ok((t, devices)) => {
                            self.account.tokens = Some(t);
                            // Players already on the list get their names and details from the account,
                            // and are checked again now that they can be reached through BSN.cloud.
                            for d in &devices {
                                if let Some(i) = self.players.iter().position(|p| !d.serial.is_empty() && p.serial == d.serial) {
                                    self.update_from_cloud(i, d);
                                }
                            }
                            self.account.devices = devices;
                            self.account.loaded_devices = true;
                            self.account.error = None;
                            self.ping_all(ctx);
                            if let Some(i) = self.selected {
                                if i < self.players.len() {
                                    self.refresh(ctx, i);
                                }
                            }
                        }
                        Err(e) => self.account_failed(e),
                    }
                }
                Msg::Snapshot { ip, result } => {
                    if let Some(i) = self.find(&ip) {
                        self.players[i].snapshot_loading = false;
                        match result {
                            Ok((img, info, bytes)) => {
                                self.players[i].snapshot_bytes = if bytes.is_empty() { None } else { Some(bytes) };
                                let tex = ctx.load_texture(format!("snap-{ip}"), img, egui::TextureOptions::LINEAR);
                                self.players[i].snapshot = Some(tex);
                                self.players[i].snapshot_info = info;
                            }
                            Err(e) => self.toast(format!("Skjámynd tókst ekki: {e}"), ToastKind::Error),
                        }
                    }
                }
            }
        }
    }

    fn on_found(&mut self, ctx: &egui::Context, f: FoundPlayer) {
        let existing = self
            .players
            .iter()
            .position(|p| (!f.serial.is_empty() && p.serial == f.serial) || p.ip == f.ip);
        let i = match existing {
            Some(i) => {
                let p = &mut self.players[i];
                p.ip = f.ip.clone();
                if p.name.is_empty() {
                    p.name = f.unit_name.clone();
                }
                if p.serial.is_empty() {
                    p.serial = f.serial.clone();
                    if p.password.is_empty() {
                        p.password = f.serial.clone();
                    }
                }
                i
            }
            None => {
                let mut p = Player::new(f.ip.clone(), f.unit_name.clone(), f.serial.clone());
                p.description = f.description.clone();
                let title = p.title();
                self.players.push(p);
                self.toast(format!("Fann skjá: {title}"), ToastKind::Info);
                self.players.len() - 1
            }
        };
        self.players[i].online = Some(true);
        if self.selected.is_none() {
            self.selected = Some(i);
        }
        if self.players[i].display.is_none() && !self.players[i].loading_display {
            self.refresh(ctx, i);
        }
    }

    /// Signed out (by the person, or the sign-in went away): everything that came from the
    /// account goes at once — content, presentations, schedules, an open presentation, the
    /// account's networks and devices — screens reached through BSN.cloud lose that route,
    /// and the sign-in window opens.
    fn on_signed_out(&mut self) {
        for p in self.players.iter_mut() {
            p.via_cloud.store(false, Ordering::Relaxed);
            if p.ip.starts_with("bsn:") {
                p.online = None;
                p.display = None;
                p.hdmi_off = None;
            }
        }
        let saved = self.account.saved_network.clone();
        self.account = Account { saved_network: saved, ..Default::default() };
        if !self.lib.sample {
            self.lib = Library::default();
        }
        self.was_signed_in = false;
        self.show_account = true;
    }

    // ---------- drawing ----------

    /// ReelNotes' menu bar (ui.rs `ui_menu`): menus from the left, the account on the right.
    fn menu_bar(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        egui::TopBottomPanel::top("menu")
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(c_bg()).inner_margin(egui::Margin::symmetric(8, 5)))
            .show(ctx, |ui| {
                egui::MenuBar::new().ui(ui, |ui| {
                    ui.label(RichText::new("▶ BrightIdea").color(c_accent()).strong());
                    ui.add_space(6.0);
                    ui.menu_button("Skrá", |ui| {
                        if ui.button("Leita að skjám").clicked() {
                            actions.push(Action::Search);
                            ui.close();
                        }
                        if ui.button("Bæta við skjá eftir IP…").clicked() {
                            actions.push(Action::OpenAdd);
                            ui.close();
                        }
                        if ui.button("Prófa sýniskjá").clicked() {
                            actions.push(Action::AddDemo);
                            ui.close();
                        }
                        ui.separator();
                        if ui.button("Hlaða upp skrám í Efni…").clicked() {
                            ui.close();
                            if let Some(files) = rfd::FileDialog::new().set_title("Hlaða upp í efnissafnið").pick_files() {
                                self.view = View::Content;
                                self.upload_files(ctx, files);
                            }
                        }
                        ui.separator();
                        if ui.button("Hætta").clicked() {
                            ui.close();
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    });
                    ui.menu_button("Breyta", |ui| self.edit_menu(ctx, ui));
                    ui.menu_button("Skoða", |ui| {
                        if ui.checkbox(&mut self.show_files, "Safn (skrár á tölvunni)").clicked() {
                            ui.close();
                        }
                        ui.separator();
                        for (v, label, key) in [(View::Screens, "Skjáir og kynningar", "Ctrl+1"), (View::Content, "Efni", "Ctrl+2"), (View::Schedule, "Tímaáætlun", "Ctrl+3")] {
                            if ui.button(format!("{label}   {key}")).clicked() {
                                self.view = v;
                                self.load_library(ctx, v);
                                ui.close();
                            }
                        }
                    });
                    ui.menu_button("Aðgangur", |ui| {
                        let label = if self.signed_in() { "Aðgangurinn minn…" } else { "Skrá inn á BrightSign aðganginn…" };
                        if ui.button(label).clicked() {
                            actions.push(Action::OpenAccount);
                            ui.close();
                        }
                        if self.signed_in() && ui.button("Skrá út").clicked() {
                            actions.push(Action::Logout);
                            ui.close();
                        }
                    });
                    ui.menu_button("Hjálp", |ui| {
                        if let Some(h) = &self.host {
                            // viðbót í ReelNotes: ReelNotes setur nýjar útgáfur upp (Viðbætur)
                            let v = if h.version.is_empty() { String::new() } else { format!(" {}", h.version) };
                            ui.label(RichText::new(format!("Viðbót í ReelNotes{v}")).color(c_muted()));
                            ui.label(RichText::new("Nýjar útgáfur: Viðbætur í ReelNotes.").small().color(c_muted()));
                        } else if ui.button("Leita að uppfærslum…").clicked() {
                            ui.close();
                            self.check_updates(ctx, false);
                        }
                        ui.separator();
                        ui.label(RichText::new(format!("BrightIdea {} – stjórnun á BrightSign skjám", crate::updater::VERSION)).strong());
                        ui.label(RichText::new("Útlit, safn og tímalína úr ReelNotes.").color(c_muted()));
                        ui.label(RichText::new("Dragðu skrár úr Safni yfir í Efni til að hlaða þeim upp,\neða beint á tímalínu kynningar.").color(c_muted()));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let who = match &self.account.tokens {
                            Some(t) if !t.email.is_empty() => format!("👤 {}", t.email),
                            Some(_) => "👤 Aðgangurinn minn".to_string(),
                            None => "👤 Skrá inn".to_string(),
                        };
                        if ui.add(egui::Button::new(RichText::new(who).color(c_text())).frame(false)).on_hover_text("BrightSign (BSN.cloud) aðgangurinn þinn").clicked() {
                            actions.push(Action::OpenAccount);
                        }
                        if self.searching {
                            ui.spinner();
                            ui.label(RichText::new("Leita að skjám…").small().color(c_muted()));
                        }
                    });
                });
            });
    }

    /// ReelNotes' status bar (ui.rs `ui_status`): one small line at the bottom.
    fn status_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("status")
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(c_bg()).inner_margin(egui::Margin::symmetric(10, 4)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let online = self.players.iter().filter(|p| p.online == Some(true)).count();
                    let mut text = format!("{} skjáir · {online} svara", self.players.len());
                    match (&self.account.tokens, &self.account.network) {
                        (Some(_), Some(n)) => text.push_str(&format!(" · BSN.cloud: {n}")),
                        (Some(_), None) => text.push_str(" · BSN.cloud: innskráð(ur)"),
                        _ => text.push_str(" · ekki innskráð(ur) á BSN.cloud"),
                    }
                    if let Some(n) = self.lib.content.as_ref().map(|c| c.iter().filter(|c| !c.is_folder).count()) {
                        text.push_str(&format!(" · {n} skrár í efnissafni"));
                    }
                    ui.label(RichText::new(text).small().color(c_muted()));
                    if let Some(t) = self.toasts.last() {
                        if t.born.elapsed() < Duration::from_secs(8) {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.add(egui::Label::new(RichText::new(&t.text).small().color(c_accent())).truncate());
                            });
                        }
                    }
                });
            });
    }

    /// The screens, as a column beside the presentation tiles (was the left side panel).
    fn screen_list(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        {
            {
                let soft = c_muted();
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Skjáir").size(17.0).color(c_text()));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.small_button("➕").on_hover_text("Bæta við skjá eftir IP-tölu").clicked() {
                            actions.push(Action::OpenAdd);
                        }
                        if self.searching {
                            ui.spinner();
                        } else if ui.small_button("⟳").on_hover_text("Leita að skjám á netinu").clicked() {
                            actions.push(Action::Search);
                        }
                    });
                });
                ui.add_space(4.0);
                let bottom_h = if self.players.is_empty() { 0.0 } else { 70.0 };
                let avail = (ui.available_height() - bottom_h).max(60.0);
                egui::ScrollArea::vertical().id_salt("screen-list").max_height(avail).auto_shrink([false, true]).show(ui, |ui| {
                    if self.players.is_empty() {
                        ui.label(RichText::new("Enginn skjár á listanum enn.").color(c_text()));
                        ui.add_space(4.0);
                        let hint = if self.searching {
                            "Leita á netinu…"
                        } else {
                            "Ýttu á ⟳ til að leita á netinu eða ➕ til að bæta skjá við eftir IP-tölu."
                        };
                        ui.label(RichText::new(hint).size(12.5).color(soft));
                    }
                    // In alphabetical order (Icelandic letters in their own places).
                    let mut order: Vec<usize> = (0..self.players.len()).collect();
                    order.sort_by_key(|&i| sort_key(&self.players[i].title()));
                    let dragging = egui::DragAndDrop::payload::<crate::library::Presentation>(ui.ctx());
                    for i in order {
                        let p = &self.players[i];
                        let selected = self.selected == Some(i);
                        let resp = player_row(ui, p, selected);
                        if resp.clicked() {
                            actions.push(Action::Select(i));
                        }
                        if resp.drag_started() {
                            egui::DragAndDrop::set_payload(ui.ctx(), ScreenDrag(i));
                        }
                        // Drop a presentation on a screen to make it play there.
                        if dragging.is_some() && resp.contains_pointer() {
                            ui.painter().rect_stroke(resp.rect, CornerRadius::same(4), Stroke::new(2.0_f32, c_accent()), egui::StrokeKind::Outside);
                        }
                        if let Some(pres) = resp.dnd_release_payload::<crate::library::Presentation>() {
                            actions.push(Action::AssignPresentation(i, (*pres).clone()));
                        }
                        ui.add_space(2.0);
                    }
                });
                if !self.players.is_empty() {
                    ui.add_space(6.0);
                    ui.label(RichText::new("Allir skjáir").small().color(soft));
                    ui.horizontal(|ui| {
                        let w = (ui.available_width() - 8.0) / 2.0;
                        if ui.add_sized([w, 28.0], dark_btn("Kveikja á öllum")).clicked() {
                            actions.push(Action::PowerAll(true));
                        }
                        if ui.add_sized([w, 28.0], dark_btn("Slökkva á öllum")).clicked() {
                            actions.push(Action::PowerAll(false));
                        }
                    });
                }
            }
        }
    }

    /// Shown beside the presentation tiles when no screen is chosen.
    fn empty_compact(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        card().inner_margin(egui::Margin::same(24)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.vertical_centered(|ui| {
                screen_icon(ui, 64.0);
                ui.add_space(10.0);
                if self.players.is_empty() {
                    let title = if self.searching { "Leita að skjám á netinu…" } else { "Engir skjáir fundust enn" };
                    ui.label(RichText::new(title).size(20.0).strong().color(c_text()));
                    ui.add_space(6.0);
                    ui.label(RichText::new("Skjáir á sama neti birtast sjálfkrafa vinstra megin, og skjáir úr BrightSign aðganginum þegar þú hefur skráð þig inn.").color(c_muted()));
                    ui.add_space(14.0);
                    let w = ui.available_width().min(260.0);
                    if ui.add_sized([w, 40.0], primary_btn("🔍  Leita aftur")).clicked() {
                        actions.push(Action::Search);
                    }
                    ui.add_space(6.0);
                    if ui.add_sized([w, 38.0], secondary_btn("➕  Bæta við eftir IP")).clicked() {
                        actions.push(Action::OpenAdd);
                    }
                    ui.add_space(6.0);
                    if ui.add_sized([w, 38.0], secondary_btn("Prófa sýniskjá")).clicked() {
                        actions.push(Action::AddDemo);
                    }
                } else {
                    ui.label(RichText::new("Veldu skjá").size(20.0).strong().color(c_text()));
                    ui.add_space(6.0);
                    ui.label(RichText::new("Smelltu á skjá vinstra megin til að sjá stöðu hans og stjórna honum. Dragðu kynningu yfir skjá til að spila hana þar.").color(c_muted()));
                }
            });
        });
    }

    #[allow(dead_code)]
    fn empty_state(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        ui.vertical_centered(|ui| {
            ui.add_space((ui.available_height() * 0.08).max(16.0));
            card().inner_margin(egui::Margin::same(36)).show(ui, |ui| {
                ui.set_width(600.0);
                ui.vertical_centered(|ui| {
                    screen_icon(ui, 92.0);
                    ui.add_space(14.0);
                    let title = if self.searching { "Leita að skjám á netinu…" } else { "Engir skjáir fundust enn" };
                    ui.label(RichText::new(title).size(24.0).strong().color(c_text()));
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new(
                            "BrightIdea finnur BrightSign spilara á sama neti sjálfkrafa. \
                             Spilarinn þarf að vera tengdur netinu og með staðbundinn vefþjón \
                             og greiningarþjón (DWS) virkan.",
                        )
                        .size(15.0)
                        .color(c_muted()),
                    );
                    ui.add_space(22.0);
                    ui.horizontal(|ui| {
                        let total = 3.0 * 176.0 + 2.0 * 10.0;
                        ui.add_space(((ui.available_width() - total) / 2.0).max(0.0));
                        if ui.add_sized([176.0, 42.0], primary_btn("🔍  Leita aftur")).clicked() {
                            actions.push(Action::Search);
                        }
                        if ui.add_sized([176.0, 42.0], secondary_btn("➕  Bæta við eftir IP")).clicked() {
                            actions.push(Action::OpenAdd);
                        }
                        if ui.add_sized([176.0, 42.0], secondary_btn("Prófa sýniskjá")).clicked() {
                            actions.push(Action::AddDemo);
                        }
                    });
                });
            });
            ui.add_space(18.0);
            ui.horizontal(|ui| {
                let total = 3.0 * 200.0 + 2.0 * 10.0;
                ui.add_space(((ui.available_width() - total) / 2.0).max(0.0));
                step(ui, "1", "Finna", "Skjáir á netinu birtast sjálfkrafa vinstra megin.");
                step(ui, "2", "Velja", "Smelltu á skjá til að sjá stöðu hans.");
                step(ui, "3", "Stjórna", "Kveiktu, slökktu, stilltu birtu og hljóð.");
            });
        });
    }

    fn detail(&mut self, ui: &mut egui::Ui, i: usize, actions: &mut Vec<Action>) {
        let signed_in = self.signed_in();
        let (group, playing) = self.screen_group_info(i);
        let p = &mut self.players[i];
        // Header
        let narrow_head = ui.available_width() < 600.0;
        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                screen_icon(ui, if narrow_head { 44.0 } else { 54.0 });
                ui.add_space(6.0);
                ui.vertical(|ui| {
                    if narrow_head {
                        // Beside the presentation tiles: name on its own line, status and refresh below.
                        ui.add(egui::Label::new(RichText::new(p.title()).size(21.0).strong().color(c_text())).wrap());
                        ui.horizontal(|ui| {
                            status_pill(ui, p);
                            ui.add_space(4.0);
                            if p.loading_display || p.busy > 0 {
                                ui.spinner();
                            } else if ui.add(secondary_btn("⟳  Uppfæra")).clicked() {
                                actions.push(Action::Refresh(i));
                            }
                        });
                    } else {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(p.title()).size(24.0).strong().color(c_text()));
                            ui.add_space(6.0);
                            status_pill(ui, p);
                        });
                    }
                    let mut line = vec![];
                    if !p.description.is_empty() {
                        line.push(p.description.clone());
                    }
                    if !p.demo && !p.ip.starts_with("bsn:") {
                        line.push(format!("IP {}", p.ip));
                    }
                    if !p.model.is_empty() {
                        line.push(p.model.clone());
                    }
                    if p.cloud() {
                        line.push("stýrt í gegnum BSN.cloud".into());
                    }
                    ui.add(egui::Label::new(RichText::new(line.join("  ·  ")).size(14.0).color(c_muted())).wrap());
                    // Which screen group it is in, and what that group plays now.
                    if group.is_some() || signed_in {
                        ui.add_space(6.0);
                        egui::Grid::new(("screen-group", i)).num_columns(2).spacing([10.0, 4.0]).show(ui, |ui| {
                            ui.label(RichText::new("Skjáahópur").size(13.5).color(c_muted()));
                            match &group {
                                Some(g) => ui.add(egui::Label::new(RichText::new(g).size(14.5).strong().color(c_text())).wrap()),
                                None => ui.label(RichText::new("Ekki í skjáahópi").size(14.0).color(c_muted())),
                            };
                            ui.end_row();
                            if group.is_some() {
                                ui.label(RichText::new("Í gangi").size(13.5).color(c_muted()));
                                let on = !playing.starts_with("Ekkert") && playing != "Óþekkt" && !playing.starts_with("Sæki");
                                ui.add(egui::Label::new(RichText::new(if on { format!("▶  {playing}") } else { playing.clone() }).size(14.5).strong().color(if on { c_green() } else { c_muted() })).wrap());
                                ui.end_row();
                            }
                        });
                    }
                });
                if narrow_head {
                    return;
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if p.loading_display || p.busy > 0 {
                        ui.spinner();
                    } else if ui.add(secondary_btn("⟳  Uppfæra")).clicked() {
                        actions.push(Action::Refresh(i));
                    }
                });
            });
        });
        ui.add_space(12.0);

        let wide = ui.available_width() > 760.0;
        let col_w = if wide { (ui.available_width() - 12.0) / 2.0 } else { ui.available_width() };
        let inner = col_w - 34.0;

        let left = |ui: &mut egui::Ui, p: &mut Player, actions: &mut Vec<Action>| {
            // Power
            card().show(ui, |ui| {
                ui.set_width(inner);
                section_title(ui, "Skjárinn", "Kveiktu á skjánum eða settu hann í biðstöðu.");
                ui.add_space(10.0);
                let is_on = p.display.as_ref().map(|d| d.power != "standby").or(p.hdmi_off.map(|off| !off));
                ui.horizontal(|ui| {
                    let w = (ui.available_width() - 10.0) / 2.0;
                    if ui.add_sized([w, 40.0], big_toggle("Kveikt", is_on == Some(true), c_green(), c_green_soft())).clicked() {
                        actions.push(Action::Power(i, true));
                    }
                    if ui.add_sized([w, 40.0], big_toggle("Biðstaða", is_on == Some(false), c_orange(), c_orange_soft())).clicked() {
                        actions.push(Action::Power(i, false));
                    }
                });
                if p.display.is_none() {
                    ui.add_space(8.0);
                    if p.loading_display {
                        ui.label(RichText::new("Sæki stöðu skjásins…").color(c_muted()));
                    } else if let Some(e) = &p.display_error {
                        ui.label(RichText::new(format!("Næ ekki í stöðu skjásins: {e}")).color(c_red()).size(13.0));
                        let hint = if !signed_in && !p.serial.is_empty() && p.online != Some(true) {
                            "Þessi skjár er ekki á sama neti og tölvan. Skráðu þig inn á BrightSign aðganginn (efst til hægri) til að stjórna honum í gegnum BSN.cloud."
                        } else if e.contains("styður ekki") {
                            "Þessi spilari stýrir ekki skjánum sjálfur. Kveikt / Biðstaða kveikir og slekkur á HDMI-merkinu til skjásins, svo hann fer í biðstöðu. Birta og hljóð stillast á skjánum sjálfum."
                        } else {
                            "Stilling birtu, hljóðs og inntaks virkar á skjám með innbyggðum BrightSign spilara. Endurræsing og skjámynd virka samt."
                        };
                        ui.label(RichText::new(hint).color(c_muted()).size(13.0));
                        if !signed_in && !p.serial.is_empty() && p.online != Some(true) && ui.add(primary_btn("👤  Skrá inn")).clicked() {
                            actions.push(Action::OpenAccount);
                        }
                    }
                }
            });
            ui.add_space(12.0);
            // Picture and sound
            card().show(ui, |ui| {
                ui.set_width(inner);
                section_title(ui, "Mynd og hljóð", "Dragðu sleðann – breytingin fer strax á skjáinn.");
                ui.add_space(10.0);
                let enabled = p.display.is_some();
                let mut d = p.display.clone().unwrap_or_default();
                if let Some(v) = level_slider(ui, Level::Brightness, &mut d.brightness, enabled) {
                    actions.push(Action::SetLevel(i, Level::Brightness, v));
                }
                ui.add_space(4.0);
                if let Some(v) = level_slider(ui, Level::Volume, &mut d.volume, enabled) {
                    actions.push(Action::SetLevel(i, Level::Volume, v));
                }
                if let Some(pd) = &mut p.display {
                    pd.brightness = d.brightness;
                    pd.volume = d.volume;
                }
                ui.add_space(8.0);
                ui.label(RichText::new("Hvað á skjárinn að sýna?").strong().color(c_text()));
                ui.add_space(2.0);
                ui.add_enabled_ui(enabled, |ui| {
                    ui.horizontal(|ui| {
                        let w = (ui.available_width() - 10.0) / 2.0;
                        let out = d.output.to_ascii_uppercase();
                        if ui.add_sized([w, 44.0], choice_btn("Efni spilarans", out == "HDMI1")).clicked() {
                            actions.push(Action::Output(i, "HDMI1"));
                        }
                        if ui.add_sized([w, 44.0], choice_btn("HDMI-inntak", out == "HDMI2")).clicked() {
                            actions.push(Action::Output(i, "HDMI2"));
                        }
                    });
                });
            });
        };

        let right = |ui: &mut egui::Ui, p: &mut Player, actions: &mut Vec<Action>| {
            card().show(ui, |ui| {
                ui.set_width(inner);
                section_title(ui, "Hvað er á skjánum?", "Taktu mynd af því sem skjárinn sýnir núna.");
                ui.add_space(10.0);
                let h = (inner * 9.0 / 16.0).min(240.0);
                let (rect, snap_resp) = ui.allocate_exact_size(Vec2::new(inner, h), egui::Sense::click());
                if p.snapshot.is_some() && snap_resp.on_hover_text("Smelltu til að sjá stærra").on_hover_cursor(egui::CursorIcon::ZoomIn).clicked() {
                    actions.push(Action::PreviewSnapshot(i));
                }
                ui.painter().rect_filled(rect, CornerRadius::same(10), pick((10, 13, 19), (30, 36, 50)));
                if let Some(tex) = &p.snapshot {
                    let size = tex.size_vec2();
                    let scale = (rect.width() / size.x).min(rect.height() / size.y);
                    let img_rect = egui::Rect::from_center_size(rect.center(), size * scale);
                    ui.painter().image(tex.id(), img_rect, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
                } else {
                    let text = if p.snapshot_loading { "Tek mynd…" } else { "Engin mynd enn" };
                    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, text, egui::FontId::proportional(16.0), Color32::from_rgb(170, 180, 200));
                }
                if !p.snapshot_info.is_empty() {
                    ui.label(RichText::new(&p.snapshot_info).size(12.0).color(c_muted()));
                }
                ui.add_space(8.0);
                ui.add_enabled_ui(!p.snapshot_loading, |ui| {
                    if ui.add_sized([inner, 40.0], primary_btn("📷  Taka skjámynd")).clicked() {
                        actions.push(Action::Snapshot(i));
                    }
                });
                ui.add_space(6.0);
                // Turn the picture upside down (a screen hung the other way round); pressing again turns it back.
                if ui
                    .add_sized([inner, 38.0], secondary_btn("⟳  Snúa mynd um 180°"))
                    .on_hover_text("Snýr öllu sem skjárinn sýnir á hvolf, t.d. ef sjónvarpið er hengt upp öfugt, og það helst eftir endurræsingu. Spilarinn endurræsir sig (um eina mínútu). Ýttu aftur til að snúa til baka.")
                    .clicked()
                {
                    actions.push(Action::Rotate(i));
                }
            });
            ui.add_space(12.0);
            card().show(ui, |ui| {
                ui.set_width(inner);
                section_title(ui, "Ef eitthvað er að", "Prófaðu fyrst að endurræsa kynninguna.");
                ui.add_space(10.0);
                // Side by side when there is room, one above the other in the narrow column.
                let stacked = inner < 440.0;
                let row = if stacked { Layout::top_down(Align::Min) } else { Layout::left_to_right(Align::Center) };
                ui.with_layout(row, |ui| {
                    let w = if stacked { inner } else { (ui.available_width() - 10.0) / 2.0 };
                    let local = !p.cloud();
                    let r = ui
                        .add_enabled_ui(local, |ui| ui.add_sized([w, 42.0], secondary_btn("⟲  Endurræsa kynningu")))
                        .inner
                        .on_disabled_hover_text("Virkar aðeins þegar skjárinn er á sama neti og tölvan.");
                    if r.clicked() {
                        actions.push(Action::RestartPresentation(i));
                    }
                    if ui.add_sized([w, 42.0], danger_btn("Endurræsa spilara")).clicked() {
                        actions.push(Action::AskReboot(i));
                    }
                });
            });
            ui.add_space(12.0);
            card().show(ui, |ui| {
                ui.set_width(inner);
                section_title(ui, "Senda skipun", "Sendir texta á kynninguna, t.d. til að skipta um efni.");
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let resp = ui.add_sized(
                        [ui.available_width() - 98.0, 36.0],
                        egui::TextEdit::singleline(&mut p.udp_text).hint_text("t.d. naesta eða tilbod"),
                    );
                    let enter = resp.lost_focus() && ui.input(|inp| inp.key_pressed(egui::Key::Enter));
                    let local = !p.cloud();
                    let r = ui
                        .add_enabled_ui(local, |ui| ui.add_sized([88.0, 36.0], primary_btn("Senda")))
                        .inner
                        .on_disabled_hover_text("Skipanir virka aðeins þegar skjárinn er á sama neti og tölvan.");
                    if local && (r.clicked() || enter) {
                        actions.push(Action::Udp(i));
                    }
                });
            });
        };

        if wide {
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(col_w);
                    left(ui, p, actions);
                });
                ui.add_space(12.0);
                ui.vertical(|ui| {
                    ui.set_width(col_w);
                    right(ui, p, actions);
                });
            });
        } else {
            // Narrow (beside the presentation tiles): what's on the screen, troubleshooting and
            // commands first; power, picture and sound below.
            right(ui, p, actions);
            ui.add_space(12.0);
            left(ui, p, actions);
        }

        ui.add_space(12.0);
        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::CollapsingHeader::new(RichText::new("Nánar um spilarann og lykilorð").strong().color(c_text()))
                .id_salt(("more", i))
                .show(ui, |ui| {
                    egui::Grid::new(("info", i)).num_columns(2).spacing([24.0, 8.0]).show(ui, |ui| {
                        let row = |ui: &mut egui::Ui, k: &str, v: &str| {
                            ui.label(RichText::new(k).color(c_muted()));
                            ui.label(RichText::new(if v.is_empty() { "—" } else { v }).color(c_text()));
                            ui.end_row();
                        };
                        row(ui, "Raðnúmer", &p.serial);
                        row(ui, "Gerð", &p.model);
                        row(ui, "Hugbúnaður", &p.firmware);
                        row(ui, "Kynning í gangi", &p.presentation);
                        row(ui, "Í gangi í", &p.uptime);
                        if !p.demo {
                            row(ui, "IP-tala", &p.ip);
                        }
                    });
                    ui.add_space(10.0);
                    if let Some(d) = &mut p.display {
                        let mut c = d.contrast;
                        if let Some(v) = level_slider(ui, Level::Contrast, &mut c, true) {
                            actions.push(Action::SetLevel(i, Level::Contrast, v));
                        }
                        d.contrast = c;
                        ui.add_space(8.0);
                    }
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Nafn á skjá").color(c_muted()));
                        ui.add_sized([220.0, 28.0], egui::TextEdit::singleline(&mut p.name));
                    });
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Notandi").color(c_muted()));
                        ui.add_sized([120.0, 28.0], egui::TextEdit::singleline(&mut p.user));
                        ui.label(RichText::new("Lykilorð").color(c_muted()));
                        ui.add_sized([180.0, 28.0], egui::TextEdit::singleline(&mut p.password).password(!p.show_password));
                        ui.checkbox(&mut p.show_password, "Sýna");
                    });
                    ui.label(RichText::new("Sjálfgefið lykilorð er raðnúmer spilarans.").size(12.0).color(c_muted()));
                    ui.add_space(8.0);
                    if ui.add(secondary_btn("Fjarlægja af listanum")).clicked() {
                        actions.push(Action::Remove(i));
                    }
                });
        });
    }

    fn account_window(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        if !self.show_account {
            return;
        }
        let mut close = false;
        let acc = &self.account;
        let known: Vec<String> = self.players.iter().map(|p| p.serial.clone()).filter(|s| !s.is_empty()).collect();
        modal(ctx, "account", |ui| {
            ui.set_width(560.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("BrightSign aðgangurinn").size(20.0).strong().color(c_text()));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(secondary_btn("Loka")).clicked() {
                        close = true;
                    }
                });
            });
            ui.add_space(4.0);
            match &acc.tokens {
                None => {
                    ui.label(
                        RichText::new(
                            "Skráðu þig inn með sama netfangi og lykilorði og í BrightAuthor:connected (BSN.cloud). \
                             Innskráningarsíða BrightSign opnast í nýjum glugga; lykilorðið fer aldrei í gegnum BrightIdea.",
                        )
                        .color(c_muted()),
                    );
                    ui.add_space(14.0);
                    if acc.waiting {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(RichText::new("Kláraðu innskráninguna í glugganum sem opnaðist…").color(c_text()));
                        });
                    } else if acc.working {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(RichText::new("Skrái inn…").color(c_text()));
                        });
                    } else if ui.add_sized([200.0, 42.0], primary_btn("Skrá inn")).clicked() {
                        actions.push(Action::Login);
                    }
                }
                Some(t) => {
                    let who = if t.email.is_empty() { "BrightSign aðganginn".to_string() } else { t.email.clone() };
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Skráð inn sem").color(c_muted()));
                        ui.label(RichText::new(who).strong().color(c_text()));
                    });
                    ui.add_space(8.0);
                    if !acc.networks.is_empty() {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Net").color(c_muted()));
                            let current = acc.network.clone().unwrap_or_default();
                            egui::ComboBox::from_id_salt("bsn-network").width(300.0).selected_text(current.clone()).show_ui(ui, |ui| {
                                for n in &acc.networks {
                                    if ui.selectable_label(*n == current, n).clicked() && *n != current {
                                        actions.push(Action::ChooseNetwork(n.clone()));
                                    }
                                }
                            });
                        });
                        ui.add_space(8.0);
                    }
                    if acc.working {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(RichText::new("Sæki skjáina úr aðganginum…").color(c_text()));
                        });
                    } else if acc.loaded_devices {
                        let n = acc.devices.len();
                        ui.label(RichText::new(format!("Skjáir í aðganginum: {n}")).strong().color(c_text()));
                        ui.add_space(4.0);
                        egui::ScrollArea::vertical().max_height(300.0).auto_shrink([false, true]).show(ui, |ui| {
                            for (k, d) in acc.devices.iter().enumerate() {
                                egui::Frame::new()
                                    .fill(c_choice())
                                    .stroke(Stroke::new(1.0_f32, c_border()))
                                    .corner_radius(CornerRadius::same(8))
                                    .inner_margin(egui::Margin::symmetric(10, 8))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.horizontal(|ui| {
                                            ui.vertical(|ui| {
                                                let name = if d.name.is_empty() { format!("Spilari {}", d.serial) } else { d.name.clone() };
                                                ui.label(RichText::new(name).strong().color(c_text()));
                                                let ip = d.local_ip.clone().unwrap_or_else(|| "IP-tala óþekkt".into());
                                                let mut parts = vec![d.serial.clone(), d.model.clone(), ip];
                                                parts.retain(|s| !s.is_empty());
                                                ui.label(RichText::new(parts.join("  ·  ")).size(12.5).color(c_muted()));
                                            });
                                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                if known.contains(&d.serial) {
                                                    ui.label(RichText::new("✔ Á listanum").color(c_green()));
                                                } else if ui.add(secondary_btn("Bæta við")).clicked() {
                                                    actions.push(Action::AddCloud(k));
                                                }
                                                if !d.health.is_empty() {
                                                    ui.label(RichText::new(&d.health).size(12.5).color(c_muted()));
                                                }
                                            });
                                        });
                                    });
                                ui.add_space(4.0);
                            }
                        });
                    }
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if acc.loaded_devices && !acc.devices.is_empty() && ui.add_sized([200.0, 38.0], primary_btn("Bæta öllum á listann")).clicked() {
                            actions.push(Action::AddAllCloud);
                        }
                        if ui.add_sized([110.0, 38.0], secondary_btn("⟳  Uppfæra")).clicked() {
                            actions.push(Action::LoadCloudDevices);
                        }
                        if ui.add_sized([110.0, 38.0], danger_btn("Skrá út")).clicked() {
                            actions.push(Action::Logout);
                        }
                    });
                }
            }
            if let Some(e) = &acc.error {
                ui.add_space(8.0);
                ui.label(RichText::new(e).color(c_red()));
            }
        });
        if close {
            self.show_account = false;
        }
    }

    fn check_updates(&mut self, ctx: &egui::Context, quiet: bool) {
        if !quiet {
            self.update = Some(UpdateUi::Checking);
            self.update_open = true;
        }
        self.spawn(ctx, move || Msg::UpdateChecked { quiet, result: crate::updater::check() });
    }

    /// The "Leita að uppfærslum" window.
    fn update_window(&mut self, ctx: &egui::Context) {
        if !self.update_open {
            return;
        }
        let Some(state) = self.update.clone() else { return };
        let mut close = false;
        let mut start: Option<crate::updater::Release> = None;
        let mut again = false;
        modal(ctx, "update", |ui| {
            ui.set_width(460.0);
            ui.label(RichText::new("Uppfærslur").size(18.0).strong().color(c_text()));
            ui.label(RichText::new(format!("Þú ert með BrightIdea {}.", crate::updater::VERSION)).color(c_muted()));
            ui.add_space(10.0);
            match &state {
                UpdateUi::Checking => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Athuga hvort ný útgáfa er komin á GitHub…");
                    });
                }
                UpdateUi::UpToDate => {
                    ui.label(RichText::new("✔  Þú ert með nýjustu útgáfuna.").color(c_green()));
                }
                UpdateUi::Failed(e) => {
                    ui.label(RichText::new(e).color(c_red()));
                    ui.add_space(6.0);
                    if ui.add(secondary_btn("Reyna aftur")).clicked() {
                        again = true;
                    }
                }
                UpdateUi::Available(r) => {
                    ui.label(RichText::new(format!("Ný útgáfa er komin: BrightIdea {}", r.version)).strong().color(c_text()));
                    if !r.notes.is_empty() {
                        ui.add_space(4.0);
                        egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
                            ui.label(RichText::new(&r.notes).color(c_muted()));
                        });
                    }
                    ui.add_space(8.0);
                    ui.label(RichText::new("BrightIdea lokast á meðan uppfærslan er sett upp og opnast svo aftur.").small().color(c_muted()));
                    ui.add_space(6.0);
                    if ui.add_sized([260.0, 32.0], primary_btn(&format!("⬇  Sækja og setja upp ({})", library_ui::size_text(r.size)))).clicked() {
                        start = Some(r.clone());
                    }
                }
                UpdateUi::Downloading(r, f) => {
                    ui.label(format!("Sæki BrightIdea {}…", r.version));
                    ui.add(egui::ProgressBar::new(*f).show_percentage());
                }
            }
            ui.add_space(10.0);
            if !matches!(state, UpdateUi::Downloading(..)) && ui.add(secondary_btn("Loka")).clicked() {
                close = true;
            }
        });
        if again {
            self.check_updates(ctx, false);
        }
        if let Some(r) = start {
            self.update = Some(UpdateUi::Downloading(r.clone(), 0.0));
            let tx = self.tx.clone();
            let c = ctx.clone();
            thread::spawn(move || {
                let progress = |f: f32| {
                    let _ = tx.send(Msg::UpdateProgress(f));
                    c.request_repaint();
                };
                let result = crate::updater::download(&r, &progress);
                let _ = tx.send(Msg::UpdateDownloaded(result));
                c.request_repaint();
            });
        }
        if close {
            self.update_open = false;
        }
    }

    fn dialogs(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        self.account_window(ctx, actions);
        self.update_window(ctx);
        if let Some(i) = self.confirm_reboot {
            let name = self.players.get(i).map(|p| p.title()).unwrap_or_default();
            let mut close = false;
            modal(ctx, "reboot", |ui| {
                ui.label(RichText::new("Endurræsa spilara?").size(20.0).strong().color(c_text()));
                ui.add_space(6.0);
                ui.label(RichText::new(format!("„{name}“ verður svartur í um eina mínútu á meðan hann ræsir sig aftur.")).color(c_muted()));
                ui.add_space(16.0);
                ui.horizontal(|ui| {
                    if ui.add_sized([150.0, 38.0], danger_btn("Já, endurræsa")).clicked() {
                        actions.push(Action::Reboot(i));
                        close = true;
                    }
                    if ui.add_sized([110.0, 38.0], secondary_btn("Hætta við")).clicked() {
                        close = true;
                    }
                });
            });
            if close {
                self.confirm_reboot = None;
            }
        }

        let mut add: Option<(String, String, String)> = None;
        let mut close_add = false;
        if let Some(d) = &mut self.add_dialog {
            modal(ctx, "add", |ui| {
                ui.label(RichText::new("Bæta við skjá").size(20.0).strong().color(c_text()));
                ui.add_space(4.0);
                ui.label(RichText::new("Sláðu inn IP-tölu spilarans. Hún sést á skjánum þegar hann ræsir sig.").color(c_muted()));
                ui.add_space(12.0);
                egui::Grid::new("addgrid").num_columns(2).spacing([12.0, 10.0]).show(ui, |ui| {
                    ui.label("IP-tala");
                    ui.add_sized([240.0, 30.0], egui::TextEdit::singleline(&mut d.ip).hint_text("t.d. 192.168.1.50"));
                    ui.end_row();
                    ui.label("Nafn (val)");
                    ui.add_sized([240.0, 30.0], egui::TextEdit::singleline(&mut d.name).hint_text("t.d. Skjár í anddyri"));
                    ui.end_row();
                    ui.label("Lykilorð (val)");
                    ui.add_sized([240.0, 30.0], egui::TextEdit::singleline(&mut d.password).password(true).hint_text("raðnúmer spilarans"));
                    ui.end_row();
                });
                if let Some(e) = &d.error {
                    ui.add_space(6.0);
                    ui.label(RichText::new(e).color(c_red()));
                }
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    if ui.add_sized([130.0, 38.0], primary_btn("Bæta við")).clicked() {
                        let ip = d.ip.trim().to_string();
                        if ip.is_empty() || ip.contains(' ') {
                            d.error = Some("Þetta lítur ekki út eins og IP-tala.".into());
                        } else {
                            add = Some((ip, d.name.trim().to_string(), d.password.clone()));
                        }
                    }
                    if ui.add_sized([110.0, 38.0], secondary_btn("Hætta við")).clicked() {
                        close_add = true;
                    }
                });
            });
        }
        if let Some((ip, name, password)) = add {
            self.add_dialog = None;
            let i = match self.find(&ip) {
                Some(i) => i,
                None => {
                    let mut p = Player::new(ip, name, String::new());
                    p.password = password;
                    self.players.push(p);
                    self.players.len() - 1
                }
            };
            actions.push(Action::Select(i));
            actions.push(Action::Refresh(i));
        }
        if close_add {
            self.add_dialog = None;
        }
    }

    fn toasts(&mut self, ctx: &egui::Context) {
        self.toasts.retain(|t| t.born.elapsed() < Duration::from_secs(5));
        if self.toasts.is_empty() {
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(500));
        egui::Area::new(egui::Id::new("toasts"))
            .anchor(egui::Align2::RIGHT_BOTTOM, [-20.0, -20.0])
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                for t in &self.toasts {
                    let (fg, bg) = match t.kind {
                        ToastKind::Ok => (c_green(), c_green_soft()),
                        ToastKind::Error => (c_red(), c_red_soft()),
                        ToastKind::Info => (c_accent_text(), c_accent_soft()),
                    };
                    egui::Frame::new()
                        .fill(bg)
                        .stroke(Stroke::new(1.0_f32, fg.gamma_multiply(0.5)))
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(egui::Margin::symmetric(14, 10))
                        .show(ui, |ui| {
                            ui.set_max_width(380.0);
                            ui.label(RichText::new(&t.text).color(fg).size(14.0));
                        });
                    ui.add_space(6.0);
                }
            });
    }

    fn handle_screenshot(&mut self, ctx: &egui::Context) {
        let Some(path) = self.screenshot.clone() else { return };
        ctx.request_repaint();
        self.frame += 1;
        if self.frame >= 120 && !self.shot_requested {
            self.shot_requested = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
        }
        let shot = ctx.input(|i| {
            i.raw.events.iter().find_map(|e| match e {
                egui::Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        });
        if let Some(image) = shot {
            let [w, h] = image.size;
            let mut bytes = Vec::with_capacity(w * h * 4);
            for px in &image.pixels {
                bytes.extend_from_slice(&px.to_srgba_unmultiplied());
            }
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            if let Some(buf) = image::RgbaImage::from_raw(w as u32, h as u32, bytes) {
                if let Err(e) = buf.save(&path) {
                    eprintln!("Gat ekki vistað mynd: {e}");
                }
            }
            std::process::exit(0);
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if !self.started {
            self.started = true;
            self.start_search(ctx);
            // A quiet look for a newer version (a note only when there is one). As a ReelNotes
            // plugin, ReelNotes installs new versions instead.
            if self.screenshot.is_none() && self.host.is_none() {
                self.check_updates(ctx, true);
            }
            if self.signed_in() && self.screenshot.is_none() {
                // Signed in from last time: read the account first; that pings every player.
                self.load_networks(ctx);
            } else {
                self.ping_all(ctx);
                if let Some(i) = self.selected {
                    self.refresh(ctx, i);
                }
            }
        }
        // The account window shows the session's current tokens (workers may have refreshed them).
        self.account.tokens = self.session.lock().ok().and_then(|g| g.clone());
        // The sign-in went away (signed out here or elsewhere): show it at once.
        let signed_in = self.account.tokens.is_some();
        if self.was_signed_in && !signed_in {
            self.on_signed_out();
        }
        self.was_signed_in = signed_in;
        self.handle_messages(ctx);
        self.host_messages(ctx);
        if self.last_ping.elapsed() > PING_EVERY {
            self.ping_all(ctx);
        }
        ctx.request_repaint_after(Duration::from_secs(2));

        let mut actions = Vec::new();
        // ReelNotes' layout (ui.rs `draw`): menu bar, status bar, the library on the left,
        // document tabs over the middle.
        self.menu_bar(ctx, &mut actions);
        self.status_bar(ctx);
        if self.show_files {
            let panel = egui::SidePanel::left("files")
                .default_width(290.0)
                .width_range(200.0..=520.0)
                .frame(egui::Frame::new().fill(c_card()).inner_margin(egui::Margin::symmetric(10, 4)))
                .show(ctx, |ui| self.files_panel(ctx, ui));
            // A file from the content library dropped here is copied onto the computer.
            if egui::DragAndDrop::has_payload_of_type::<crate::library::ContentItem>(ctx) {
                let rect = panel.response.rect;
                if ctx.pointer_latest_pos().is_some_and(|p| rect.contains(p)) {
                    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("safn-drop")));
                    painter.rect_stroke(rect.shrink(3.0), CornerRadius::same(6), Stroke::new(2.0_f32, c_accent()), egui::StrokeKind::Inside);
                    painter.text(rect.center_bottom() - Vec2::new(0.0, 40.0), egui::Align2::CENTER_CENTER, "Slepptu til að afrita á tölvuna", egui::FontId::proportional(14.0), Color32::WHITE);
                    if ctx.input(|i| i.pointer.any_released()) {
                        if let Some(c) = egui::DragAndDrop::take_payload::<crate::library::ContentItem>(ctx) {
                            let item = (*c).clone();
                            self.copy_to_computer(ctx, item);
                        }
                    }
                }
            }
        }
        self.tabs_bar(ctx);
        ctx.input(|i| {
            if i.modifiers.command && i.key_pressed(egui::Key::Num1) {
                self.view = View::Screens;
            } else if i.modifiers.command && i.key_pressed(egui::Key::Num2) {
                self.view = View::Content;
            } else if i.modifiers.command && i.key_pressed(egui::Key::Num3) {
                self.view = View::Schedule;
            }
        });
        // While files are dragged over the window, show where they will go.
        if ctx.input(|i| !i.raw.hovered_files.is_empty()) {
            let folder = self.lib.drop_folder_label();
            let screen = ctx.content_rect();
            let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("drop-overlay")));
            painter.rect_filled(screen, CornerRadius::ZERO, Color32::from_black_alpha(150));
            let r = egui::Rect::from_center_size(screen.center(), Vec2::new(520.0, 150.0));
            painter.rect_filled(r, CornerRadius::same(14), c_card());
            painter.rect_stroke(r, CornerRadius::same(14), Stroke::new(2.0_f32, c_accent()), egui::StrokeKind::Inside);
            painter.text(r.center() - Vec2::new(0.0, 18.0), egui::Align2::CENTER_CENTER, "Slepptu til að hlaða upp", egui::FontId::proportional(22.0), c_text());
            painter.text(
                r.center() + Vec2::new(0.0, 20.0),
                egui::Align2::CENTER_CENTER,
                format!("í möppuna {folder} – skrár með sama nafni eru yfirskrifaðar"),
                egui::FontId::proportional(14.0),
                c_muted(),
            );
        }
        // Files dropped on the window go to the content library.
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect());
        if !dropped.is_empty() {
            self.view = View::Content;
            self.upload_files(ctx, dropped);
        }
        // A presentation open for editing gets the whole middle, with its timeline at the bottom
        // (ReelNotes' Edit tab).
        let editing = self.view == View::Screens && self.lib.editing();
        // The open presentation's timeline undoes its own edits first (read before it draws).
        let (tl_undo, tl_redo) = if editing { self.lib.timeline_undo_state() } else { (false, false) };
        let central = egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(if editing { c_card() } else { c_bg() }).inner_margin(egui::Margin::same(if editing { 0 } else { 12 })))
            .show(ctx, |ui| {
                if editing {
                    self.presentation_editor(ctx, ui);
                    return;
                }
                if self.view != View::Screens {
                    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| self.library_view(ctx, ui));
                    return;
                }
                // Skjáir og kynningar: the screens, the presentation tiles beside them, and the
                // chosen screen's controls on the right.
                let total = ui.available_width();
                let list_w = 230.0_f32.min(total * 0.24);
                let detail_w = 400.0_f32.min(total * 0.38);
                let gap = 12.0 + ui.spacing().item_spacing.x;
                let tiles_w = (total - list_w - detail_w - 2.0 * gap).max(220.0);
                let h = ui.available_height();
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(list_w);
                        ui.set_height(h);
                        self.screen_list(ui, &mut actions);
                    });
                    ui.add_space(12.0);
                    ui.vertical(|ui| {
                        ui.set_width(tiles_w);
                        self.screen_tiles(ctx, ui);
                    });
                    ui.add_space(12.0);
                    ui.vertical(|ui| {
                        ui.set_width(detail_w);
                        egui::ScrollArea::vertical().id_salt("detail-col").max_height(h).auto_shrink([false, false]).show(ui, |ui| {
                            ui.set_width(detail_w - 12.0);
                            match self.selected {
                                Some(i) if i < self.players.len() => self.detail(ui, i, &mut actions),
                                _ => self.empty_compact(ui, &mut actions),
                            }
                        });
                    });
                });
            });
        // Files dragged from the Safn library onto Efni are uploaded into the open folder.
        if self.view == View::Content && egui::DragAndDrop::has_payload_of_type::<files::LocalFiles>(ctx) {
            let rect = central.response.rect;
            let over = ctx.pointer_latest_pos().is_some_and(|p| rect.contains(p));
            if over {
                let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("files-drop")));
                painter.rect_stroke(rect.shrink(4.0), CornerRadius::same(6), Stroke::new(2.0_f32, c_accent()), egui::StrokeKind::Inside);
                painter.text(
                    rect.center_bottom() - Vec2::new(0.0, 30.0),
                    egui::Align2::CENTER_CENTER,
                    format!("Slepptu til að hlaða upp í {}", self.lib.drop_folder_label()),
                    egui::FontId::proportional(15.0),
                    Color32::WHITE,
                );
            }
            if over && ctx.input(|i| i.pointer.any_released()) {
                if let Some(f) = egui::DragAndDrop::take_payload::<files::LocalFiles>(ctx) {
                    let list = f.0.clone();
                    self.upload_files(ctx, list);
                }
            }
        }
        files::drag_ghost(self, ctx);
        self.undo_keys(ctx, tl_undo, tl_redo);
        self.library_dialogs(ctx);
        self.dialogs(ctx, &mut actions);
        self.viewer_jobs_overlay(ctx);
        // A presentation being dragged (onto a screen or a schedule) follows the pointer.
        if let (Some(p), Some(pos)) = (egui::DragAndDrop::payload::<crate::library::Presentation>(ctx), ctx.pointer_latest_pos()) {
            ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
            egui::Area::new(egui::Id::new("pres-ghost")).order(egui::Order::Tooltip).fixed_pos(pos + Vec2::new(14.0, 10.0)).interactable(false).show(ctx, |ui| {
                egui::Frame::new().fill(c_card()).stroke(Stroke::new(1.0_f32, c_accent())).corner_radius(CornerRadius::same(8)).inner_margin(egui::Margin::same(8)).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(Vec2::splat(22.0), egui::Sense::hover());
                        explorer::paint_icon(ui.painter(), r, "Presentation");
                        ui.label(RichText::new(&p.name).color(c_text()));
                    });
                });
            });
        }
        // A screen being dragged onto a group follows the pointer.
        if let (Some(s), Some(pos)) = (egui::DragAndDrop::payload::<ScreenDrag>(ctx), ctx.pointer_latest_pos()) {
            if let Some(p) = self.players.get(s.0) {
                ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
                let name = p.title();
                egui::Area::new(egui::Id::new("screen-ghost")).order(egui::Order::Tooltip).fixed_pos(pos + Vec2::new(14.0, 10.0)).interactable(false).show(ctx, |ui| {
                    egui::Frame::new().fill(c_card()).stroke(Stroke::new(1.0_f32, c_accent())).corner_radius(CornerRadius::same(4)).inner_margin(egui::Margin::same(8)).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            screen_icon(ui, 22.0);
                            ui.label(RichText::new(&name).color(c_text()));
                        });
                    });
                });
            }
        }
        // A file being dragged from the library follows the pointer.
        if let Some(c) = egui::DragAndDrop::payload::<crate::library::ContentItem>(ctx) {
            if let Some(pos) = ctx.pointer_latest_pos() {
                ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
                let images = &mut self.images;
                egui::Area::new(egui::Id::new("drag-ghost"))
                    .order(egui::Order::Tooltip)
                    .fixed_pos(pos + Vec2::new(14.0, 10.0))
                    .interactable(false)
                    .show(ctx, |ui| {
                        egui::Frame::new()
                            .fill(c_card())
                            .stroke(Stroke::new(1.0_f32, c_accent()))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(egui::Margin::same(6))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    let (r, _) = ui.allocate_exact_size(Vec2::new(56.0, 36.0), egui::Sense::hover());
                                    explorer::paint_item(ui.painter(), r, &c, images, 128);
                                    ui.label(RichText::new(&c.name).color(c_text()));
                                });
                            });
                    });
            }
        }
        let session = self.session.clone();
        self.images.pump(ctx, &session);
        self.toasts(ctx);
        for a in actions {
            self.apply(ctx, a);
        }
        self.handle_screenshot(ctx);
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        egui::Rgba::from(c_bg()).to_array()
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        if self.screenshot.is_some() {
            return;
        }
        // Never keep a window size (see main.rs).
        storage.set_string("window", String::new());
        eframe::set_value(storage, "dark", &dark());
        if let Some(n) = &self.account.saved_network {
            eframe::set_value(storage, "bsn_network", n);
        }
        // Remember the sign-in only in sealed form (Windows user key); empty when signed out.
        let tokens = self.session.lock().ok().and_then(|g| g.clone());
        let sealed = tokens.as_ref().and_then(|t| crate::secret::seal(&t.refresh)).unwrap_or_default();
        eframe::set_value(storage, "bsn_login", &sealed);
        eframe::set_value(storage, "bsn_email", &tokens.map(|t| t.email).unwrap_or_default());
        let saved: Vec<Saved> = self.players.iter().filter(|p| !p.demo).map(|p| p.saved()).collect();
        eframe::set_value(storage, "players", &saved);
        eframe::set_value(storage, "show_files", &self.show_files);
        let pinned: Vec<String> = self.files.pinned.iter().map(|p| p.display().to_string()).collect();
        eframe::set_value(storage, "files_pinned", &pinned);
        eframe::set_value(storage, "files_tree_h", &self.files.tree_h);
    }
}

// ---------- network helpers run on worker threads ----------

/// Opens the sign-in window (this program started with `--bsn-login`) and waits for its answer.
fn run_login_window(url: &str) -> Msg {
    use std::io::BufRead;
    use std::process::{Command, Stdio};
    let exe = match std::env::current_exe() {
        Ok(e) => e,
        Err(e) => return Msg::LoginClosed(Some(format!("Gat ekki opnað innskráningu: {e}"))),
    };
    let mut cmd = Command::new(exe);
    cmd.arg("--bsn-login").arg(url).stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // no console window
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return Msg::LoginClosed(Some(format!("Gat ekki opnað innskráningu: {e}"))),
    };
    let mut result = Msg::LoginClosed(None);
    if let Some(out) = child.stdout.take() {
        for line in std::io::BufReader::new(out).lines().map_while(Result::ok) {
            if let Some(r) = line.strip_prefix("REDIRECT ") {
                result = Msg::LoginRedirect(r.trim().to_string());
                break;
            }
            if let Some(e) = line.strip_prefix("ERROR ") {
                result = Msg::LoginClosed(Some(format!(
                    "Innskráningarglugginn opnaðist ekki ({e}). Hann þarf Microsoft Edge WebView2, sem fylgir Windows 10 og 11."
                )));
                break;
            }
        }
    }
    let _ = child.wait();
    result
}

fn fetch_info(ip: &str, creds: &Credentials) -> Info {
    let mut info = Info { model: None, serial: None, firmware: None, name: None, description: None, presentation: None, uptime: None };
    // Players on other networks get their details from the BrightSign account instead.
    if !net::reachable(ip) {
        return info;
    }
    let s = |v: &Value, k: &str| {
        v.get(k).and_then(|x| match x {
            Value::String(s) => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        })
    };
    // Local Web Server (port 8080): fields from PopulateDeviceConfigurationJson.
    if let Ok(v) = net::lws_json(ip, "/v2/device/configuration", Some(creds)) {
        info.model = s(&v, "model");
        info.serial = s(&v, "serialNumber");
        info.firmware = s(&v, "firmwareVersion");
        info.name = s(&v, "unitName");
        info.description = s(&v, "unitDescription");
        info.presentation = s(&v, "activePresentation");
    } else if let Ok(xml) = net::lws_get(ip, "/GetID") {
        info.name = net::xml_field(&xml, "unitName");
        info.serial = net::xml_field(&xml, "serialNumber");
        info.firmware = net::xml_field(&xml, "firmwareVersion");
        info.description = net::xml_field(&xml, "unitDescription");
    }
    if let Ok(v) = net::lws_json(ip, "/v2/device/status", None) {
        if let Some(u) = v.get("uptime") {
            info.uptime = Some(match u {
                Value::Number(n) => format_uptime(n.as_f64().unwrap_or(0.0)),
                Value::String(s) => s.clone(),
                other => other.to_string(),
            });
        }
    }
    // DWS /v1/info as a fallback for model/serial/firmware.
    if info.model.is_none() || info.firmware.is_none() {
        if let Ok(v) = net::dws(ip, "GET", "/v1/info", creds, None, 6) {
            info.model = info.model.or_else(|| s(&v, "model"));
            info.serial = info.serial.or_else(|| s(&v, "serial"));
            info.firmware = info.firmware.or_else(|| s(&v, "FWVersion").or_else(|| s(&v, "fwVersion")));
        }
    }
    info
}

fn format_uptime(secs: f64) -> String {
    let s = secs as i64;
    let d = s / 86400;
    let h = (s % 86400) / 3600;
    let m = (s % 3600) / 60;
    if d > 0 {
        format!("{d} dagar, {h} klst")
    } else if h > 0 {
        format!("{h} klst, {m} mín")
    } else {
        format!("{m} mín")
    }
}

fn num(v: &Value, k: &str) -> Option<f32> {
    match v.get(k)? {
        Value::Number(n) => n.as_f64().map(|f| f as f32),
        Value::String(s) => s.trim().parse().ok(),
        Value::Object(o) => o.values().find_map(|x| x.as_f64()).map(|f| f as f32),
        _ => None,
    }
}

fn text(v: &Value, k: &str) -> String {
    match v.get(k) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Object(o)) => o.values().find_map(|x| x.as_str().map(String::from)).unwrap_or_default(),
        _ => String::new(),
    }
}

fn parse_display(v: &Value) -> Display {
    let power = text(v, "powerSetting");
    Display {
        power: if power.is_empty() { "on".into() } else { power },
        brightness: num(v, "brightness").unwrap_or(0.0),
        volume: num(v, "volume").unwrap_or(0.0),
        contrast: num(v, "contrast").unwrap_or(0.0),
        output: text(v, "videoOutput"),
        standby_secs: num(v, "idleStandbyTimeout").unwrap_or(0.0) as i64,
    }
}

fn take_snapshot(target: &Target) -> Result<(egui::ColorImage, String, Vec<u8>), String> {
    // The original waits up to 60 s for a screenshot (timeout: 6e4).
    let v = target.dws("POST", "/v1/snapshot", Some(&json!({ "shouldCaptureFullResolution": false })), 60)?;
    let data = v
        .get("remoteSnapshotThumbnail")
        .and_then(|x| x.as_str())
        .ok_or("Spilarinn sendi enga mynd.")?;
    let b64 = data.split_once("base64,").map(|(_, r)| r).unwrap_or(data);
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(b64.trim())
        .map_err(|_| "Myndin var á óþekktu formi.".to_string())?;
    let img = image::load_from_memory(&bytes).map_err(|_| "Gat ekki lesið myndina.".to_string())?.to_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    let color = egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw());
    let mut info = String::new();
    if let Some(ts) = v.get("timestamp").and_then(|x| x.as_str()) {
        info = format!("Tekin {ts}");
    }
    if let (Some(w), Some(h)) = (v.get("width"), v.get("height")) {
        info = format!("{info}  ({w}×{h})");
    }
    Ok((color, info.trim().to_string(), bytes))
}

fn demo_picture() -> egui::ColorImage {
    let (w, h) = (320usize, 180usize);
    let mut px = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            let t = x as f32 / w as f32;
            let s = y as f32 / h as f32;
            let mut c = Color32::from_rgb((30.0 + 40.0 * t) as u8, (90.0 + 80.0 * s) as u8, (200.0 - 60.0 * t) as u8);
            let in_box = x > 40 && x < 280 && y > 60 && y < 120;
            if in_box {
                c = Color32::from_rgb(245, 247, 252);
            }
            if in_box && y > 80 && y < 100 && x > 60 && x < 220 {
                c = Color32::from_rgb(37, 99, 235);
            }
            px.push(c);
        }
    }
    egui::ColorImage::new([w, h], px)
}

// ---------- widgets & style ----------

/// Uses the system's Segoe UI on Windows (clearer than the built-in font); falls back silently.
fn setup_fonts(ctx: &egui::Context) {
    let candidates = [
        r"C:\Windows\Fonts\segoeui.ttf",
        "/System/Library/Fonts/SFNS.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    ];
    for path in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            let mut fonts = egui::FontDefinitions::default();
            fonts.font_data.insert("system".into(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
            fonts.families.entry(egui::FontFamily::Proportional).or_default().insert(0, "system".into());
            ctx.set_fonts(fonts);
            return;
        }
    }
}

/// ReelNotes' look (ui.rs `style` and cutline/theme.rs `visuals`): egui's own font, flat dark
/// grey panels, small corner radii, a light grey accent.
fn setup_style(ctx: &egui::Context) {
    let _ = setup_fonts; // ReelNotes keeps egui's built-in font
    ctx.set_theme(egui::ThemePreference::Dark);
    let mut v = egui::Visuals::dark();
    v.panel_fill = c_card();
    v.window_fill = c_card();
    v.extreme_bg_color = Color32::from_rgb(0x0F, 0x10, 0x12);
    v.faint_bg_color = c_choice();
    v.override_text_color = Some(Color32::from_rgba_unmultiplied(255, 255, 255, 0xDE));
    v.selection.bg_fill = Color32::from_rgb(0x4E, 0x51, 0x57);
    v.selection.stroke = Stroke::new(1.0_f32, Color32::WHITE);
    v.hyperlink_color = c_accent();
    v.window_stroke = Stroke::new(1.0_f32, Color32::from_rgb(0x34, 0x34, 0x36));
    v.window_corner_radius = CornerRadius::same(8);
    let r = CornerRadius::same(4);
    v.widgets.noninteractive.bg_fill = c_card();
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, c_line());
    v.widgets.inactive.bg_fill = c_button();
    v.widgets.inactive.weak_bg_fill = c_button();
    v.widgets.inactive.corner_radius = r;
    v.widgets.hovered.bg_fill = Color32::from_rgb(0x3A, 0x3B, 0x3E);
    v.widgets.hovered.weak_bg_fill = Color32::from_rgb(0x3A, 0x3B, 0x3E);
    v.widgets.hovered.bg_stroke = Stroke::NONE;
    v.widgets.hovered.corner_radius = r;
    v.widgets.active.bg_fill = c_accent();
    v.widgets.active.weak_bg_fill = Color32::from_rgb(0x3A, 0x3B, 0x3E);
    v.widgets.active.corner_radius = r;
    v.widgets.open.corner_radius = r;
    v.slider_trailing_fill = true;
    ctx.set_visuals(v);
    ctx.options_mut(|o| o.input_options.max_double_click_delay = 0.5);
    ctx.style_mut(|s| {
        use egui::{FontFamily, FontId, TextStyle};
        s.text_styles = [
            (TextStyle::Heading, FontId::new(17.0, FontFamily::Proportional)),
            (TextStyle::Body, FontId::new(13.5, FontFamily::Proportional)),
            (TextStyle::Button, FontId::new(13.5, FontFamily::Proportional)),
            (TextStyle::Small, FontId::new(11.0, FontFamily::Proportional)),
            (TextStyle::Monospace, FontId::new(13.0, FontFamily::Monospace)),
        ]
        .into();
        s.spacing.item_spacing = egui::vec2(8.0, 6.0);
        s.spacing.button_padding = egui::vec2(10.0, 4.0);
        s.spacing.interact_size.y = 24.0;
        s.spacing.slider_width = 150.0;
    });
}

/// One document tab (ReelNotes ui.rs `doc_tab`, without the close cross): the open tab is
/// panel grey with a line along its top, the others dim until the pointer is over them.
fn doc_tab(ui: &mut egui::Ui, label: &str, tip: &str, on: bool) -> bool {
    const TAB_H: f32 = 28.0;
    const TAB_MAX_W: f32 = 260.0;
    let font = egui::FontId::proportional(12.5);
    let mut job = egui::text::LayoutJob::simple_singleline(label.to_string(), font, Color32::WHITE);
    job.wrap = egui::text::TextWrapping::truncate_at_width(TAB_MAX_W - 24.0);
    let g = ui.painter().layout_job(job);
    let (r, resp) = ui.allocate_exact_size(Vec2::new(g.size().x + 24.0, TAB_H), egui::Sense::click());
    let hot = resp.hovered();
    let p = ui.painter();
    if on {
        p.rect_filled(r, CornerRadius::ZERO, c_card());
        p.line_segment([r.left_top() + Vec2::new(0.0, 1.0), r.right_top() + Vec2::new(0.0, 1.0)], Stroke::new(2.0_f32, c_accent()));
    } else if hot {
        p.rect_filled(r, CornerRadius::ZERO, c_choice().linear_multiply(0.7));
    }
    let col = if on { Color32::WHITE } else if hot { Color32::from_gray(210) } else { c_muted() };
    p.galley_with_override_text_color(egui::pos2(r.left() + 12.0, r.center().y - g.size().y / 2.0), g, col);
    resp.on_hover_text(tip).clicked()
}

/// A section: ReelNotes' panel grey with a faint line around it.
fn card() -> egui::Frame {
    egui::Frame::new()
        .fill(c_card())
        .stroke(Stroke::new(1.0_f32, c_line()))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(egui::Margin::same(12))
}

fn section_title(ui: &mut egui::Ui, title: &str, hint: &str) {
    ui.label(RichText::new(title).size(15.0).strong().color(c_text()));
    ui.label(RichText::new(hint).size(12.0).color(c_muted()));
}

/// The main button: ReelNotes' light grey accent with dark text.
fn primary_btn(text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text.to_string()).color(c_on_accent()).strong())
        .fill(c_accent())
        .corner_radius(CornerRadius::same(4))
        .min_size(Vec2::new(0.0, 28.0))
}

fn secondary_btn(text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text.to_string()).color(c_text()))
        .fill(c_button())
        .corner_radius(CornerRadius::same(4))
        .min_size(Vec2::new(0.0, 28.0))
}

fn danger_btn(text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text.to_string()).color(Color32::WHITE).strong())
        .fill(Color32::from_rgb(0xC6, 0x3B, 0x34))
        .corner_radius(CornerRadius::same(4))
        .min_size(Vec2::new(0.0, 28.0))
}

fn dark_btn(text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text.to_string()).color(Color32::WHITE))
        .fill(c_button())
        .corner_radius(CornerRadius::same(4))
}

fn choice_btn(text: &str, on: bool) -> egui::Button<'static> {
    let (fg, bg) = if on { (c_on_accent(), c_accent()) } else { (c_text(), c_button()) };
    egui::Button::new(RichText::new(if on { format!("✔  {text}") } else { text.to_string() }).color(fg).strong())
        .fill(bg)
        .corner_radius(CornerRadius::same(4))
}

fn big_toggle(text: &str, on: bool, fg: Color32, soft: Color32) -> egui::Button<'static> {
    let (col, bg, st) = if on { (Color32::WHITE, fg, fg) } else { (fg, soft, soft) };
    egui::Button::new(RichText::new(if on { format!("●  {text}") } else { format!("○  {text}") }).size(15.5).strong().color(col))
        .fill(bg)
        .stroke(Stroke::new(1.5_f32, st))
        .corner_radius(CornerRadius::same(10))
}

/// A labelled 0–100 slider; returns the new value when the person lets go.
fn level_slider(ui: &mut egui::Ui, level: Level, value: &mut f32, enabled: bool) -> Option<f32> {
    let mut out = None;
    ui.add_enabled_ui(enabled, |ui| {
        ui.horizontal(|ui| {
            let icon = match level {
                Level::Brightness => "💡",
                Level::Volume => "🔊",
                Level::Contrast => "◐",
            };
            ui.add_sized([140.0, 28.0], egui::Label::new(RichText::new(format!("{icon}  {}", level.label())).color(c_text())));
            let w = (ui.available_width() - 64.0).max(100.0);
            ui.spacing_mut().slider_width = w;
            let r = ui.add(egui::Slider::new(value, 0.0..=100.0).show_value(false).step_by(1.0));
            ui.label(RichText::new(format!("{}%", *value as i64)).strong().color(c_text()));
            if r.drag_stopped() || (r.changed() && !r.dragged()) {
                out = Some(*value);
            }
        });
    });
    out
}

fn status_pill(ui: &mut egui::Ui, p: &Player) {
    let (text, fg, bg) = if p.demo {
        ("Sýnidæmi", c_accent_text(), c_accent_soft())
    } else {
        match p.online {
            Some(true) if p.cloud() => ("Tengdur í gegnum BSN.cloud", c_green(), c_green_soft()),
            Some(true) => ("Tengdur", c_green(), c_green_soft()),
            Some(false) => ("Næst ekki", c_red(), c_red_soft()),
            None => ("Athuga…", c_muted(), c_neutral_soft()),
        }
    };
    egui::Frame::new()
        .fill(bg)
        .corner_radius(CornerRadius::same(20))
        .inner_margin(egui::Margin::symmetric(10, 3))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(13.0).strong().color(fg));
        });
}

/// Sort key for names in Icelandic alphabetical order (á after a, ð after d, þ æ ö last...).
fn sort_key(name: &str) -> Vec<u32> {
    const ORDER: &str = "aábcdðeéfghiíjklmnoópqrstuúvwxyýzþæö";
    name.trim()
        .to_lowercase()
        .chars()
        .map(|c| match ORDER.chars().position(|o| o == c) {
            Some(k) => 1000 + k as u32,
            None if c.is_ascii_digit() => 100 + c as u32,
            None => 2000 + c as u32,
        })
        .collect()
}

fn player_row(ui: &mut egui::Ui, p: &Player, selected: bool) -> egui::Response {
    // A row like the files in ReelNotes' library: flat, the chosen one darker (HIGHLIGHT).
    let fill = if selected { Color32::from_rgb(0x08, 0x09, 0x0B) } else { Color32::TRANSPARENT };
    let stroke = if selected { Stroke::new(1.0_f32, Color32::from_rgb(0x34, 0x34, 0x36)) } else { Stroke::NONE };
    let resp = egui::Frame::new()
        .fill(fill)
        .stroke(stroke)
        .corner_radius(CornerRadius::same(4))
        .inner_margin(egui::Margin::symmetric(8, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let dot = if p.demo {
                    c_accent()
                } else {
                    match p.online {
                        Some(true) => c_green(),
                        Some(false) => c_red(),
                        None => Color32::from_gray(110),
                    }
                };
                let (r, _) = ui.allocate_exact_size(Vec2::splat(10.0), egui::Sense::hover());
                ui.painter().circle_filled(r.center(), 4.5, dot);
                ui.vertical(|ui| {
                    ui.label(RichText::new(p.title()).color(Color32::WHITE));
                    let power = match p.display.as_ref().map(|d| d.power.as_str()) {
                        Some("standby") => "Í biðstöðu",
                        Some(_) => "Kveikt",
                        None => "",
                    };
                    let sub = if p.demo {
                        format!("{power}  ·  Prufuskjár")
                    } else {
                        let place = if p.cloud() || p.ip.starts_with("bsn:") { "BSN.cloud".to_string() } else { p.ip.clone() };
                        if power.is_empty() { place } else { format!("{power}  ·  {place}") }
                    };
                    ui.label(RichText::new(sub).size(11.5).color(c_muted()));
                });
            });
        })
        .response;
    // Click to choose it; drag it onto a screen group's tile to move it into that group.
    let resp = resp.interact(egui::Sense::click_and_drag());
    if resp.hovered() && !selected {
        ui.painter().rect_filled(resp.rect, CornerRadius::same(4), Color32::from_white_alpha(8));
    }
    resp
}

fn step(ui: &mut egui::Ui, n: &str, title: &str, text: &str) {
    egui::Frame::new()
        .fill(c_step())
        .stroke(Stroke::new(1.0_f32, c_border()))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(egui::Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(172.0);
            ui.vertical(|ui| {
                ui.set_width(172.0);
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(26.0), egui::Sense::hover());
                    ui.painter().circle_filled(r.center(), 13.0, c_accent_soft());
                    ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, n, egui::FontId::proportional(14.0), c_accent_text());
                    ui.label(RichText::new(title).strong().color(c_text()));
                });
                ui.add(egui::Label::new(RichText::new(text).size(13.0).color(c_muted())).wrap());
            });
        });
}

fn screen_icon(ui: &mut egui::Ui, size: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(size, size), egui::Sense::hover());
    let p = ui.painter();
    p.circle_filled(rect.center(), size / 2.0, c_accent_soft());
    let w = size * 0.52;
    let h = w * 0.62;
    let screen = egui::Rect::from_center_size(rect.center() - Vec2::new(0.0, size * 0.04), Vec2::new(w, h));
    p.rect_filled(screen, CornerRadius::same((size * 0.05) as u8), c_accent());
    p.rect_filled(screen.shrink(size * 0.04), CornerRadius::same(2), Color32::from_rgb(120, 165, 250));
    let base_y = screen.bottom() + size * 0.07;
    p.line_segment([egui::pos2(rect.center().x, screen.bottom()), egui::pos2(rect.center().x, base_y)], Stroke::new(size * 0.04, c_accent()));
    p.line_segment(
        [egui::pos2(rect.center().x - w * 0.25, base_y), egui::pos2(rect.center().x + w * 0.25, base_y)],
        Stroke::new(size * 0.045, c_accent()),
    );
}

#[allow(dead_code)]
fn logo(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(40.0), egui::Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(10), c_accent());
    let inner = egui::Rect::from_center_size(rect.center() - Vec2::new(0.0, 2.0), Vec2::new(24.0, 15.0));
    p.rect_stroke(inner, CornerRadius::same(2), Stroke::new(2.0_f32, Color32::WHITE), egui::StrokeKind::Middle);
    p.line_segment(
        [egui::pos2(rect.center().x - 6.0, inner.bottom() + 5.0), egui::pos2(rect.center().x + 6.0, inner.bottom() + 5.0)],
        Stroke::new(2.0_f32, Color32::WHITE),
    );
}

fn modal(ctx: &egui::Context, id: &str, add: impl FnOnce(&mut egui::Ui)) {
    let screen = ctx.content_rect();
    egui::Area::new(egui::Id::new(("shade", id)))
        .order(egui::Order::Middle)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            ui.painter().rect_filled(screen, CornerRadius::ZERO, Color32::from_black_alpha(110));
            ui.allocate_rect(screen, egui::Sense::click());
        });
    egui::Window::new(id)
        .title_bar(false)
        .resizable(false)
        .collapsible(false)
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .frame(card().inner_margin(egui::Margin::same(24)))
        .show(ctx, add);
}

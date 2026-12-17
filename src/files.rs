//! "Safn": ReelNotes' library (browser.rs, library.rs `list_dir`, drives.rs) as a file browser
//! for this computer, child of app.rs. Back / forward / up and an address field, the folder
//! path as breadcrumbs, favourites, a folder tree, search, and the files as a list with
//! thumbnails or as a details table (Name, Modified, Type, Size). Files are dragged from here
//! into the content library (uploaded to BSN.cloud) or onto a presentation's timeline.

use super::*;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// ReelNotes' folder yellow (browser.rs FOLDER_YELLOW).
const FOLDER_YELLOW: Color32 = Color32::from_rgb(0xE8, 0xB6, 0x4C);
/// "This PC": the list of drives.
const COMPUTER: &str = "::computer";
const ROW_H: f32 = 52.0;
const DROW_H: f32 = 24.0;

/// Files dragged out of the library.
#[derive(Clone)]
pub(super) struct LocalFiles(pub(super) Vec<PathBuf>);

#[derive(Clone)]
pub(super) struct Entry {
    path: PathBuf,
    name: String,
    is_dir: bool,
    size: u64,
    modified: Option<SystemTime>,
}

type Listing = Result<Vec<Entry>, String>;

pub(super) struct FileBrowser {
    dir: PathBuf,
    back: Vec<PathBuf>,
    fwd: Vec<PathBuf>,
    address: String,
    address_error: Option<String>,
    filter: String,
    show_tree: bool,
    details: bool,
    all_files: bool,
    expanded: HashSet<PathBuf>,
    selected: Vec<PathBuf>,
    /// Sort column (0 name, 1 modified, 2 type, 3 size) and whether it's descending.
    sort: (u8, bool),
    pub(super) pinned: Vec<PathBuf>,
    /// Height of the folder tree; the line under it is dragged to change it.
    pub(super) tree_h: f32,
    /// The home folder (the house button and the top of the tree).
    home: PathBuf,
    cache: Arc<Mutex<HashMap<PathBuf, Listing>>>,
    pending: Arc<Mutex<HashSet<PathBuf>>>,
    /// `--files-dir`: the sample folder's parent, shown as `C:\BrightIdea` (screenshots never
    /// show where on this computer the sample folder really is, e.g. the user's name).
    mask: Option<PathBuf>,
}

/// How a masked sample folder's parent is shown.
const MASK_SHOWN: &str = "C:\\BrightIdea";

impl FileBrowser {
    /// A library whose home folder is `home` (`--files-dir`, for screenshots of sample folders).
    pub(super) fn at(home: PathBuf) -> FileBrowser {
        let mask = home.parent().map(Path::to_path_buf);
        let mut f = FileBrowser { expanded: [home.clone()].into_iter().collect(), dir: home.clone(), home: home.clone(), mask, ..FileBrowser::default() };
        f.address = f.shown(&home);
        f
    }

    /// A path as shown in the address field (the sample folder's real place is hidden).
    fn shown(&self, p: &Path) -> String {
        if let Some(rest) = self.mask.as_ref().and_then(|m| p.strip_prefix(m).ok()) {
            return Path::new(MASK_SHOWN).join(rest).display().to_string();
        }
        p.display().to_string()
    }
}

impl Default for FileBrowser {
    fn default() -> Self {
        let dir = home_dir();
        let home = dir.clone();
        FileBrowser {
            address: dir.display().to_string(),
            expanded: [dir.clone()].into_iter().collect(),
            dir,
            back: Vec::new(),
            fwd: Vec::new(),
            address_error: None,
            filter: String::new(),
            show_tree: true,
            details: false,
            all_files: false,
            selected: Vec::new(),
            sort: (0, false),
            pinned: Vec::new(),
            tree_h: 170.0,
            home,
            cache: Arc::default(),
            pending: Arc::default(),
            mask: None,
        }
    }
}

/// Where the library opens: the Pictures folder, else the home folder.
fn home_dir() -> PathBuf {
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("C:\\"));
    for name in ["Pictures", "Myndir"] {
        let p = home.join(name);
        if p.is_dir() {
            return p;
        }
    }
    home
}

fn computer() -> PathBuf {
    PathBuf::from(COMPUTER)
}

fn is_computer(p: &Path) -> bool {
    p.as_os_str() == COMPUTER
}

/// The drives of this computer ("Þessi tölva").
fn drives() -> Vec<Entry> {
    let mut out = Vec::new();
    if cfg!(windows) {
        for c in b'A'..=b'Z' {
            let p = PathBuf::from(format!("{}:\\", c as char));
            if std::fs::metadata(&p).is_ok() {
                out.push(Entry { name: format!("Diskur ({}:)", c as char), path: p, is_dir: true, size: 0, modified: None });
            }
        }
    } else {
        out.push(Entry { name: "/".into(), path: PathBuf::from("/"), is_dir: true, size: 0, modified: None });
    }
    out
}

/// One folder's contents, folders first, without hidden and system files (library.rs `list_dir`).
fn read_folder(dir: &Path) -> Listing {
    if is_computer(dir) {
        return Ok(drives());
    }
    let rd = std::fs::read_dir(dir).map_err(|e| format!("Gat ekki opnað möppuna: {e}"))?;
    let mut out = Vec::new();
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || name.starts_with('$') || ["desktop.ini", "thumbs.db"].contains(&name.to_lowercase().as_str()) {
            continue;
        }
        let Ok(md) = e.metadata() else { continue };
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            // hidden (2) or system (4)
            if md.file_attributes() & 0x6 != 0 {
                continue;
            }
        }
        out.push(Entry { path: e.path(), name, is_dir: md.is_dir(), size: if md.is_dir() { 0 } else { md.len() }, modified: md.modified().ok() });
    }
    out.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| natural_key(&a.name).cmp(&natural_key(&b.name))));
    Ok(out)
}

/// Sort key that puts "Mynd 2" before "Mynd 10" (library.rs `natural_key`).
fn natural_key(s: &str) -> Vec<(u8, u64, String)> {
    let mut out = Vec::new();
    let mut num = String::new();
    let mut txt = String::new();
    for ch in s.to_lowercase().chars() {
        if ch.is_ascii_digit() {
            if !txt.is_empty() {
                out.push((1, 0, std::mem::take(&mut txt)));
            }
            num.push(ch);
        } else {
            if !num.is_empty() {
                out.push((0, num.parse().unwrap_or(u64::MAX), std::mem::take(&mut num)));
            }
            txt.push(ch);
        }
    }
    if !num.is_empty() {
        out.push((0, num.parse().unwrap_or(u64::MAX), num));
    }
    if !txt.is_empty() {
        out.push((1, 0, txt));
    }
    out
}

/// "Image", "Video", "Audio" or "" from the file name.
pub(super) fn media_of(p: &Path) -> &'static str {
    match crate::library::media_type(&p.to_string_lossy()) {
        "Image" => "Image",
        "Video" => "Video",
        "Audio" => "Audio",
        _ => "",
    }
}

fn type_label(e: &Entry) -> String {
    if e.is_dir {
        return if is_computer(&e.path) || e.path.parent().is_none() { "Drif".into() } else { "Skráamappa".into() };
    }
    match media_of(&e.path) {
        "Image" => "Mynd".into(),
        "Video" => "Myndband".into(),
        "Audio" => "Hljóð".into(),
        _ => e.path.extension().map(|x| format!("{}-skrá", x.to_string_lossy().to_uppercase())).unwrap_or_else(|| "Skrá".into()),
    }
}

fn fmt_time(t: Option<SystemTime>) -> String {
    t.map(|t| chrono::DateTime::<chrono::Local>::from(t).format("%d.%m.%Y %H:%M").to_string()).unwrap_or_default()
}

/// A folder's name in the path ("Diskur (C:)" for a drive, "Þessi tölva" for the drives).
fn crumb_label(p: &Path) -> String {
    if is_computer(p) {
        return "Þessi tölva".into();
    }
    match p.file_name() {
        Some(n) => n.to_string_lossy().to_string(),
        None => {
            let s = p.display().to_string();
            let s = s.trim_end_matches(['\\', '/']).to_string();
            if s.len() == 2 && s.ends_with(':') {
                format!("Diskur ({s})")
            } else if s.is_empty() {
                "/".into()
            } else {
                s
            }
        }
    }
}

/// Folder icon as in Explorer (browser.rs `draw_folder`).
fn draw_folder(p: &egui::Painter, r: egui::Rect) {
    let tab = egui::Rect::from_min_size(r.min, Vec2::new(r.width() * 0.45, r.height() * 0.3));
    p.rect_filled(tab, CornerRadius::same(2), FOLDER_YELLOW.linear_multiply(0.8));
    let body = egui::Rect::from_min_max(egui::pos2(r.left(), r.top() + r.height() * 0.18), r.max);
    p.rect_filled(body, CornerRadius::same(3), FOLDER_YELLOW);
    p.line_segment(
        [egui::pos2(body.left() + 1.0, body.top() + 3.0), egui::pos2(body.right() - 1.0, body.top() + 3.0)],
        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 70)),
    );
}

/// A drive (or "This PC") icon (browser.rs `draw_place`).
fn draw_drive(p: &egui::Painter, r: egui::Rect, computer: bool) {
    if computer {
        let screen = egui::Rect::from_min_max(r.min, egui::pos2(r.right(), r.bottom() - r.height() * 0.28));
        p.rect_filled(screen, CornerRadius::same(2), Color32::from_rgb(0x5A, 0xA9, 0xE6));
        p.rect_filled(screen.shrink(1.5), CornerRadius::same(1), Color32::from_rgb(0x1E, 0x4F, 0x7A));
        let foot = egui::Rect::from_center_size(egui::pos2(r.center().x, r.bottom() - r.height() * 0.12), Vec2::new(r.width() * 0.5, r.height() * 0.12));
        p.rect_filled(foot, CornerRadius::same(1), Color32::from_gray(170));
        return;
    }
    let body = egui::Rect::from_min_max(egui::pos2(r.left(), r.top() + r.height() * 0.25), r.max);
    p.rect_filled(body, CornerRadius::same(2), Color32::from_gray(185));
    p.rect_filled(egui::Rect::from_min_size(egui::pos2(body.left() + 2.0, body.center().y - 1.0), Vec2::new(body.width() - 4.0, 2.0)), CornerRadius::ZERO, Color32::from_gray(110));
    p.circle_filled(egui::pos2(body.right() - 3.0, body.bottom() - 3.0), 1.5, c_green());
}

#[derive(Clone, Copy, PartialEq)]
enum Icon {
    Back,
    Forward,
    Up,
    Home,
    Pin(bool),
    Refresh,
    Tree(bool),
    External,
}

/// A small button with an icon drawn with lines (browser.rs `icon_button`).
fn icon_button(ui: &mut egui::Ui, icon: Icon, enabled: bool, tip: &str) -> bool {
    let sense = if enabled { egui::Sense::click() } else { egui::Sense::hover() };
    let (r, resp) = ui.allocate_exact_size(Vec2::new(24.0, 24.0), sense);
    let hovered = enabled && resp.hovered();
    let p = ui.painter();
    if hovered {
        p.rect_filled(r, CornerRadius::same(4), Color32::from_rgb(0x34, 0x34, 0x36));
    }
    let c = if !enabled { Color32::from_gray(80) } else if hovered { Color32::WHITE } else { Color32::from_gray(200) };
    let l = Stroke::new(1.7_f32, c);
    let k = r.center();
    let at = |x: f32, y: f32| egui::pos2(k.x + x, k.y + y);
    match icon {
        Icon::Back => {
            p.line_segment([at(5.0, 0.0), at(-5.0, 0.0)], l);
            p.line_segment([at(-5.0, 0.0), at(-1.0, -4.0)], l);
            p.line_segment([at(-5.0, 0.0), at(-1.0, 4.0)], l);
        }
        Icon::Forward => {
            p.line_segment([at(-5.0, 0.0), at(5.0, 0.0)], l);
            p.line_segment([at(5.0, 0.0), at(1.0, -4.0)], l);
            p.line_segment([at(5.0, 0.0), at(1.0, 4.0)], l);
        }
        Icon::Up => {
            p.line_segment([at(0.0, 5.0), at(0.0, -5.0)], l);
            p.line_segment([at(0.0, -5.0), at(-4.0, -1.0)], l);
            p.line_segment([at(0.0, -5.0), at(4.0, -1.0)], l);
        }
        Icon::Home => {
            p.add(egui::Shape::line(vec![at(-6.0, -0.5), at(0.0, -6.0), at(6.0, -0.5)], l));
            p.add(egui::Shape::line(vec![at(-4.5, -1.5), at(-4.5, 5.5), at(4.5, 5.5), at(4.5, -1.5)], l));
        }
        Icon::Pin(on) => {
            let pts: Vec<egui::Pos2> = (0..10)
                .map(|i| {
                    let a = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::PI / 5.0;
                    let rr = if i % 2 == 0 { 7.0 } else { 3.0 };
                    at(a.cos() * rr, a.sin() * rr + 0.5)
                })
                .collect();
            if on {
                let mid = at(0.0, 0.5);
                for i in 0..10 {
                    p.add(egui::Shape::convex_polygon(vec![mid, pts[i], pts[(i + 1) % 10]], c_orange(), Stroke::NONE));
                }
            } else {
                p.add(egui::Shape::closed_line(pts, l));
            }
        }
        Icon::Tree(on) => {
            let c2 = if on { c_accent() } else { c };
            let l2 = Stroke::new(1.5_f32, c2);
            p.line_segment([at(-5.0, -4.0), at(-5.0, 5.0)], l2);
            p.rect_filled(egui::Rect::from_center_size(at(-3.0, -5.0), Vec2::new(7.0, 4.0)), CornerRadius::same(1), c2);
            for y in [0.0_f32, 5.0] {
                p.line_segment([at(-5.0, y), at(-1.0, y)], l2);
                p.rect_filled(egui::Rect::from_center_size(at(3.0, y), Vec2::new(6.0, 4.0)), CornerRadius::same(1), c2);
            }
        }
        Icon::External => {
            p.rect_stroke(egui::Rect::from_center_size(at(-1.0, 1.0), Vec2::splat(9.0)), CornerRadius::same(1), l, egui::StrokeKind::Middle);
            p.line_segment([at(0.0, 0.0), at(6.0, -6.0)], l);
            p.line_segment([at(6.0, -6.0), at(2.0, -6.0)], l);
            p.line_segment([at(6.0, -6.0), at(6.0, -2.0)], l);
        }
        Icon::Refresh => {
            let pts: Vec<egui::Pos2> = (0..=20)
                .map(|i| {
                    let a = 0.6 + i as f32 / 20.0 * 4.9;
                    at(a.cos() * 5.5, a.sin() * 5.5)
                })
                .collect();
            let end = *pts.last().unwrap();
            p.add(egui::Shape::line(pts, l));
            p.line_segment([end, end + Vec2::new(-0.5, -4.0)], l);
            p.line_segment([end, end + Vec2::new(3.8, -0.8)], l);
        }
    }
    resp.on_hover_text(tip).clicked()
}

enum Act {
    Navigate(PathBuf),
    Back,
    Forward,
    Up,
    GoInput,
    Refresh,
    TogglePin(PathBuf),
    Reveal(PathBuf),
    Open(PathBuf),
    Preview(PathBuf),
    Upload(Vec<PathBuf>),
    Select(PathBuf, bool, bool),
    /// As a ReelNotes plugin: open the file in ReelNotes / show it in ReelNotes' library.
    OpenInHost(PathBuf),
    RevealInHost(PathBuf),
}

impl FileBrowser {
    /// The listing of `dir` (read in the background; None while it's being read).
    fn listing(&self, ctx: &egui::Context, dir: &Path) -> Option<Listing> {
        if let Some(l) = self.cache.lock().ok().and_then(|c| c.get(dir).cloned()) {
            return Some(l);
        }
        let mut pending = self.pending.lock().ok()?;
        if pending.insert(dir.to_path_buf()) {
            let (cache, pend, d, c) = (self.cache.clone(), self.pending.clone(), dir.to_path_buf(), ctx.clone());
            thread::spawn(move || {
                let l = read_folder(&d);
                if let Ok(mut m) = cache.lock() {
                    m.insert(d.clone(), l);
                }
                if let Ok(mut p) = pend.lock() {
                    p.remove(&d);
                }
                c.request_repaint();
            });
        }
        None
    }

    fn refresh(&mut self) {
        if let Ok(mut c) = self.cache.lock() {
            c.clear();
        }
    }

    /// Opens this folder (e.g. the folder open in ReelNotes' library).
    pub(super) fn go_to(&mut self, dir: PathBuf) {
        self.navigate(dir, true);
    }

    fn navigate(&mut self, dir: PathBuf, remember: bool) {
        if dir == self.dir {
            return;
        }
        if remember {
            self.back.push(self.dir.clone());
            self.fwd.clear();
        }
        self.dir = dir;
        self.address = if is_computer(&self.dir) { "Þessi tölva".into() } else { self.shown(&self.dir) };
        self.address_error = None;
        self.selected.clear();
        // The tree opens down to the folder.
        let mut a = self.dir.clone();
        while let Some(p) = a.parent().map(Path::to_path_buf) {
            self.expanded.insert(p.clone());
            a = p;
        }
        self.expanded.insert(self.dir.clone());
    }

    fn up_of(&self) -> Option<PathBuf> {
        if is_computer(&self.dir) {
            None
        } else {
            Some(self.dir.parent().map(Path::to_path_buf).unwrap_or_else(computer))
        }
    }

    /// The files dragged when `grabbed` is picked up: the whole selection when it's part of it.
    fn drag_set(&self, grabbed: &Path) -> Vec<PathBuf> {
        if self.selected.iter().any(|s| s == grabbed) && self.selected.len() > 1 {
            self.selected.iter().filter(|p| p.is_file()).cloned().collect()
        } else {
            vec![grabbed.to_path_buf()]
        }
    }
}

impl App {
    /// The library panel on the left (browser.rs `ui_library`).
    pub(super) fn files_panel(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        let mut acts: Vec<Act> = Vec::new();
        // ræst úr ReelNotes: skrár má opna í ReelNotes og sýna í safni þess
        let in_reelnotes = true;
        let fb = &mut self.files;
        let cur = fb.dir.clone();
        let at_computer = is_computer(&cur);
        let pinned_now = fb.pinned.iter().any(|p| *p == cur);

        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.heading(RichText::new("Safn").size(17.0));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if icon_button(ui, Icon::Refresh, true, "Endurnýja") {
                    acts.push(Act::Refresh);
                }
                let tip = if fb.show_tree { "Fela möpputré" } else { "Sýna möpputré" };
                if icon_button(ui, Icon::Tree(fb.show_tree), true, tip) {
                    fb.show_tree = !fb.show_tree;
                }
                if ui.small_button("Mappa…").on_hover_text("Velja möppu").clicked() {
                    if let Some(d) = rfd::FileDialog::new().set_directory(&cur).pick_folder() {
                        acts.push(Act::Navigate(d));
                    }
                }
                if !at_computer && icon_button(ui, Icon::External, true, "Opna möppuna í Explorer") {
                    acts.push(Act::Reveal(cur.clone()));
                }
            });
        });

        // Back / forward / up and the address field, as in Explorer.
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            if icon_button(ui, Icon::Back, !fb.back.is_empty(), "Til baka  (Alt+←)") {
                acts.push(Act::Back);
            }
            if icon_button(ui, Icon::Forward, !fb.fwd.is_empty(), "Áfram  (Alt+→)") {
                acts.push(Act::Forward);
            }
            if icon_button(ui, Icon::Up, fb.up_of().is_some(), "Upp um möppu  (Alt+↑)") {
                acts.push(Act::Up);
            }
            ui.add_space(3.0);
            let resp = ui
                .add(egui::TextEdit::singleline(&mut fb.address).id_salt("files-address").hint_text("Límdu slóð hér…").desired_width((ui.available_width() - 24.0 - 2.0 - 12.0).max(60.0)))
                .on_hover_text("Límdu slóð á möppu og ýttu á Enter");
            if resp.lost_focus() {
                if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    acts.push(Act::GoInput);
                } else {
                    fb.address = if at_computer { "Þessi tölva".into() } else { fb.shown(&cur) };
                }
            }
            let tip = if pinned_now { "Fjarlægja úr flýtileiðum" } else { "Bæta möppunni í flýtileiðir" };
            if icon_button(ui, Icon::Pin(pinned_now), !at_computer, tip) {
                acts.push(Act::TogglePin(cur.clone()));
            }
        });
        if let Some(e) = &fb.address_error {
            ui.label(RichText::new(e).small().color(c_red()));
        }

        // Breadcrumbs: click a folder to go there.
        let mut chain: Vec<PathBuf> = if at_computer { vec![] } else { cur.ancestors().map(Path::to_path_buf).filter(|a| !a.as_os_str().is_empty()).collect() };
        // sample folder (screenshots): the chain stops at its parent, shown as "BrightIdea"
        let mask = fb.mask.clone();
        if let Some(m) = &mask {
            if cur.starts_with(m) {
                chain.retain(|a| a.starts_with(m));
            }
        }
        chain.push(computer());
        chain.reverse();
        let crumb_label = |p: &Path| if mask.as_deref() == Some(p) { "BrightIdea".to_string() } else { crumb_label(p) };
        let home = fb.home.clone();
        let split = chain.len().saturating_sub(3);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(1.0, 2.0);
            if icon_button(ui, Icon::Home, true, &format!("Heimamappa: {}", home.display())) {
                acts.push(Act::Navigate(home.clone()));
            }
            if split > 0 {
                ui.menu_button(RichText::new("…").color(c_muted()), |ui| {
                    for c in chain[..split].iter().rev() {
                        if ui.button(crumb_label(c)).clicked() {
                            acts.push(Act::Navigate(c.clone()));
                            ui.close_menu();
                        }
                    }
                });
            }
            for (i, c) in chain.iter().enumerate().skip(split) {
                ui.label(RichText::new("›").color(c_muted()));
                let last = i + 1 == chain.len();
                let txt = RichText::new(crumb_label(c)).small();
                let txt = if last { txt.strong().color(Color32::WHITE) } else { txt.color(Color32::from_gray(190)) };
                if ui.add(egui::Button::new(txt).frame(false)).on_hover_text(c.display().to_string()).clicked() && !last {
                    acts.push(Act::Navigate(c.clone()));
                }
            }
        });

        // Favourites (pinned folders).
        if !fb.pinned.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
                for pf in fb.pinned.clone() {
                    let here = pf == cur;
                    let b = egui::Button::new(RichText::new(format!("★ {}", crumb_label(&pf))).small().color(if here { Color32::WHITE } else { c_orange() }))
                        .fill(if here { Color32::from_rgb(0x08, 0x09, 0x0B) } else { c_choice() })
                        .corner_radius(CornerRadius::same(9));
                    let r = ui.add(b).on_hover_text(pf.display().to_string());
                    if r.clicked() {
                        acts.push(Act::Navigate(pf.clone()));
                    }
                    r.context_menu(|ui| {
                        if ui.button("Fjarlægja úr flýtileiðum").clicked() {
                            acts.push(Act::TogglePin(pf.clone()));
                            ui.close_menu();
                        }
                    });
                }
            });
        }

        // Folder tree, as on the left in Explorer.
        if fb.show_tree {
            ui.add_space(2.0);
            // The tree keeps its height (dragged with the line under it), so the file list
            // below doesn't jump when folders open.
            let max_tree = (ui.available_height() - 160.0).max(60.0);
            fb.tree_h = fb.tree_h.clamp(60.0, max_tree);
            let tree_h = fb.tree_h;
            egui::Frame::new().fill(c_step()).corner_radius(CornerRadius::same(4)).inner_margin(egui::Margin::symmetric(4, 4)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                egui::ScrollArea::vertical().id_salt("files-tree").min_scrolled_height(tree_h).max_height(tree_h).auto_shrink([false, false]).show(ui, |ui| {
                    let mut rows: Vec<(PathBuf, usize)> = Vec::new();
                    fn walk(fb: &FileBrowser, ctx: &egui::Context, p: &Path, depth: usize, rows: &mut Vec<(PathBuf, usize)>) {
                        rows.push((p.to_path_buf(), depth));
                        if rows.len() > 400 || !fb.expanded.contains(p) {
                            return;
                        }
                        if let Some(Ok(list)) = fb.listing(ctx, p) {
                            for e in list.iter().filter(|e| e.is_dir) {
                                walk(fb, ctx, &e.path, depth + 1, rows);
                            }
                        }
                    }
                    walk(fb, ctx, &home, 0, &mut rows);
                    walk(fb, ctx, &computer(), 0, &mut rows);
                    for (p, depth) in rows {
                        let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 22.0), egui::Sense::click());
                        let here = p == cur;
                        if here {
                            ui.painter().rect_filled(r, CornerRadius::same(3), Color32::from_rgb(0x08, 0x09, 0x0B));
                        } else if resp.hovered() {
                            ui.painter().rect_filled(r, CornerRadius::same(3), Color32::from_white_alpha(10));
                        }
                        let x = r.left() + 4.0 + depth as f32 * 14.0;
                        let open = fb.expanded.contains(&p);
                        let arrow = egui::Rect::from_center_size(egui::pos2(x + 5.0, r.center().y), Vec2::splat(12.0));
                        let ac = Color32::from_gray(150);
                        if open {
                            ui.painter().add(egui::Shape::convex_polygon(vec![arrow.left_top() + Vec2::new(2.0, 3.0), arrow.right_top() + Vec2::new(-2.0, 3.0), egui::pos2(arrow.center().x, arrow.bottom() - 3.0)], ac, Stroke::NONE));
                        } else {
                            ui.painter().add(egui::Shape::convex_polygon(vec![arrow.left_top() + Vec2::new(3.0, 2.0), egui::pos2(arrow.right() - 3.0, arrow.center().y), arrow.left_bottom() + Vec2::new(3.0, -2.0)], ac, Stroke::NONE));
                        }
                        let icon = egui::Rect::from_min_size(egui::pos2(x + 13.0, r.center().y - 7.0), Vec2::new(17.0, 13.0));
                        if is_computer(&p) || p.parent().is_none() {
                            draw_drive(ui.painter(), icon, is_computer(&p));
                        } else {
                            draw_folder(ui.painter(), icon);
                        }
                        ui.painter().text(egui::pos2(icon.right() + 6.0, r.center().y), egui::Align2::LEFT_CENTER, crumb_label(&p), egui::FontId::proportional(13.0), if here { Color32::WHITE } else { c_text() });
                        if resp.clicked() {
                            let on_arrow = resp.interact_pointer_pos().is_some_and(|q| q.x < arrow.right() + 2.0);
                            if on_arrow {
                                if open {
                                    fb.expanded.remove(&p);
                                } else {
                                    fb.expanded.insert(p.clone());
                                }
                            } else {
                                fb.expanded.insert(p.clone());
                                acts.push(Act::Navigate(p.clone()));
                            }
                        }
                    }
                });
            });
            // The line between the tree and the files: drag it up or down (like ReelNotes'
            // splitter under the tree).
            let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 10.0), egui::Sense::drag());
            let hot = resp.hovered() || resp.dragged();
            if hot {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
            }
            let col = if hot { c_accent() } else { Color32::from_gray(80) };
            ui.painter().line_segment([egui::pos2(r.center().x - 18.0, r.center().y), egui::pos2(r.center().x + 18.0, r.center().y)], Stroke::new(if hot { 2.0_f32 } else { 1.5 }, col));
            if hot {
                ui.painter().line_segment([egui::pos2(r.left(), r.center().y), egui::pos2(r.right(), r.center().y)], Stroke::new(1.0_f32, col.linear_multiply(0.4)));
            }
            if resp.dragged() {
                fb.tree_h = (fb.tree_h + resp.drag_delta().y).clamp(60.0, max_tree);
            }
            if resp.double_clicked() {
                fb.tree_h = 170.0;
            }
            let _ = resp.on_hover_text("Dragðu til að stækka eða minnka möpputréð (tvísmelltu fyrir sjálfgefna hæð)");
        }

        ui.add_space(4.0);
        ui.add(egui::TextEdit::singleline(&mut fb.filter).hint_text("🔍 Leita…").desired_width(f32::INFINITY)).on_hover_text("Leitar í opnu möppunni");
        // What is shown (media or all files) and how (list or details table).
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let small = |s: &str| RichText::new(s.to_string()).size(12.0);
            if ui.selectable_label(!fb.all_files, small("Margmiðlun")).on_hover_text("Aðeins myndir, myndbönd og hljóð").clicked() {
                fb.all_files = false;
            }
            if ui.selectable_label(fb.all_files, small("Allar skrár")).on_hover_text("Allar skrár í möppunni, eins og í Explorer").clicked() {
                fb.all_files = true;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.selectable_label(fb.details, small("Nánar")).on_hover_text("Tafla með nafni, dagsetningu, tegund og stærð. Smelltu á dálkheiti til að raða.").clicked() {
                    fb.details = true;
                }
                if ui.selectable_label(!fb.details, small("Listi")).on_hover_text("Smámyndir").clicked() {
                    fb.details = false;
                }
            });
        });
        ui.add_space(2.0);

        // The files.
        let listing = fb.listing(ctx, &cur);
        let f = fb.filter.to_lowercase();
        let mut rows: Vec<Entry> = match &listing {
            Some(Ok(l)) => l.iter().filter(|e| (e.is_dir || fb.all_files || !media_of(&e.path).is_empty()) && (f.is_empty() || e.name.to_lowercase().contains(&f))).cloned().collect(),
            _ => Vec::new(),
        };
        if fb.details {
            let (key, desc) = fb.sort;
            rows.sort_by(|a, b| {
                let o = match key {
                    1 => a.modified.cmp(&b.modified),
                    2 => type_label(a).cmp(&type_label(b)),
                    3 => a.size.cmp(&b.size),
                    _ => natural_key(&a.name).cmp(&natural_key(&b.name)),
                };
                b.is_dir.cmp(&a.is_dir).then(if desc { o.reverse() } else { o })
            });
            // Column headings (browser.rs `details_header`).
            let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 22.0), egui::Sense::hover());
            let cols = cols(r.left(), r.width());
            for (k, (name, x, w)) in [("Nafn", cols[0].0, cols[0].1), ("Breytt", cols[1].0, cols[1].1), ("Tegund", cols[2].0, cols[2].1), ("Stærð", cols[3].0, cols[3].1)].into_iter().enumerate() {
                if w < 10.0 {
                    continue;
                }
                let cr = egui::Rect::from_min_size(egui::pos2(x, r.top()), Vec2::new(w, r.height()));
                let resp = ui.interact(cr, ui.id().with(("files-col", k)), egui::Sense::click());
                let on = fb.sort.0 == k as u8;
                let label = if on { format!("{name} {}", if fb.sort.1 { "▼" } else { "▲" }) } else { name.to_string() };
                ui.painter().text(egui::pos2(cr.left() + 4.0, cr.center().y), egui::Align2::LEFT_CENTER, label, egui::FontId::proportional(12.0), if resp.hovered() { Color32::WHITE } else { c_muted() });
                if resp.clicked() {
                    fb.sort = if on { (k as u8, !fb.sort.1) } else { (k as u8, false) };
                }
            }
            ui.painter().line_segment([r.left_bottom(), r.right_bottom()], Stroke::new(1.0_f32, c_line()));
        }
        let images = &mut self.images;
        egui::ScrollArea::vertical().id_salt("files-list").auto_shrink([false, false]).show(ui, |ui| {
            match &listing {
                None => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(RichText::new("Les möppuna…").color(c_muted()));
                    });
                }
                Some(Err(e)) => {
                    ui.label(RichText::new(e).color(c_red()));
                }
                Some(Ok(_)) if rows.is_empty() => {
                    ui.label(RichText::new(if f.is_empty() { "Engar myndir eða myndbönd í þessari möppu." } else { "Ekkert passar við leitina." }).color(c_muted()));
                }
                _ => {}
            }
            for e in &rows {
                let selected = fb.selected.iter().any(|s| *s == e.path);
                let h = if fb.details { DROW_H } else { ROW_H };
                let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), h), egui::Sense::click_and_drag());
                let p = ui.painter();
                if selected {
                    p.rect_filled(r, CornerRadius::same(4), Color32::from_rgb(0x08, 0x09, 0x0B));
                } else if resp.hovered() {
                    p.rect_filled(r, CornerRadius::same(4), Color32::from_white_alpha(8));
                }
                let media = media_of(&e.path);
                if fb.details {
                    let cols = cols(r.left(), r.width());
                    let icon = egui::Rect::from_min_size(egui::pos2(cols[0].0 + 4.0, r.center().y - 7.0), Vec2::new(17.0, 13.0));
                    if e.is_dir {
                        if is_computer(&cur) { draw_drive(p, icon, false) } else { draw_folder(p, icon) }
                    } else {
                        explorer::paint_icon(p, icon.expand(2.0), if media.is_empty() { "Other" } else { media });
                    }
                    cell(p, cols[0].0 + 26.0, cols[0].1 - 28.0, r.center().y, &e.name, c_text());
                    cell(p, cols[1].0 + 4.0, cols[1].1 - 6.0, r.center().y, &fmt_time(e.modified), c_muted());
                    cell(p, cols[2].0 + 4.0, cols[2].1 - 6.0, r.center().y, &type_label(e), c_muted());
                    if !e.is_dir {
                        cell(p, cols[3].0 + 4.0, cols[3].1 - 6.0, r.center().y, &library_ui::size_text(e.size), c_muted());
                    }
                } else {
                    let thumb = egui::Rect::from_min_size(egui::pos2(r.left() + 4.0, r.top() + 5.0), Vec2::new(74.0, h - 10.0));
                    if e.is_dir {
                        let icon = egui::Rect::from_center_size(thumb.center(), Vec2::new(34.0, 26.0));
                        if is_computer(&cur) { draw_drive(p, icon, false) } else { draw_folder(p, icon) }
                    } else if media == "Image" {
                        p.rect_filled(thumb, CornerRadius::same(2), Color32::from_rgb(0x0B, 0x0C, 0x0E));
                        match images.get(&format!("file:{}", e.path.display()), 160) {
                            Some(t) => {
                                images::paint_fit(p, thumb, &t);
                            }
                            None => explorer::paint_icon(p, egui::Rect::from_center_size(thumb.center(), Vec2::splat(24.0)), "Image"),
                        }
                    } else {
                        p.rect_filled(thumb, CornerRadius::same(2), Color32::from_rgb(0x0B, 0x0C, 0x0E));
                        explorer::paint_icon(p, egui::Rect::from_center_size(thumb.center(), Vec2::splat(24.0)), if media.is_empty() { "Other" } else { media });
                    }
                    let x = thumb.right() + 8.0;
                    let w = r.right() - x - 4.0;
                    cell(p, x, w, r.top() + 16.0, &e.name, Color32::WHITE);
                    let sub = if e.is_dir { type_label(e) } else { format!("{}   {}", type_label(e), library_ui::size_text(e.size)) };
                    cell(p, x, w, r.top() + 35.0, &sub, c_muted());
                }
                let resp = resp.on_hover_text(e.path.display().to_string());
                if resp.double_clicked() {
                    acts.push(if e.is_dir { Act::Navigate(e.path.clone()) } else { Act::Open(e.path.clone()) });
                } else if resp.clicked() {
                    let m = ui.input(|i| i.modifiers);
                    acts.push(Act::Select(e.path.clone(), m.command, m.shift));
                }
                if resp.drag_started() && !e.is_dir {
                    egui::DragAndDrop::set_payload(ui.ctx(), LocalFiles(fb.drag_set(&e.path)));
                }
                resp.context_menu(|ui| {
                    if e.is_dir {
                        if ui.button("Opna").clicked() {
                            acts.push(Act::Navigate(e.path.clone()));
                            ui.close_menu();
                        }
                    } else {
                        if !media.is_empty() && ui.button("Forskoða").clicked() {
                            acts.push(Act::Preview(e.path.clone()));
                            ui.close_menu();
                        }
                        if ui.button("Hlaða upp í Efni").clicked() {
                            acts.push(Act::Upload(fb.drag_set(&e.path)));
                            ui.close_menu();
                        }
                        if in_reelnotes && !media.is_empty() && ui.button("Opna í ReelNotes").clicked() {
                            acts.push(Act::OpenInHost(e.path.clone()));
                            ui.close_menu();
                        }
                    }
                    if in_reelnotes && ui.button("Sýna í safni ReelNotes").clicked() {
                        acts.push(Act::RevealInHost(e.path.clone()));
                        ui.close_menu();
                    }
                    if ui.button("Sýna í Explorer").clicked() {
                        acts.push(Act::Reveal(e.path.clone()));
                        ui.close_menu();
                    }
                    if ui.button("Afrita slóð").clicked() {
                        ui.ctx().copy_text(e.path.display().to_string());
                        ui.close_menu();
                    }
                });
            }
        });
        if ui.input(|i| i.modifiers.alt && i.key_pressed(egui::Key::ArrowLeft)) {
            acts.push(Act::Back);
        }
        if ui.input(|i| i.modifiers.alt && i.key_pressed(egui::Key::ArrowRight)) {
            acts.push(Act::Forward);
        }
        if ui.input(|i| i.modifiers.alt && i.key_pressed(egui::Key::ArrowUp)) {
            acts.push(Act::Up);
        }

        for a in acts {
            let fb = &mut self.files;
            match a {
                Act::Navigate(d) => fb.navigate(d, true),
                Act::Back => {
                    if let Some(d) = fb.back.pop() {
                        fb.fwd.push(fb.dir.clone());
                        fb.navigate(d, false);
                    }
                }
                Act::Forward => {
                    if let Some(d) = fb.fwd.pop() {
                        fb.back.push(fb.dir.clone());
                        fb.navigate(d, false);
                    }
                }
                Act::Up => {
                    if let Some(u) = fb.up_of() {
                        fb.navigate(u, true);
                    }
                }
                Act::GoInput => {
                    let text = fb.address.trim().trim_matches('"').to_string();
                    let p = PathBuf::from(&text);
                    if text.eq_ignore_ascii_case("Þessi tölva") || text.eq_ignore_ascii_case("This PC") {
                        fb.navigate(computer(), true);
                    } else if p.is_dir() {
                        fb.navigate(p, true);
                    } else if p.is_file() {
                        if let Some(parent) = p.parent() {
                            fb.navigate(parent.to_path_buf(), true);
                            fb.selected = vec![p.clone()];
                        }
                    } else {
                        fb.address_error = Some(format!("Fann ekki „{text}“."));
                    }
                }
                Act::Refresh => fb.refresh(),
                Act::TogglePin(d) => {
                    if let Some(i) = fb.pinned.iter().position(|x| *x == d) {
                        fb.pinned.remove(i);
                    } else {
                        fb.pinned.push(d);
                    }
                }
                Act::Reveal(p) => {
                    #[cfg(windows)]
                    {
                        let arg = if p.is_dir() { p.display().to_string() } else { format!("/select,{}", p.display()) };
                        let _ = std::process::Command::new("explorer").arg(arg).spawn();
                    }
                    #[cfg(not(windows))]
                    {
                        let _ = std::process::Command::new("open").arg(&p).spawn();
                    }
                }
                Act::Open(p) | Act::Preview(p) => {
                    let media = media_of(&p);
                    if media.is_empty() {
                        #[cfg(windows)]
                        {
                            let _ = std::process::Command::new("explorer").arg(&p).spawn();
                        }
                    } else {
                        let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                        let item = ViewItem { name: name.clone(), kind: media.to_string(), secs: None, source: Source::File(p.clone()) };
                        self.open_viewer(ctx, name, vec![item]);
                    }
                }
                Act::Upload(files) => {
                    self.view = View::Content;
                    self.upload_files(ctx, files);
                }
                Act::OpenInHost(p) => self.outbox.push(Out::Open(p)),
                Act::RevealInHost(p) => self.outbox.push(Out::Reveal(p)),
                Act::Select(p, ctrl, shift) => {
                    if ctrl {
                        if let Some(i) = fb.selected.iter().position(|x| *x == p) {
                            fb.selected.remove(i);
                        } else {
                            fb.selected.push(p);
                        }
                    } else if shift && !fb.selected.is_empty() {
                        // everything between the last chosen file and this one
                        let all: Vec<PathBuf> = rows.iter().map(|e| e.path.clone()).collect();
                        let a = all.iter().position(|x| Some(x) == fb.selected.last());
                        let b = all.iter().position(|x| *x == p);
                        if let (Some(a), Some(b)) = (a, b) {
                            let (lo, hi) = (a.min(b), a.max(b));
                            fb.selected = all[lo..=hi].to_vec();
                        }
                    } else {
                        fb.selected = vec![p];
                    }
                }
            }
        }
    }
}

/// A free name for a copy in `dir`: "name.jpg", else "name - afrit.jpg", "name - afrit 2.jpg"…
/// (never overwrites, as ReelNotes pastes files).
fn free_name(dir: &Path, name: &str) -> PathBuf {
    let first = dir.join(name);
    if !first.exists() {
        return first;
    }
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")),
        _ => (name.to_string(), String::new()),
    };
    for k in 1..1000 {
        let n = if k == 1 { format!("{stem} - afrit{ext}") } else { format!("{stem} - afrit {k}{ext}") };
        let p = dir.join(n);
        if !p.exists() {
            return p;
        }
    }
    dir.join(format!("{stem} - afrit {}{ext}", std::process::id()))
}

impl FileBrowser {
    /// Reads the folders again (after a file was added or taken away).
    pub(super) fn refresh_listing(&mut self) {
        self.refresh();
    }
}

impl App {
    /// A file from the content library dropped on Safn: copied into the folder open there
    /// (downloaded through the preview cache; an existing file is never replaced).
    pub(super) fn copy_to_computer(&mut self, ctx: &egui::Context, c: crate::library::ContentItem) {
        let dir = self.files.dir.clone();
        self.copy_to_dir(ctx, c, dir);
    }

    /// The same, into a given folder.
    pub(super) fn copy_to_dir(&mut self, ctx: &egui::Context, c: crate::library::ContentItem, dir: PathBuf) {
        if c.is_folder {
            self.toast("Möppur úr efnissafninu er ekki hægt að afrita í heilu lagi; dragðu skrárnar.", ToastKind::Error);
            return;
        }
        if is_computer(&dir) {
            self.toast("Opnaðu möppu í Safni fyrst; skráin fer þangað.", ToastKind::Error);
            return;
        }
        if c.file_url.is_empty() {
            self.toast(format!("„{}“ hefur enga niðurhalsslóð í BSN.cloud.", c.name), ToastKind::Error);
            return;
        }
        let token = self.session.lock().ok().and_then(|g| g.as_ref().map(|t| t.access.clone()));
        self.toast(format!("Afrita „{}“ í {}…", c.name, crumb_label(&dir)), ToastKind::Info);
        let record = !self.replaying;
        self.spawn(ctx, move || {
            let result = crate::library::cache_file(&c.file_url, &c.name, token.as_deref(), &|_, _| {}).and_then(|cached| {
                let dest = free_name(&dir, &c.name);
                std::fs::copy(&cached, &dest).map_err(|e| format!("Gat ekki vistað í {}: {e}", dir.display()))?;
                Ok(dest)
            });
            Msg::LocalCopied(result, record.then_some((c, dir)))
        });
    }

    /// The copy arrived (or failed); `undo` is what it came from (to undo it with).
    pub(super) fn on_local_copied(&mut self, result: Result<PathBuf, String>, from: Option<(crate::library::ContentItem, PathBuf)>) {
        match result {
            Ok(p) => {
                self.files.refresh();
                let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                if let Some((item, dir)) = from {
                    self.record(format!("„{name}“ afrituð á tölvuna"), vec![undo::Op::DeleteLocal(p.clone())], Some(vec![undo::Op::CopyLocal { item, dir }]));
                }
                self.files.selected = vec![p];
                self.toast(format!("„{name}“ var afrituð á tölvuna"), ToastKind::Ok);
            }
            Err(e) => self.toast(format!("Afritun mistókst: {e}"), ToastKind::Error),
        }
    }
}

/// Column positions of the details table: (left, width) for Name, Modified, Type, Size.
fn cols(left: f32, width: f32) -> [(f32, f32); 4] {
    let size_w = 64.0_f32.min(width * 0.18);
    let type_w = if width > 360.0 { 90.0 } else { 0.0 };
    let date_w = if width > 300.0 { 110.0 } else { 0.0 };
    let name_w = (width - size_w - type_w - date_w).max(60.0);
    [(left, name_w), (left + name_w, date_w), (left + name_w + date_w, type_w), (left + name_w + date_w + type_w, size_w)]
}

/// One line of text cut to `w` (browser.rs `cell_text`).
fn cell(p: &egui::Painter, x: f32, w: f32, y: f32, text: &str, col: Color32) {
    if w < 8.0 {
        return;
    }
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_string(), egui::FontId::proportional(13.0), col);
    job.wrap = egui::text::TextWrapping::truncate_at_width(w);
    let g = p.layout_job(job);
    p.galley(egui::pos2(x, y - g.size().y / 2.0), g, col);
}

/// The ghost that follows the pointer while files from the library are dragged.
pub(super) fn drag_ghost(app: &mut App, ctx: &egui::Context) {
    let Some(files) = egui::DragAndDrop::payload::<LocalFiles>(ctx) else { return };
    let Some(pos) = ctx.pointer_latest_pos() else { return };
    ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
    let first = files.0.first().cloned().unwrap_or_default();
    let label = if files.0.len() > 1 { format!("{} skrár", files.0.len()) } else { first.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default() };
    let images = &mut app.images;
    egui::Area::new(egui::Id::new("files-ghost")).order(egui::Order::Tooltip).fixed_pos(pos + Vec2::new(14.0, 10.0)).interactable(false).show(ctx, |ui| {
        egui::Frame::new().fill(c_card()).stroke(Stroke::new(1.0_f32, c_accent())).corner_radius(CornerRadius::same(4)).inner_margin(egui::Margin::same(6)).show(ui, |ui| {
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::new(48.0, 30.0), egui::Sense::hover());
                match (media_of(&first), images.get(&format!("file:{}", first.display()), 160)) {
                    ("Image", Some(t)) => {
                        images::paint_fit(ui.painter(), r, &t);
                    }
                    (m, _) => explorer::paint_icon(ui.painter(), r.shrink(4.0), if m.is_empty() { "Other" } else { m }),
                }
                ui.label(RichText::new(label).color(c_text()));
            });
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_order_and_labels() {
        let mut v = vec!["Mynd 10.jpg", "Mynd 2.jpg", "mynd 1.jpg"];
        v.sort_by_key(|s| natural_key(s));
        assert_eq!(v, vec!["mynd 1.jpg", "Mynd 2.jpg", "Mynd 10.jpg"]);
        assert_eq!(crumb_label(&computer()), "Þessi tölva");
        assert_eq!(media_of(Path::new("a/b.PNG")), "Image");
        assert_eq!(media_of(Path::new("a/b.mp4")), "Video");
    }

    #[test]
    fn copies_never_overwrite() {
        let dir = std::env::temp_dir().join(format!("skj-free-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        assert_eq!(free_name(&dir, "a.jpg"), dir.join("a.jpg"));
        std::fs::write(dir.join("a.jpg"), b"x").unwrap();
        assert_eq!(free_name(&dir, "a.jpg"), dir.join("a - afrit.jpg"));
        std::fs::write(dir.join("a - afrit.jpg"), b"x").unwrap();
        assert_eq!(free_name(&dir, "a.jpg"), dir.join("a - afrit 2.jpg"));
        let _ = std::fs::remove_file(dir.join("a.jpg"));
        let _ = std::fs::remove_file(dir.join("a - afrit.jpg"));
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn lists_a_folder_with_folders_first() {
        let dir = std::env::temp_dir().join(format!("skj-files-{}", std::process::id()));
        let _ = std::fs::create_dir_all(dir.join("Undirmappa"));
        std::fs::write(dir.join("b.jpg"), b"x").unwrap();
        std::fs::write(dir.join("a.txt"), b"x").unwrap();
        let l = read_folder(&dir).unwrap();
        assert!(l[0].is_dir);
        assert_eq!(l.len(), 3);
        let _ = std::fs::remove_file(dir.join("b.jpg"));
        let _ = std::fs::remove_file(dir.join("a.txt"));
        let _ = std::fs::remove_dir(dir.join("Undirmappa"));
        let _ = std::fs::remove_dir(&dir);
    }
}

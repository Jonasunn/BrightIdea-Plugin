//! A presentation on a timeline, like ReelNotes' Edit tab (cutline/timeline.rs): a toolbar
//! (undo, redo, remove; fit, zoom), a ruler, one track with the presentation's items as clips
//! with their pictures, and a playhead. Drag a clip to move it, drag its right edge to change
//! how long a picture shows, drop a file from the content library (or from Safn, uploaded
//! first) between clips to add it or on a clip to put it in its place. Above the timeline:
//! the content library, the player and the details of the chosen item (ReelNotes' Media,
//! Player and Details panes). Child of library_ui.rs.

use super::*;
use library::SlideSpec;

const HEADER_W: f32 = 96.0;
const RULER_H: f32 = 26.0;
const ROW_H: f32 = 62.0;
const EDGE: f32 = 7.0;
const SCROLLBAR_H: f32 = 12.0;
/// How wide a video is drawn when its length isn't known (it plays to its end).
const VIDEO_GUESS: f64 = 10.0;
const DEFAULT_SECS: u32 = 10;

// ReelNotes' editor colours (cutline/theme.rs).
const PANEL_DARK: Color32 = Color32::from_rgb(0x17, 0x18, 0x1B);
const TRACK_IMAGE: Color32 = Color32::from_rgb(0x36, 0x39, 0x40);
const TRACK_VIDEO: Color32 = Color32::from_rgb(0x2E, 0x52, 0x97);
const TEXT_FAINT: Color32 = Color32::from_rgb(0x7A, 0x7B, 0x80);
const CARD_HOVER: Color32 = Color32::from_rgb(0x34, 0x34, 0x36);
const LINE: Color32 = Color32::from_rgba_premultiplied(0x14, 0x14, 0x14, 0x14);

/// One item on the timeline.
#[derive(Clone)]
pub(super) struct Slide {
    /// Its media state in the autoplay file (None: added here).
    pub(super) state: Option<String>,
    pub(super) item: ContentItem,
    /// "Image", "Video" or "Audio".
    pub(super) kind: String,
    /// Seconds on the timeline (pictures: how long it shows).
    pub(super) secs: f64,
    /// Shows for `secs` (a picture) rather than to its end (a video).
    pub(super) timed: bool,
}

/// Two items are the same when they show the same file the same way (thumbnail addresses
/// filled in later don't count as a change).
impl PartialEq for Slide {
    fn eq(&self, o: &Slide) -> bool {
        self.state == o.state && self.item.id == o.item.id && self.item.name == o.item.name && self.kind == o.kind && self.timed == o.timed && (self.secs - o.secs).abs() < 0.01
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Drag {
    None,
    Scrub,
    Move { idx: usize, grab: f64 },
    Trim { idx: usize },
}

pub(super) struct Timeline {
    pub(super) clips: Vec<Slide>,
    orig: Vec<Slide>,
    pub(super) selected: Option<usize>,
    playhead: f64,
    playing: bool,
    last_tick: Option<Instant>,
    /// Pixels per second.
    zoom: f32,
    min_zoom: f32,
    scroll_x: f32,
    drag: Drag,
    undo: Vec<Vec<Slide>>,
    redo: Vec<Vec<Slide>>,
    /// Files from Safn being uploaded: (file name, place on the timeline, seconds).
    pending: Vec<(String, usize, u32)>,
}

impl Default for Timeline {
    fn default() -> Self {
        Timeline {
            clips: Vec::new(),
            orig: Vec::new(),
            selected: None,
            playhead: 0.0,
            playing: false,
            last_tick: None,
            // 0 = the whole presentation fits (raised to the fitting zoom when drawn)
            zoom: 0.0,
            min_zoom: 4.0,
            scroll_x: 0.0,
            drag: Drag::None,
            undo: Vec::new(),
            redo: Vec::new(),
            pending: Vec::new(),
        }
    }
}

impl Timeline {
    /// A video that plays to its end gets its real length on the timeline once it is known
    /// (it was a guess until the file was fetched). Not a change to save: the saved copy gets it too.
    pub(super) fn set_video_length(&mut self, idx: usize, secs: f64) {
        let Some(c) = self.clips.get_mut(idx) else { return };
        if c.timed || c.kind != "Video" || secs <= 0.0 || (c.secs - secs).abs() < 0.05 {
            return;
        }
        c.secs = secs;
        let (state, id) = (c.state.clone(), c.item.id.clone());
        for o in self.orig.iter_mut().filter(|o| o.state == state && o.item.id == id && !o.timed) {
            o.secs = secs;
        }
    }

    /// A fresh timeline that keeps the zoom of an earlier one (opening again after saving).
    pub(super) fn keep_view(old: &Timeline) -> Timeline {
        Timeline { zoom: old.zoom, scroll_x: old.scroll_x, ..Timeline::default() }
    }

    /// The presentation's main loop as clips (library::play_sequence).
    pub(super) fn load(&mut self, d: &PresentationDetail, content: &[ContentItem]) {
        self.clips = d
            .sequence
            .iter()
            .map(|it| {
                let f = d.files.iter().find(|f| f.name == it.file).cloned().unwrap_or(PresFile {
                    url: String::new(),
                    id: String::new(),
                    name: it.file.clone(),
                    kind: "Media".into(),
                    media: it.kind.clone(),
                    size: 0,
                    hash: String::new(),
                });
                let mut item = item_for_file(&f, content);
                if item.media.is_empty() {
                    item.media = it.kind.clone();
                }
                Slide {
                    state: Some(it.state.clone()),
                    item,
                    kind: it.kind.clone(),
                    secs: it.secs.map(|s| s as f64).unwrap_or(VIDEO_GUESS),
                    timed: it.secs.is_some(),
                }
            })
            .collect();
        self.orig = self.clips.clone();
        self.undo.clear();
        self.redo.clear();
        self.selected = None;
        self.playhead = 0.0;
        self.playing = false;
    }

    pub(super) fn dirty(&self) -> bool {
        self.clips != self.orig
    }

    fn duration(&self) -> f64 {
        self.clips.iter().map(|c| c.secs).sum()
    }

    fn start_of(&self, i: usize) -> f64 {
        self.clips.iter().take(i).map(|c| c.secs).sum()
    }

    fn index_at(&self, t: f64) -> Option<usize> {
        let mut s = 0.0;
        for (i, c) in self.clips.iter().enumerate() {
            if t >= s && t < s + c.secs {
                return Some(i);
            }
            s += c.secs;
        }
        None
    }

    /// Where an item dropped at time `t` goes: before the first clip whose middle is after it.
    fn insert_index(&self, t: f64) -> usize {
        let mut s = 0.0;
        for (i, c) in self.clips.iter().enumerate() {
            if t < s + c.secs / 2.0 {
                return i;
            }
            s += c.secs;
        }
        self.clips.len()
    }

    fn checkpoint(&mut self) {
        self.undo.push(self.clips.clone());
        // as far back as the editing goes
        if self.undo.len() > 5000 {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    pub(super) fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub(super) fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    fn do_undo(&mut self, redo: bool) {
        let (from, to) = if redo { (&mut self.redo, &mut self.undo) } else { (&mut self.undo, &mut self.redo) };
        if let Some(prev) = from.pop() {
            to.push(std::mem::replace(&mut self.clips, prev));
            self.selected = self.selected.filter(|&i| i < self.clips.len());
        }
    }

    /// A picture's display time: the chosen picture's, else the first picture's, else 10 s.
    fn default_secs(&self) -> u32 {
        self.selected
            .and_then(|i| self.clips.get(i))
            .filter(|c| c.timed)
            .or_else(|| self.clips.iter().find(|c| c.timed))
            .map(|c| c.secs.round() as u32)
            .unwrap_or(DEFAULT_SECS)
    }

    fn insert(&mut self, at: usize, c: ContentItem, secs: u32) {
        let kind = if c.media.is_empty() { library::media_type(&c.name).to_string() } else { c.media.clone() };
        let timed = kind == "Image";
        let at = at.min(self.clips.len());
        self.clips.insert(at, Slide { state: None, item: c, kind, secs: if timed { secs.max(1) as f64 } else { VIDEO_GUESS }, timed });
        self.selected = Some(at);
    }

    /// Puts another file in an item's place (same kind of file).
    pub(super) fn replace(&mut self, k: usize, c: ContentItem) {
        if self.clips.get(k).is_some_and(|s| s.item.id != c.id || s.item.name != c.name) {
            self.checkpoint();
            self.clips[k].item = c;
        }
    }

    fn remove(&mut self, k: usize) {
        if k < self.clips.len() {
            self.checkpoint();
            self.clips.remove(k);
            self.selected = if self.clips.is_empty() { None } else { Some(k.min(self.clips.len() - 1)) };
        }
    }

    /// Files from Safn that have arrived in the content library go onto the timeline.
    pub(super) fn resolve_pending(&mut self, content: &[ContentItem]) {
        if self.pending.is_empty() {
            return;
        }
        let mut keep = Vec::new();
        let pending = std::mem::take(&mut self.pending);
        let mut added = 0;
        for (name, at, secs) in pending {
            match content.iter().filter(|c| !c.is_folder && c.name == name).max_by(|a, b| a.uploaded.cmp(&b.uploaded)) {
                Some(c) => {
                    if added == 0 {
                        self.checkpoint();
                    }
                    self.insert(at + added, c.clone(), secs);
                    added += 1;
                }
                None => keep.push((name, at, secs)),
            }
        }
        self.pending = keep;
    }

    /// The timeline for saving (library::save_timeline).
    pub(super) fn specs(&self) -> Vec<SlideSpec> {
        self.clips.iter().map(|c| SlideSpec { state: c.state.clone(), file: c.item.clone(), secs: if c.timed { Some(c.secs.round().max(1.0) as u32) } else { None } }).collect()
    }

    /// What will change, in words, for the "save and publish" question.
    pub(super) fn changes(&self) -> Vec<String> {
        let mut out = Vec::new();
        for o in &self.orig {
            if !self.clips.iter().any(|c| c.state == o.state) {
                out.push(crate::tf!("− {} er tekin út", "− {} is taken out", o.item.name));
            }
        }
        for c in &self.clips {
            match self.orig.iter().find(|o| o.state.is_some() && o.state == c.state) {
                None => out.push(crate::tf!("+ {} bætist við ({})", "+ {} is added ({})", c.item.name, if c.timed { crate::tf!("{} sek", "{} s", c.secs.round()) } else { crate::i18n::t("spilast til enda", "plays to the end").into() })),
                Some(o) => {
                    if o.item.name != c.item.name {
                        out.push(format!("{} → {}", o.item.name, c.item.name));
                    }
                    if c.timed && (o.secs - c.secs).abs() > 0.4 {
                        out.push(crate::tf!("{}: sést í {} sek (var {})", "{}: shown for {} s (was {})", c.item.name, c.secs.round(), o.secs.round()));
                    }
                }
            }
        }
        let kept_orig: Vec<&Option<String>> = self.orig.iter().map(|o| &o.state).filter(|s| self.clips.iter().any(|c| c.state == **s)).collect();
        let kept_now: Vec<&Option<String>> = self.clips.iter().map(|c| &c.state).filter(|s| s.is_some() && self.orig.iter().any(|o| o.state == **s)).collect();
        if kept_orig != kept_now {
            out.push(crate::i18n::t("Röðinni er breytt", "The order is changed").into());
        }
        if out.is_empty() {
            out.push(crate::i18n::t("Engar breytingar", "No changes").into());
        }
        out
    }
}

/// A small line icon (cutline/icons.rs, the ones the timeline uses).
fn draw_icon(p: &egui::Painter, r: egui::Rect, name: &str, col: Color32) {
    use std::f32::consts::PI;
    let c = r.center();
    let s = r.width().min(r.height()) / 2.0;
    let st = Stroke::new(1.6_f32, col);
    let arc = |c: egui::Pos2, rad: f32, a0: f32, a1: f32, n: usize| -> Vec<egui::Pos2> {
        (0..=n).map(|i| {
            let a = a0 + (a1 - a0) * i as f32 / n as f32;
            c + Vec2::new(a.cos() * rad, a.sin() * rad)
        }).collect()
    };
    match name {
        "undo" | "redo" => {
            let flip = if name == "redo" { -1.0 } else { 1.0 };
            let pts: Vec<egui::Pos2> = arc(c + Vec2::new(0.0, 1.0), s * 0.55, PI, 2.0 * PI + 0.6, 14).into_iter().map(|q| egui::pos2(c.x + (q.x - c.x) * -flip, q.y)).collect();
            p.add(egui::Shape::line(pts.clone(), st));
            let tip = pts[0] + Vec2::new(0.0, s * 0.25);
            let d = Vec2::new(0.0, 1.0);
            let n = Vec2::new(-d.y, d.x);
            let a = s * 0.35;
            p.add(egui::Shape::convex_polygon(vec![tip, tip - d * a + n * a * 0.6, tip - d * a - n * a * 0.6], col, Stroke::NONE));
        }
        "delete" => {
            p.rect_stroke(egui::Rect::from_min_max(c + Vec2::new(-s * 0.5, -s * 0.4), c + Vec2::new(s * 0.5, s * 0.75)), 1.5, st, egui::StrokeKind::Inside);
            p.line_segment([c + Vec2::new(-s * 0.75, -s * 0.45), c + Vec2::new(s * 0.75, -s * 0.45)], st);
            p.line_segment([c + Vec2::new(-s * 0.25, -s * 0.7), c + Vec2::new(s * 0.25, -s * 0.7)], st);
            p.line_segment([c + Vec2::new(-s * 0.15, -s * 0.15), c + Vec2::new(-s * 0.15, s * 0.5)], st);
            p.line_segment([c + Vec2::new(s * 0.15, -s * 0.15), c + Vec2::new(s * 0.15, s * 0.5)], st);
        }
        "zoom_in" | "zoom_out" => {
            p.circle_stroke(c + Vec2::new(-s * 0.15, -s * 0.15), s * 0.5, st);
            p.line_segment([c + Vec2::new(s * 0.22, s * 0.22), c + Vec2::new(s * 0.7, s * 0.7)], st);
            p.line_segment([c + Vec2::new(-s * 0.4, -s * 0.15), c + Vec2::new(s * 0.1, -s * 0.15)], st);
            if name == "zoom_in" {
                p.line_segment([c + Vec2::new(-s * 0.15, -s * 0.4), c + Vec2::new(-s * 0.15, s * 0.1)], st);
            }
        }
        "fit" => {
            p.rect_stroke(egui::Rect::from_center_size(c, Vec2::new(s * 1.5, s * 1.0)), 1.5, st, egui::StrokeKind::Inside);
            p.line_segment([c + Vec2::new(-s * 0.4, 0.0), c + Vec2::new(s * 0.4, 0.0)], st);
        }
        "swap" => {
            p.line_segment([c + Vec2::new(-s * 0.7, -s * 0.3), c + Vec2::new(s * 0.7, -s * 0.3)], st);
            p.line_segment([c + Vec2::new(s * 0.7, -s * 0.3), c + Vec2::new(s * 0.35, -s * 0.65)], st);
            p.line_segment([c + Vec2::new(s * 0.7, s * 0.3), c + Vec2::new(-s * 0.7, s * 0.3)], st);
            p.line_segment([c + Vec2::new(-s * 0.7, s * 0.3), c + Vec2::new(-s * 0.35, s * 0.65)], st);
        }
        "play" => {
            p.add(egui::Shape::convex_polygon(vec![c + Vec2::new(-s * 0.45, -s * 0.6), c + Vec2::new(s * 0.6, 0.0), c + Vec2::new(-s * 0.45, s * 0.6)], col, Stroke::NONE));
        }
        "pause" => {
            p.rect_filled(egui::Rect::from_center_size(c + Vec2::new(-s * 0.3, 0.0), Vec2::new(s * 0.32, s * 1.2)), 1.0, col);
            p.rect_filled(egui::Rect::from_center_size(c + Vec2::new(s * 0.3, 0.0), Vec2::new(s * 0.32, s * 1.2)), 1.0, col);
        }
        _ => {}
    }
}

/// A toolbar button with a line icon (cutline/timeline.rs `tool_button`).
fn tool_button(ui: &mut egui::Ui, icon: &str, tip: &str, enabled: bool, active: bool) -> bool {
    let (r, resp) = ui.allocate_exact_size(Vec2::new(28.0, 28.0), if enabled { egui::Sense::click() } else { egui::Sense::hover() });
    let col = if !enabled { TEXT_FAINT.linear_multiply(0.5) } else if active { c_accent() } else if resp.hovered() { Color32::WHITE } else { c_text() };
    if resp.hovered() && enabled {
        ui.painter().rect_filled(r, 4.0, CARD_HOVER);
    }
    draw_icon(ui.painter(), r.shrink(7.0), icon, col);
    resp.on_hover_text(tip).clicked() && enabled
}

/// Major step in seconds and minor divisions for the ruler (cutline/timeline.rs `ruler_step`).
fn ruler_step(zoom: f32) -> (f64, usize) {
    let steps: [(f64, usize); 12] = [(0.5, 5), (1.0, 5), (2.0, 4), (5.0, 5), (10.0, 5), (15.0, 3), (30.0, 6), (60.0, 6), (120.0, 4), (300.0, 5), (600.0, 6), (1800.0, 6)];
    for s in steps {
        if s.0 as f32 * zoom >= 90.0 {
            return s;
        }
    }
    (3600.0, 6)
}

fn clock(t: f64) -> String {
    let s = t.max(0.0).round() as i64;
    format!("{:02}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
}

/// Things the editor does once it has drawn.
enum Do {
    Back,
    Reload,
    Play,
    Save,
    Preview(ContentItem),
    Pick(usize),
    Upload(Vec<std::path::PathBuf>, usize),
    /// Files from Safn into a content-library folder (not onto the timeline).
    UploadTo(Vec<std::path::PathBuf>, String),
    Toast(String),
    /// "Endurnefna…" / "Eyða…" on files of the content library.
    RenameContent(ContentItem),
    DeleteContent(Vec<ContentItem>),
}

impl App {
    pub(crate) fn presentation_editor(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        // which content files the presentations use (marks, and no deleting of those)
        self.load_usage(ctx);
        let content = self.lib.content.clone().unwrap_or_default();
        let Some(mut o) = self.lib.open.take() else { return };
        let mut todo: Vec<Do> = Vec::new();
        // Thumbnails and addresses come from the content library once it has loaded.
        for s in o.tl.clips.iter_mut() {
            if s.item.thumb_url.is_empty() || s.item.file_url.is_empty() {
                if let Some(c) = content.iter().find(|c| (!s.item.id.is_empty() && c.id == s.item.id) || c.name == s.item.name) {
                    if s.item.thumb_url.is_empty() {
                        s.item.thumb_url = c.thumb_url.clone();
                    }
                    if s.item.file_url.is_empty() {
                        s.item.file_url = c.file_url.clone();
                    }
                }
            }
        }

        // ---- the bar along the top (ReelNotes' editor bar: Menu, Save…, title, Export)
        egui::TopBottomPanel::top("pres-bar")
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(c_card()).inner_margin(egui::Margin::symmetric(8, 6)))
            .show_inside(ui, |ui| {
                ui.horizontal(|ui| {
                    if ui.add(secondary_btn(crate::i18n::t("‹  Kynningar", "‹  Presentations"))).clicked() {
                        todo.push(Do::Back);
                    }
                    let dirty = o.tl.dirty();
                    let save = if dirty { primary_btn(crate::i18n::t("💾  Vista og birta…", "💾  Save and publish…")) } else { secondary_btn(crate::i18n::t("💾  Vista og birta…", "💾  Save and publish…")) };
                    if ui.add_enabled(dirty && !o.saving, save).on_hover_text(crate::i18n::t("Birta kynninguna aftur á BSN.cloud með breytingunum", "Publish the presentation again on BSN.cloud with the changes")).clicked() {
                        todo.push(Do::Save);
                    }
                    if o.loading || o.saving {
                        ui.spinner();
                    } else if ui.add(secondary_btn(crate::i18n::t("⟳  Uppfæra", "⟳  Refresh"))).on_hover_text(crate::i18n::t("Lesa kynninguna aftur úr BSN.cloud", "Read the presentation again from BSN.cloud")).clicked() {
                        todo.push(Do::Reload);
                    }
                    ui.add_space(12.0);
                    ui.label(RichText::new(&o.name).size(15.0).color(Color32::WHITE));
                    if let Some(d) = &o.detail {
                        let model = d.entity.get("deviceModel").and_then(|x| x.as_str()).unwrap_or("");
                        let groups = if d.groups.is_empty() { crate::i18n::t("ekki á dagskrá", "not scheduled").to_string() } else { crate::tf!("spilast á: {}", "plays on: {}", d.groups.join(", ")) };
                        ui.label(RichText::new(format!("{model} · {groups}")).small().color(c_muted()));
                    }
                    if dirty {
                        ui.label(RichText::new(crate::i18n::t("● óvistaðar breytingar", "● unsaved changes")).small().color(c_orange()));
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if o.detail.is_some() && ui.add(primary_btn(crate::i18n::t("▶  Spila forskoðun", "▶  Play preview"))).on_hover_text(crate::i18n::t("Spila kynninguna eins og hún er vistuð, í forskoðunarglugga", "Play the presentation as saved, in a preview window")).clicked() {
                            todo.push(Do::Play);
                        }
                    });
                });
            });
        if let Some(e) = &o.error {
            egui::TopBottomPanel::top("pres-error").frame(egui::Frame::new().fill(c_red_soft()).inner_margin(egui::Margin::symmetric(10, 4))).show_inside(ui, |ui| {
                ui.label(RichText::new(e).color(c_red()));
            });
        }

        if o.detail.is_none() {
            ui.add_space(30.0);
            ui.vertical_centered(|ui| {
                ui.spinner();
                ui.label(RichText::new(crate::i18n::t("Sæki kynninguna…", "Loading the presentation…")).color(c_muted()));
            });
            self.lib.open = Some(o);
            self.editor_todo(ctx, todo);
            return;
        }

        // ---- the timeline (or the day's schedule) along the bottom
        let pres_id = o.id.clone();
        let pres_name = o.name.clone();
        egui::TopBottomPanel::bottom("pres-timeline")
            .resizable(true)
            .default_height(280.0_f32.min(ui.available_height() * 0.5))
            .min_height(190.0)
            .frame(egui::Frame::new().fill(c_card()).inner_margin(egui::Margin::same(0)))
            .show_inside(ui, |ui| {
                ui.expand_to_include_rect(ui.max_rect());
                let full = ui.max_rect();
                // two tabs, like the document tabs
                let tabs = egui::Rect::from_min_size(full.min, Vec2::new(full.width(), 30.0));
                ui.painter().rect_filled(tabs, 0.0, c_bg());
                let mut tb = ui.new_child(egui::UiBuilder::new().max_rect(tabs.shrink2(Vec2::new(8.0, 2.0))).layout(Layout::left_to_right(Align::Max)));
                tb.spacing_mut().item_spacing.x = 1.0;
                if super::super::doc_tab(&mut tb, crate::i18n::t("✂  Tímalína", "✂  Timeline"), crate::i18n::t("Myndir og myndbönd kynningarinnar, í röð", "The presentation's pictures and videos, in order"), !o.bottom_day) {
                    o.bottom_day = false;
                }
                if super::super::doc_tab(&mut tb, crate::i18n::t("📅  Dagskrá dagsins", "📅  The day's schedule"), crate::i18n::t("Hvað skjáahópurinn spilar á hverjum tíma dagsins – t.d. annað á kvöldin", "What the screen group plays at each time of day – e.g. something else in the evening"), o.bottom_day) {
                    o.bottom_day = true;
                }
                let rest = egui::Rect::from_min_max(egui::pos2(full.left(), tabs.bottom()), full.max);
                if o.bottom_day {
                    let mut day = ui.new_child(egui::UiBuilder::new().max_rect(rest.shrink2(Vec2::new(10.0, 6.0))).layout(Layout::top_down(Align::Min)));
                    self.day_plan(ctx, &mut day, &pres_id, &pres_name);
                } else {
                    let mut tl_ui = ui.new_child(egui::UiBuilder::new().max_rect(rest).layout(Layout::top_down(Align::Min)));
                    timeline_toolbar(&mut o.tl, &mut tl_ui);
                    timeline_tracks(&mut o.tl, &mut tl_ui, &mut self.images, &mut todo);
                }
            });

        // ---- the content library on the left (ReelNotes' Media pane)
        let mut side_event = None;
        let side_panel = egui::SidePanel::left("pres-library")
            .default_width(320.0)
            .width_range(240.0..=640.0)
            .frame(egui::Frame::new().fill(c_card()).inner_margin(egui::Margin::same(8)))
            .show_inside(ui, |ui| {
                ui.label(RichText::new(crate::i18n::t("Efnissafn", "Content library")).size(15.0).color(Color32::WHITE));
                ui.label(RichText::new(crate::i18n::t("Dragðu skrá á tímalínuna: á milli atriða til að bæta við, ofan á atriði til að setja hana í staðinn.", "Drag a file onto the timeline: between items to add it, onto an item to put it in its place.")).small().color(c_muted()));
                ui.add_space(4.0);
                if content.is_empty() {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(RichText::new(crate::i18n::t("Sæki efnissafnið…", "Loading the content library…")).color(c_muted()));
                    });
                } else {
                    o.side.draggable = true;
                    // files the presentations use get a small mark and can't be deleted
                    o.side.in_use = self.lib.usage.as_ref().map(|u| u.iter().map(|(k, v)| (k.clone(), v.iter().map(|(_, n)| n.clone()).collect())).collect()).unwrap_or_default();
                    let h = ui.available_height() - 4.0;
                    side_event = o.side.show(ui, "pres-side", &content, None, true, h, &mut self.images);
                }
            });
        match side_event {
            Some(ExEvent::Activate(c)) | Some(ExEvent::Preview(c)) if c.media == "Image" || c.media == "Video" => todo.push(Do::Preview(c)),
            Some(ExEvent::Rename(c)) => todo.push(Do::RenameContent(c)),
            Some(ExEvent::Delete(files)) => todo.push(Do::DeleteContent(files)),
            _ => {}
        }
        // Files from Safn dropped on the content library go into the folder open there.
        if crate::app::host_drag(ctx).is_some() {
            let rect = side_panel.response.rect;
            if ctx.pointer_latest_pos().is_some_and(|p| rect.contains(p)) {
                let folder_label = {
                    let parts: Vec<&str> = o.side.path.split('\\').filter(|p| !p.is_empty()).collect();
                    if parts.is_empty() { crate::i18n::t("Efnissafn", "Content library").to_string() } else { crate::tf!("Efnissafn › {}", "Content › {}", parts.join(" › ")) }
                };
                let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("pres-lib-drop")));
                painter.rect_stroke(rect.shrink(3.0), CornerRadius::same(6), Stroke::new(2.0_f32, c_accent()), egui::StrokeKind::Inside);
                painter.text(rect.center_bottom() - Vec2::new(0.0, 40.0), egui::Align2::CENTER_CENTER, crate::tf!("Slepptu til að hlaða upp í {folder_label}", "Drop to upload into {folder_label}"), egui::FontId::proportional(14.0), Color32::WHITE);
                if ctx.input(|i| i.pointer.any_released()) {
                    if let Some(f) = crate::app::take_host_drag(ctx) {
                        todo.push(Do::UploadTo(f.0.clone(), o.side.path.clone()));
                    }
                }
            }
        }

        // ---- details of the chosen item on the right (ReelNotes' Details pane)
        egui::SidePanel::right("pres-details")
            .default_width(260.0)
            .width_range(220.0..=460.0)
            .frame(egui::Frame::new().fill(c_card()).inner_margin(egui::Margin::same(10)))
            .show_inside(ui, |ui| details_pane(&mut o, ui, &mut todo));

        // ---- the player in the middle
        egui::CentralPanel::default().frame(egui::Frame::new().fill(Color32::from_rgb(0x0B, 0x0C, 0x0E)).inner_margin(egui::Margin::same(0))).show_inside(ui, |ui| {
            player_pane(&mut o.tl, ui, &mut self.images, &mut todo);
        });

        // Keyboard: Delete, Ctrl+Z / Ctrl+Shift+Z, Space (when no text field has the keys).
        // (while the day's schedule is shown, Ctrl+Z goes to the program-wide undo)
        if !ctx.wants_keyboard_input() && !o.bottom_day {
            let (del, undo, redo, space) = ctx.input(|i| {
                (
                    i.key_pressed(egui::Key::Delete),
                    i.modifiers.command && !i.modifiers.shift && i.key_pressed(egui::Key::Z),
                    i.modifiers.command && (i.key_pressed(egui::Key::Y) || (i.modifiers.shift && i.key_pressed(egui::Key::Z))),
                    i.key_pressed(egui::Key::Space),
                )
            });
            if del {
                if let Some(k) = o.tl.selected {
                    o.tl.remove(k);
                }
            }
            if undo {
                o.tl.do_undo(false);
            }
            if redo {
                o.tl.do_undo(true);
            }
            if space {
                o.tl.playing = !o.tl.playing;
                o.tl.last_tick = None;
            }
        }
        self.lib.open = Some(o);
        self.editor_todo(ctx, todo);
    }

    fn editor_todo(&mut self, ctx: &egui::Context, todo: Vec<Do>) {
        for t in todo {
            match t {
                Do::Back => {
                    if self.lib.open.as_ref().is_some_and(|o| o.tl.dirty()) {
                        self.toast(crate::i18n::t("Óvistaðar breytingar á tímalínunni voru ekki birtar.", "Unsaved changes on the timeline weren't published."), ToastKind::Info);
                    }
                    self.lib.open = None;
                }
                Do::Reload => {
                    if let Some((id, name)) = self.lib.open.as_ref().map(|o| (o.id.clone(), o.name.clone())) {
                        self.open_presentation(ctx, id, name);
                    }
                }
                Do::Play => {
                    if let Some((id, name, d)) = self.lib.open.as_ref().map(|o| (o.id.clone(), o.name.clone(), o.detail.clone())) {
                        self.start_player(ctx, id, name, d);
                    }
                }
                Do::Save => {
                    if let Some(o) = self.lib.open.as_mut() {
                        o.confirm = true;
                    }
                }
                Do::Preview(c) => self.preview_content(ctx, &c),
                Do::RenameContent(c) => self.ask_rename_content(&c),
                Do::DeleteContent(files) => self.ask_delete_content(files),
                Do::Pick(k) => {
                    if let Some(o) = self.lib.open.as_mut() {
                        o.picking = Some(k);
                    }
                }
                Do::Upload(files, at) => {
                    if !self.signed_in() {
                        self.toast(crate::i18n::t("Skráðu þig inn á BrightSign aðganginn til að hlaða upp efni", "Sign in to the BrightSign account to upload content"), ToastKind::Error);
                        continue;
                    }
                    let secs = self.lib.open.as_ref().map(|o| o.tl.default_secs()).unwrap_or(DEFAULT_SECS);
                    let media: Vec<std::path::PathBuf> = files.into_iter().filter(|p| matches!(super::super::files::media_of(p), "Image" | "Video")).collect();
                    if media.is_empty() {
                        self.toast(crate::i18n::t("Aðeins myndir og myndbönd fara á tímalínuna.", "Only pictures and videos go on the timeline."), ToastKind::Error);
                        continue;
                    }
                    if let Some(o) = self.lib.open.as_mut() {
                        for (k, p) in media.iter().enumerate() {
                            let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                            o.tl.pending.push((name, at + k, secs));
                        }
                    }
                    self.toast(crate::tf!("Hleð upp {} skrá(m) í efnissafnið; þær fara á tímalínuna þegar þær eru komnar.", "Uploading {} file(s) to the content library; they go on the timeline when they are in.", media.len()), ToastKind::Info);
                    self.upload_files(ctx, media);
                }
                Do::UploadTo(files, folder) => self.upload_files_to(ctx, files, &folder),
                Do::Toast(t) => self.toast(t, ToastKind::Error),
            }
        }
    }
}

/// Undo / redo / remove on the left, fit and zoom on the right (cutline/timeline.rs `toolbar`).
fn timeline_toolbar(tl: &mut Timeline, ui: &mut egui::Ui) {
    let bar = egui::Rect::from_min_size(ui.max_rect().min, Vec2::new(ui.max_rect().width(), 38.0));
    ui.painter().line_segment([bar.left_bottom(), bar.right_bottom()], Stroke::new(1.0_f32, c_line()));
    let mut tb = ui.new_child(egui::UiBuilder::new().max_rect(bar.shrink2(Vec2::new(10.0, 5.0))).layout(Layout::left_to_right(Align::Center)));
    if tool_button(&mut tb, "undo", crate::i18n::t("Afturkalla (Ctrl+Z)", "Undo (Ctrl+Z)"), !tl.undo.is_empty(), false) {
        tl.do_undo(false);
    }
    if tool_button(&mut tb, "redo", crate::i18n::t("Endurgera (Ctrl+Shift+Z)", "Redo (Ctrl+Shift+Z)"), !tl.redo.is_empty(), false) {
        tl.do_undo(true);
    }
    tb.add_space(4.0);
    let (r, _) = tb.allocate_exact_size(Vec2::new(1.0, 18.0), egui::Sense::hover());
    tb.painter().rect_filled(r, 0.0, c_line());
    tb.add_space(4.0);
    if tool_button(&mut tb, "delete", crate::i18n::t("Taka út (Delete)", "Take out (Delete)"), tl.selected.is_some(), false) {
        if let Some(k) = tl.selected {
            tl.remove(k);
        }
    }
    tb.add_space(10.0);
    let n = tl.clips.len();
    tb.label(RichText::new(crate::tf!("{n} atriði · {}", "{n} items · {}", clock(tl.duration()))).small().color(c_muted()));
    if !tl.pending.is_empty() {
        tb.add_space(8.0);
        tb.spinner();
        tb.label(RichText::new(crate::tf!("{} skrá(r) á leiðinni", "{} file(s) on the way", tl.pending.len())).small().color(c_muted()));
    }
    let mut right = ui.new_child(egui::UiBuilder::new().max_rect(bar.shrink2(Vec2::new(10.0, 5.0))).layout(Layout::right_to_left(Align::Center)));
    if tool_button(&mut right, "fit", crate::i18n::t("Öll tímalínan í glugganum", "The whole timeline in the window"), true, false) {
        tl.zoom = tl.min_zoom;
        tl.scroll_x = 0.0;
    }
    if tool_button(&mut right, "zoom_in", crate::i18n::t("Þysja inn (Ctrl + skrunhjól)", "Zoom in (Ctrl + scroll wheel)"), true, false) {
        tl.zoom = (tl.zoom * 1.25).min(400.0);
    }
    let mut lz = tl.zoom.clamp(tl.min_zoom, 400.0).ln();
    let before = lz;
    right.add(egui::Slider::new(&mut lz, tl.min_zoom.ln()..=400f32.ln()).show_value(false));
    if lz != before {
        tl.zoom = lz.exp();
    }
    if tool_button(&mut right, "zoom_out", crate::i18n::t("Þysja út", "Zoom out"), true, false) {
        tl.zoom = (tl.zoom / 1.25).max(tl.min_zoom);
    }
}

/// The ruler, the track with its clips, the playhead and the scroll bar
/// (cutline/timeline.rs `tracks` and `draw_clip`).
fn timeline_tracks(tl: &mut Timeline, ui: &mut egui::Ui, images: &mut images::ImageCache, todo: &mut Vec<Do>) {
    let ctx = ui.ctx().clone();
    let full = ui.max_rect();
    let area = egui::Rect::from_min_max(egui::pos2(full.left(), full.top() + 38.0), full.max);
    let painter = ui.painter_at(area);
    painter.rect_filled(area, 0.0, PANEL_DARK);
    let lane_left = area.left() + HEADER_W;
    let ruler = egui::Rect::from_min_max(egui::pos2(lane_left, area.top()), egui::pos2(area.right(), area.top() + RULER_H));
    let body = egui::Rect::from_min_max(egui::pos2(area.left(), ruler.bottom()), egui::pos2(area.right(), area.bottom() - SCROLLBAR_H));
    let bar = egui::Rect::from_min_max(egui::pos2(lane_left, area.bottom() - SCROLLBAR_H), area.max);
    let view_w = (area.right() - lane_left).max(1.0);
    // Fully out, the whole presentation fits (at least a minute's room).
    tl.min_zoom = ((view_w - 40.0).max(60.0) / tl.duration().max(20.0) as f32).min(400.0);
    if tl.zoom < tl.min_zoom {
        tl.zoom = tl.min_zoom;
    }
    let content_w = tl.duration() as f32 * tl.zoom + 12.0 + view_w * 0.3;
    let max_scroll = (content_w - view_w).max(0.0);

    // wheel: Ctrl/Alt + wheel zooms around the pointer, otherwise it scrolls sideways
    let resp = ui.interact(area, ui.id().with("pres-tl"), egui::Sense::click_and_drag());
    let hovered = ctx.pointer_hover_pos().is_some_and(|p| area.contains(p));
    if hovered {
        let (delta, raw, cmd, alt) = ctx.input(|i| (i.smooth_scroll_delta, i.raw_scroll_delta, i.modifiers.command, i.modifiers.alt));
        if cmd || alt {
            let wheel = if raw.y != 0.0 { raw.y } else { raw.x };
            if wheel != 0.0 {
                let old = tl.zoom;
                tl.zoom = (tl.zoom * 1.0025f32.powf(wheel)).clamp(tl.min_zoom, 400.0);
                if let Some(p) = ctx.pointer_hover_pos() {
                    let t = (p.x - lane_left - 12.0 + tl.scroll_x) / old;
                    tl.scroll_x = (t * tl.zoom - (p.x - lane_left - 12.0)).max(0.0);
                }
            }
        } else {
            tl.scroll_x -= delta.y + delta.x;
        }
    }
    // the scroll bar
    let thumb_w = (bar.width() * view_w / content_w.max(view_w)).clamp(30.0, bar.width());
    let room = (bar.width() - thumb_w).max(1.0);
    let bar_resp = ui.interact(bar, ui.id().with("pres-tl-bar"), egui::Sense::click_and_drag());
    if max_scroll > 1.0 {
        if let Some(p) = bar_resp.interact_pointer_pos() {
            if bar_resp.dragged() || bar_resp.clicked() {
                tl.scroll_x = ((p.x - thumb_w / 2.0 - bar.left()) / room).clamp(0.0, 1.0) * max_scroll;
            }
        }
    }
    if tl.playing {
        let x = lane_left + 12.0 + tl.playhead as f32 * tl.zoom - tl.scroll_x;
        if x > area.right() - 40.0 {
            tl.scroll_x += x - (lane_left + 60.0);
        }
    }
    tl.scroll_x = tl.scroll_x.clamp(0.0, max_scroll);
    let (zoom, sx) = (tl.zoom, tl.scroll_x);
    let x_of = |t: f64| lane_left + 12.0 + t as f32 * zoom - sx;
    let t_of = |x: f32| ((x - lane_left - 12.0 + sx) / zoom) as f64;

    // ---- ruler
    painter.rect_filled(egui::Rect::from_min_max(area.min, egui::pos2(area.right(), ruler.bottom())), 0.0, PANEL_DARK);
    let (step, minor) = ruler_step(zoom);
    let rp = painter.with_clip_rect(ruler);
    let mut k = (t_of(ruler.left()).max(0.0) / step).floor() as i64;
    while (k as f64) * step <= t_of(ruler.right()) {
        let t = k as f64 * step;
        let x = x_of(t);
        rp.line_segment([egui::pos2(x, ruler.bottom() - 9.0), egui::pos2(x, ruler.bottom())], Stroke::new(1.0_f32, TEXT_FAINT));
        let s = t.round() as i64;
        rp.text(egui::pos2(x + 4.0, ruler.top() + 9.0), egui::Align2::LEFT_CENTER, format!("{:02}:{:02}", s / 60, s % 60), egui::FontId::proportional(10.0), TEXT_FAINT);
        for m in 1..minor {
            let xm = x_of(t + step * m as f64 / minor as f64);
            rp.line_segment([egui::pos2(xm, ruler.bottom() - 4.0), egui::pos2(xm, ruler.bottom())], Stroke::new(1.0_f32, TEXT_FAINT.linear_multiply(0.6)));
        }
        k += 1;
    }

    // ---- the track
    let row_top = body.top() + ((body.height() - ROW_H) / 2.0).clamp(8.0, 40.0);
    let row = egui::Rect::from_min_max(egui::pos2(lane_left, row_top), egui::pos2(area.right(), row_top + ROW_H));
    let lanes = egui::Rect::from_min_max(egui::pos2(lane_left, body.top()), body.max);
    let lp = painter.with_clip_rect(lanes);
    lp.rect_filled(row, 0.0, Color32::from_rgb(0x14, 0x15, 0x18));
    // header
    let hr = egui::Rect::from_min_max(egui::pos2(area.left() + 6.0, row.top()), egui::pos2(lane_left - 6.0, row.bottom()));
    painter.rect_filled(hr, 4.0, c_card());
    painter.text(hr.center() - Vec2::new(0.0, 7.0), egui::Align2::CENTER_CENTER, crate::i18n::t("Kynning", "Presentation"), egui::FontId::proportional(11.5), c_text());
    painter.text(hr.center() + Vec2::new(0.0, 9.0), egui::Align2::CENTER_CENTER, crate::tf!("{} atriði", "{} items", tl.clips.len()), egui::FontId::proportional(10.0), TEXT_FAINT);

    let pointer = ctx.pointer_latest_pos();
    // where each clip is drawn (a clip being moved follows the pointer)
    let moving = match tl.drag {
        Drag::Move { idx, grab } => pointer.map(|p| (idx, t_of(p.x) - grab)),
        _ => None,
    };
    let mut target_index = None;
    if let (Some((idx, start)), Some(c)) = (moving, moving.and_then(|(i, _)| tl.clips.get(i))) {
        let mid = start + c.secs / 2.0;
        // place among the others by their middles
        let mut s = 0.0;
        let mut at = 0;
        for (i, o) in tl.clips.iter().enumerate() {
            if i == idx {
                continue;
            }
            if mid > s + o.secs / 2.0 {
                at += 1;
            }
            s += o.secs;
        }
        target_index = Some(at);
    }
    // the order to draw in while moving: the others close up around the gap
    let mut starts: Vec<f64> = Vec::with_capacity(tl.clips.len());
    {
        let mut s = 0.0;
        let mut order: Vec<usize> = (0..tl.clips.len()).collect();
        if let (Some((idx, _)), Some(at)) = (moving, target_index) {
            order.retain(|&i| i != idx);
            order.insert(at.min(order.len()), idx);
        }
        starts.resize(tl.clips.len(), 0.0);
        for i in order {
            starts[i] = s;
            s += tl.clips[i].secs;
        }
    }
    for (i, c) in tl.clips.iter().enumerate() {
        let start = match moving {
            Some((idx, st)) if idx == i => st.max(0.0),
            _ => starts[i],
        };
        let x0 = x_of(start);
        let x1 = x_of(start + c.secs);
        if x1 < lanes.left() || x0 > lanes.right() {
            continue;
        }
        let cr = egui::Rect::from_min_max(egui::pos2(x0, row.top()), egui::pos2(x1.max(x0 + 2.0), row.bottom()));
        draw_clip(&lp, cr, c, tl.selected == Some(i), images);
        if moving.is_some_and(|(idx, _)| idx == i) {
            lp.rect_filled(cr, 4.0, Color32::from_white_alpha(18));
        }
    }
    if tl.clips.is_empty() {
        lp.text(row.center(), egui::Align2::CENTER_CENTER, crate::i18n::t("Dragðu myndir hingað til að byrja", "Drag pictures here to start"), egui::FontId::proportional(12.0), TEXT_FAINT);
        lp.rect_stroke(row.shrink2(Vec2::new(8.0, 4.0)), 6.0, Stroke::new(1.0_f32, c_line()), egui::StrokeKind::Inside);
    }

    // ---- files dragged onto the timeline
    let lib_drag = egui::DragAndDrop::payload::<ContentItem>(&ctx);
    let local_drag = crate::app::host_drag(&ctx);
    let over_lanes = pointer.is_some_and(|p| lanes.contains(p) || ruler.contains(p));
    if over_lanes && (lib_drag.is_some() || local_drag.is_some()) {
        let p = pointer.unwrap_or_default();
        let t = t_of(p.x);
        // on the middle of a clip of the same kind: put the file in its place
        let on = tl.index_at(t).filter(|&i| {
            let (s, c) = (tl.start_of(i), &tl.clips[i]);
            let inner = (t - s) / c.secs;
            p.y >= row.top() && p.y <= row.bottom() && inner > 0.25 && inner < 0.75 && lib_drag.as_ref().is_some_and(|d| d.media == c.kind)
        });
        let released = ctx.input(|i| i.pointer.any_released());
        match on {
            Some(i) => {
                let r = egui::Rect::from_min_max(egui::pos2(x_of(tl.start_of(i)), row.top()), egui::pos2(x_of(tl.start_of(i) + tl.clips[i].secs), row.bottom()));
                lp.rect_stroke(r, 4.0, Stroke::new(2.5_f32, Color32::WHITE), egui::StrokeKind::Inside);
                lp.text(r.center_bottom() + Vec2::new(0.0, 12.0), egui::Align2::CENTER_CENTER, crate::i18n::t("Setja í staðinn", "Put in its place"), egui::FontId::proportional(11.0), Color32::WHITE);
                if released {
                    if let Some(c) = crate::app::take_drag::<ContentItem>(&ctx) {
                        tl.replace(i, (*c).clone());
                        tl.selected = Some(i);
                    }
                }
            }
            None => {
                let at = tl.insert_index(t);
                let x = x_of(tl.start_of(at));
                lp.line_segment([egui::pos2(x, row.top() - 6.0), egui::pos2(x, row.bottom() + 6.0)], Stroke::new(2.0_f32, Color32::from_rgb(0x5A, 0xA9, 0xE6)));
                if released {
                    if let Some(c) = crate::app::take_drag::<ContentItem>(&ctx) {
                        if c.is_folder || !matches!(c.media.as_str(), "Image" | "Video") {
                            todo.push(Do::Toast(crate::tf!("„{}“ getur ekki farið á tímalínuna; aðeins myndir og myndbönd.", "“{}” can't go on the timeline; only pictures and videos.", c.name)));
                        } else {
                            let secs = tl.default_secs();
                            tl.checkpoint();
                            tl.insert(at, (*c).clone(), secs);
                        }
                    } else if let Some(f) = crate::app::take_host_drag(&ctx) {
                        todo.push(Do::Upload(f.0.clone(), at));
                    }
                }
            }
        }
    }

    // ---- clicking and dragging on the timeline
    let hit = |p: egui::Pos2, tl: &Timeline| -> Option<(usize, bool)> {
        if p.y < row.top() || p.y > row.bottom() {
            return None;
        }
        let t = t_of(p.x);
        let i = tl.index_at(t).or_else(|| (!tl.clips.is_empty() && t >= tl.duration() && t < tl.duration() + (EDGE / zoom) as f64).then(|| tl.clips.len() - 1))?;
        let x1 = x_of(tl.start_of(i) + tl.clips[i].secs);
        Some((i, tl.clips[i].timed && (x1 - p.x).abs() < EDGE))
    };
    if let Some(p) = pointer {
        if lanes.contains(p) && tl.drag == Drag::None && lib_drag.is_none() {
            if let Some((_, true)) = hit(p, tl) {
                ctx.set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            }
        }
    }
    if resp.drag_started() {
        if let Some(p) = ctx.input(|i| i.pointer.press_origin()) {
            if p.y < ruler.bottom() && p.x >= lane_left {
                tl.drag = Drag::Scrub;
            } else if let Some((i, edge)) = hit(p, tl) {
                tl.checkpoint();
                tl.selected = Some(i);
                tl.drag = if edge { Drag::Trim { idx: i } } else { Drag::Move { idx: i, grab: t_of(p.x) - tl.start_of(i) } };
            } else if p.x >= lane_left {
                tl.drag = Drag::Scrub;
            }
        }
    }
    if let Some(p) = pointer {
        match tl.drag {
            Drag::Scrub if resp.dragged() => tl.playhead = t_of(p.x).clamp(0.0, tl.duration()),
            Drag::Trim { idx } if resp.dragged() => {
                let start = tl.start_of(idx);
                if let Some(c) = tl.clips.get_mut(idx) {
                    c.secs = (t_of(p.x) - start).round().clamp(1.0, 3600.0);
                }
                ctx.set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            }
            Drag::Move { .. } => ctx.set_cursor_icon(egui::CursorIcon::Grabbing),
            _ => {}
        }
    }
    if resp.drag_stopped() {
        if let (Drag::Move { idx, .. }, Some(at)) = (tl.drag, target_index) {
            if at != idx {
                let c = tl.clips.remove(idx);
                tl.clips.insert(at.min(tl.clips.len()), c);
                tl.selected = Some(at.min(tl.clips.len() - 1));
            } else {
                // nothing moved: no undo step for it
                tl.undo.pop();
            }
        }
        if let Drag::Trim { idx } = tl.drag {
            if tl.undo.last().and_then(|u| u.get(idx)).map(|c| c.secs) == tl.clips.get(idx).map(|c| c.secs) {
                tl.undo.pop();
            }
        }
        tl.drag = Drag::None;
    }
    if resp.clicked() {
        if let Some(p) = resp.interact_pointer_pos() {
            tl.selected = hit(p, tl).map(|(i, _)| i);
            if p.x >= lane_left {
                tl.playhead = t_of(p.x).clamp(0.0, tl.duration());
            }
        }
    }
    if resp.double_clicked() {
        if let Some(i) = resp.interact_pointer_pos().and_then(|p| hit(p, tl)).map(|(i, _)| i) {
            todo.push(Do::Pick(i));
        }
    }
    let menu_clip = resp.interact_pointer_pos().and_then(|p| hit(p, tl)).map(|(i, _)| i).or(tl.selected);
    resp.context_menu(|ui| {
        if let Some(i) = menu_clip {
            if ui.button(crate::i18n::t("Setja aðra skrá í staðinn…", "Put another file in its place…")).clicked() {
                todo.push(Do::Pick(i));
                ui.close_menu();
            }
            if ui.button(crate::i18n::t("Forskoða", "Preview")).clicked() {
                if let Some(c) = tl.clips.get(i) {
                    todo.push(Do::Preview(c.item.clone()));
                }
                ui.close_menu();
            }
            if ui.button(crate::i18n::t("Taka út", "Take out")).clicked() {
                tl.remove(i);
                ui.close_menu();
            }
        } else {
            ui.label(RichText::new(crate::i18n::t("Dragðu skrár hingað úr Efnissafni eða Safni", "Drag files here from the content library or the library")).color(c_muted()));
        }
    });

    // ---- playhead
    let x = x_of(tl.playhead);
    if x >= lane_left && x <= area.right() {
        let pp = painter.with_clip_rect(egui::Rect::from_min_max(egui::pos2(lane_left, area.top()), area.max));
        pp.line_segment([egui::pos2(x, ruler.top()), egui::pos2(x, body.bottom())], Stroke::new(1.5_f32, Color32::WHITE));
        pp.add(egui::Shape::convex_polygon(vec![egui::pos2(x - 6.0, ruler.top()), egui::pos2(x + 6.0, ruler.top()), egui::pos2(x + 6.0, ruler.top() + 8.0), egui::pos2(x, ruler.top() + 14.0), egui::pos2(x - 6.0, ruler.top() + 8.0)], Color32::WHITE, Stroke::NONE));
    }
    // ---- scroll bar
    if max_scroll > 1.0 {
        painter.rect_filled(bar, 0.0, PANEL_DARK);
        let tx = bar.left() + room * (tl.scroll_x / max_scroll).clamp(0.0, 1.0);
        let thumb = egui::Rect::from_min_size(egui::pos2(tx, bar.top() + 3.0), Vec2::new(thumb_w, bar.height() - 6.0));
        painter.rect_filled(thumb, 3.0, if bar_resp.hovered() || bar_resp.dragged() { Color32::from_gray(120) } else { Color32::from_gray(80) });
    }
    let _ = LINE;
}

/// One clip: its picture repeated along it like a film strip, a chip with its name and time,
/// handles when it's chosen (cutline/timeline.rs `draw_clip`).
fn draw_clip(p: &egui::Painter, r: egui::Rect, c: &Slide, selected: bool, images: &mut images::ImageCache) {
    let col = if c.kind == "Image" { TRACK_IMAGE } else { TRACK_VIDEO };
    p.rect_filled(r, 4.0, col);
    let inner = p.with_clip_rect(r.shrink(1.0).intersect(p.clip_rect()));
    let url = if !c.item.thumb_url.is_empty() { c.item.thumb_url.clone() } else if c.kind == "Image" { c.item.file_url.clone() } else { String::new() };
    if let Some(tex) = images.get(&url, 160) {
        let size = tex.size_vec2();
        let tile_w = (r.height() * size.x / size.y.max(1.0)).max(8.0);
        let mut x = r.left();
        let vis = p.clip_rect();
        while x < r.right() {
            if x + tile_w >= vis.left() && x <= vis.right() {
                inner.image(tex.id(), egui::Rect::from_min_size(egui::pos2(x, r.top()), Vec2::new(tile_w, r.height())), egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
            }
            x += tile_w;
        }
    } else {
        explorer::paint_icon(&inner, egui::Rect::from_center_size(egui::pos2((r.left() + 22.0).min(r.center().x), r.center().y), Vec2::splat(22.0)), &c.kind);
    }
    let time = if c.timed { format!("{:.0} s", c.secs) } else { crate::i18n::t("til enda", "to the end").to_string() };
    let text = format!("{}  {time}", c.item.name);
    let g = inner.layout_no_wrap(text, egui::FontId::proportional(10.5), Color32::WHITE);
    let chip = egui::Rect::from_min_size(egui::pos2(r.left() + 3.0, r.top() + 3.0), g.size() + Vec2::new(8.0, 2.0));
    inner.rect_filled(chip, 3.0, Color32::from_black_alpha(140));
    inner.galley(chip.min + Vec2::new(4.0, 1.0), g, Color32::WHITE);
    if selected {
        p.rect_stroke(r, 4.0, Stroke::new(2.0_f32, Color32::WHITE), egui::StrokeKind::Inside);
        if c.timed {
            let h = egui::Rect::from_min_max(egui::pos2(r.right() - 6.0, r.top()), r.right_bottom());
            p.rect_filled(h, 3.0, Color32::WHITE);
            p.line_segment([h.center() - Vec2::new(0.0, 5.0), h.center() + Vec2::new(0.0, 5.0)], Stroke::new(1.0_f32, Color32::from_gray(90)));
        }
    } else {
        p.rect_stroke(r, 4.0, Stroke::new(1.0_f32, Color32::from_black_alpha(160)), egui::StrokeKind::Inside);
    }
}

/// The item under the playhead, large, with play / pause and the time (ReelNotes' Player pane).
fn player_pane(tl: &mut Timeline, ui: &mut egui::Ui, images: &mut images::ImageCache, todo: &mut Vec<Do>) {
    // the playhead moves while playing, around and around like the screen does
    if tl.playing {
        let now = Instant::now();
        if let Some(last) = tl.last_tick {
            tl.playhead += now.duration_since(last).as_secs_f64();
            if tl.playhead >= tl.duration() {
                tl.playhead = 0.0;
            }
        }
        tl.last_tick = Some(now);
        ui.ctx().request_repaint();
    }
    let full = ui.max_rect();
    let head = egui::Rect::from_min_size(full.min, Vec2::new(full.width(), 30.0));
    ui.painter().rect_filled(head, 0.0, c_card());
    ui.painter().text(head.left_center() + Vec2::new(12.0, 0.0), egui::Align2::LEFT_CENTER, crate::i18n::t("Spilari", "Player"), egui::FontId::proportional(13.0), Color32::WHITE);
    let foot = egui::Rect::from_min_max(egui::pos2(full.left(), full.bottom() - 40.0), full.max);
    let pic = egui::Rect::from_min_max(egui::pos2(full.left() + 12.0, head.bottom() + 12.0), egui::pos2(full.right() - 12.0, foot.top() - 12.0));
    let p = ui.painter();
    let cur = tl.index_at(tl.playhead.min((tl.duration() - 0.001).max(0.0)));
    match cur.and_then(|i| tl.clips.get(i)) {
        Some(c) => {
            let url = if c.kind == "Image" && !c.item.file_url.is_empty() { c.item.file_url.clone() } else { c.item.thumb_url.clone() };
            // 16:9 screen
            let w = pic.width().min(pic.height() * 16.0 / 9.0);
            let screen = egui::Rect::from_center_size(pic.center(), Vec2::new(w, w * 9.0 / 16.0));
            p.rect_filled(screen, 0.0, Color32::BLACK);
            match images.get(&url, 1280).or_else(|| images.get(&c.item.thumb_url, 160)) {
                Some(t) => {
                    images::paint_fit(p, screen, &t);
                }
                None => explorer::paint_icon(p, egui::Rect::from_center_size(screen.center(), Vec2::splat(48.0)), &c.kind),
            }
            if c.kind != "Image" {
                p.text(screen.left_top() + Vec2::new(10.0, 10.0), egui::Align2::LEFT_TOP, crate::i18n::t("▶ Myndband – spilast til enda", "▶ Video – plays to the end"), egui::FontId::proportional(12.0), Color32::WHITE);
                // the real video: fetched once and played by ReelNotes here (app.rs timeline_video)
                if c.kind == "Video" && !c.item.file_url.is_empty() {
                    // the timeline below drives it: where its white line is in this clip, and
                    // whether it is playing
                    let i = cur.unwrap_or(0);
                    crate::app::set_video_slot(
                        ui.ctx(),
                        Some(crate::app::VideoSlot {
                            rect: screen,
                            id: c.item.id.clone(),
                            url: c.item.file_url.clone(),
                            name: c.item.name.clone(),
                            clip: i,
                            offset: (tl.playhead - tl.start_of(i)).max(0.0),
                            playing: tl.playing,
                        }),
                    );
                }
            }
        }
        None => {
            p.text(pic.center(), egui::Align2::CENTER_CENTER, crate::i18n::t("Engin atriði á tímalínunni", "No items on the timeline"), egui::FontId::proportional(14.0), c_muted());
        }
    }
    // transport
    p.rect_filled(foot, 0.0, c_card());
    let mut bar = ui.new_child(egui::UiBuilder::new().max_rect(foot.shrink2(Vec2::new(12.0, 6.0))).layout(Layout::left_to_right(Align::Center)));
    bar.label(RichText::new(format!("{}  /  {}", clock(tl.playhead), clock(tl.duration()))).monospace().color(c_accent()));
    bar.add_space(12.0);
    let icon = if tl.playing { "pause" } else { "play" };
    if tool_button(&mut bar, icon, if tl.playing { crate::i18n::t("Stöðva (bilslá)", "Stop (space)") } else { crate::i18n::t("Spila tímalínuna (bilslá)", "Play the timeline (space)") }, !tl.clips.is_empty(), false) {
        tl.playing = !tl.playing;
        tl.last_tick = None;
    }
    if let Some(c) = cur.and_then(|i| tl.clips.get(i)).filter(|_| foot.width() > 420.0) {
        bar.add_space(8.0);
        bar.add(egui::Label::new(RichText::new(&c.item.name).small().color(c_muted())).truncate());
        let item = c.item.clone();
        let mut right = ui.new_child(egui::UiBuilder::new().max_rect(foot.shrink2(Vec2::new(12.0, 6.0))).layout(Layout::right_to_left(Align::Center)));
        if right.add(secondary_btn(crate::i18n::t("Forskoða skrána", "Preview the file"))).clicked() {
            todo.push(Do::Preview(item));
        }
    }
}

/// The chosen item, or the presentation when nothing is chosen (ReelNotes' Details pane).
fn details_pane(o: &mut OpenPres, ui: &mut egui::Ui, todo: &mut Vec<Do>) {
    ui.label(RichText::new(crate::i18n::t("Nánar", "Details")).size(15.0).color(Color32::WHITE));
    ui.add_space(6.0);
    let grid_row = |ui: &mut egui::Ui, k: &str, v: String| {
        ui.label(RichText::new(k).color(c_muted()));
        ui.add(egui::Label::new(RichText::new(v).color(c_text())).truncate());
        ui.end_row();
    };
    let sel = o.tl.selected.filter(|&i| i < o.tl.clips.len());
    match sel {
        Some(i) => {
            let start = o.tl.start_of(i);
            let n = o.tl.clips.len();
            let mut change: Option<f64> = None;
            let mut remove = false;
            let mut left = false;
            let mut right = false;
            {
                let c = &o.tl.clips[i];
                ui.label(RichText::new(crate::tf!("Atriði {} af {n}", "Item {} of {n}", i + 1)).strong());
                egui::Grid::new("pres-clip").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                    grid_row(ui, crate::i18n::t("Skrá", "File"), c.item.name.clone());
                    grid_row(ui, crate::i18n::t("Tegund", "Type"), media_is(&c.kind).to_string());
                    if c.item.size > 0 {
                        grid_row(ui, crate::i18n::t("Stærð", "Size"), size_text(c.item.size));
                    }
                    grid_row(ui, crate::i18n::t("Byrjar", "Starts"), clock(start));
                    ui.label(RichText::new(crate::i18n::t("Sýningartími", "Display time")).color(c_muted()));
                    if c.timed {
                        let mut secs = c.secs.round() as u32;
                        if ui.add(egui::DragValue::new(&mut secs).range(1..=3600).suffix(crate::i18n::t(" sek", " s")).speed(0.2)).changed() {
                            change = Some(secs as f64);
                        }
                    } else {
                        ui.label(RichText::new(crate::i18n::t("spilast til enda", "plays to the end")).color(c_text()));
                    }
                    ui.end_row();
                    if c.state.is_none() {
                        ui.label("");
                        ui.label(RichText::new(crate::i18n::t("Nýtt – ekki vistað", "New – not saved")).small().color(c_green()));
                        ui.end_row();
                    }
                });
            }
            if let Some(s) = change {
                if o.tl.undo.last().map(|u| u.len()) != Some(n) || o.tl.undo.last().and_then(|u| u.get(i)).map(|c| c.secs) == Some(o.tl.clips[i].secs) {
                    o.tl.checkpoint();
                }
                o.tl.clips[i].secs = s;
            }
            ui.add_space(10.0);
            let w = ui.available_width();
            if ui.add_sized([w, 28.0], primary_btn(crate::i18n::t("Setja aðra skrá í staðinn…", "Put another file in its place…"))).clicked() {
                todo.push(Do::Pick(i));
            }
            ui.horizontal(|ui| {
                let bw = (w - 8.0) / 2.0;
                if ui.add_enabled(i > 0, egui::Button::new(crate::i18n::t("◀ Fyrr", "◀ Earlier")).min_size(Vec2::new(bw, 26.0))).clicked() {
                    left = true;
                }
                if ui.add_enabled(i + 1 < n, egui::Button::new(crate::i18n::t("Síðar ▶", "Later ▶")).min_size(Vec2::new(bw, 26.0))).clicked() {
                    right = true;
                }
            });
            ui.horizontal(|ui| {
                let bw = (w - 8.0) / 2.0;
                if ui.add_sized([bw, 26.0], secondary_btn(crate::i18n::t("Forskoða", "Preview"))).clicked() {
                    todo.push(Do::Preview(o.tl.clips[i].item.clone()));
                }
                if ui.add_sized([bw, 26.0], danger_btn(crate::i18n::t("Taka út", "Take out"))).clicked() {
                    remove = true;
                }
            });
            if left || right {
                o.tl.checkpoint();
                let j = if left { i - 1 } else { i + 1 };
                o.tl.clips.swap(i, j);
                o.tl.selected = Some(j);
            }
            if remove {
                o.tl.remove(i);
            }
        }
        None => {
            ui.label(RichText::new(crate::i18n::t("Kynning", "Presentation")).strong());
            if let Some(d) = &o.detail {
                let model = d.entity.get("deviceModel").and_then(|x| x.as_str()).unwrap_or("").to_string();
                let status = d.entity.get("status").and_then(|x| x.as_str()).unwrap_or("").to_string();
                egui::Grid::new("pres-info").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                    grid_row(ui, crate::i18n::t("Nafn", "Name"), o.name.clone());
                    grid_row(ui, crate::i18n::t("Spilari", "Player"), model);
                    grid_row(ui, crate::i18n::t("Staða", "Status"), status);
                    grid_row(ui, crate::i18n::t("Hópar", "Groups"), if d.groups.is_empty() { "–".into() } else { d.groups.join(", ") });
                });
                ui.add_space(8.0);
                ui.label(RichText::new(crate::i18n::t("Upplýsingar", "Information")).strong());
                egui::Grid::new("pres-stats").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                    grid_row(ui, crate::i18n::t("Lengd", "Length"), clock(o.tl.duration()));
                    grid_row(ui, crate::i18n::t("Atriði", "Items"), o.tl.clips.len().to_string());
                    grid_row(ui, crate::i18n::t("Myndir", "Pictures"), o.tl.clips.iter().filter(|c| c.kind == "Image").count().to_string());
                    grid_row(ui, crate::i18n::t("Myndbönd", "Videos"), o.tl.clips.iter().filter(|c| c.kind == "Video").count().to_string());
                });
            }
            ui.add_space(10.0);
            ui.label(RichText::new(crate::i18n::t("Veldu atriði á tímalínunni til að breyta því. Dragðu hægri brún myndar til að breyta því hve lengi hún sést, og atriðið sjálft til að færa það.", "Choose an item on the timeline to change it. Drag a picture's right edge to change how long it shows, and the item itself to move it.")).small().color(c_muted()));
        }
    }
    if o.tl.dirty() {
        ui.add_space(14.0);
        ui.separator();
        ui.label(RichText::new(crate::i18n::t("Óvistaðar breytingar", "Unsaved changes")).color(c_orange()));
        for ch in o.tl.changes().into_iter().take(8) {
            ui.label(RichText::new(ch).small().color(c_text()));
        }
    }
}

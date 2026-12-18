//! A file browser laid out like Windows File Explorer: back / forward / up, an address bar
//! with clickable folders, search, a folder tree on the left, a details list with sortable
//! columns (Nafn, Breytt, Tegund, Stærð) or large icons, selection, double-click to open,
//! a right-click menu and a status bar. Used by the content library and the file picker.

use super::*;
use super::images::ImageCache;
use crate::library::{self, ContentItem};
use std::collections::HashSet;

#[derive(Clone, Copy, PartialEq, Default)]
enum ExView {
    #[default]
    Details,
    Icons,
}

#[derive(Clone, Copy, PartialEq, Default)]
enum SortCol {
    #[default]
    Name,
    Date,
    Kind,
    Size,
}

pub(super) enum ExEvent {
    /// A file was double-clicked (or "Opna"/"Velja" in its menu).
    Activate(ContentItem),
    /// "Forskoða" on a picture or video.
    Preview(ContentItem),
    /// "Eyða" on one or several chosen files (always asked about first).
    Delete(Vec<ContentItem>),
    /// "Endurnefna…" on a file.
    Rename(ContentItem),
}

pub(super) struct Explorer {
    pub(super) path: String,
    back: Vec<String>,
    fwd: Vec<String>,
    filter: String,
    /// The chosen items (ids), in the order they were chosen.
    selected: Vec<String>,
    /// Where a Shift-click range starts.
    anchor: Option<String>,
    /// The items as last drawn (for Shift-click ranges and Ctrl+A).
    order: Vec<String>,
    /// "Eyða" was asked for the chosen items this frame.
    delete_asked: bool,
    view: ExView,
    sort: SortCol,
    asc: bool,
    expanded: HashSet<String>,
    /// Files can be dragged out (e.g. onto a presentation); the payload is the ContentItem.
    pub(super) draggable: bool,
    /// Files used by presentations: file id → the presentations' names (a small mark on the
    /// file; it can't be deleted until it is taken out of them).
    pub(super) in_use: std::collections::HashMap<String, Vec<String>>,
}

impl Default for Explorer {
    fn default() -> Self {
        let mut expanded = HashSet::new();
        expanded.insert("\\".to_string());
        Explorer {
            path: "\\".into(),
            back: Vec::new(),
            fwd: Vec::new(),
            filter: String::new(),
            selected: Vec::new(),
            anchor: None,
            order: Vec::new(),
            delete_asked: false,
            view: ExView::Details,
            sort: SortCol::Name,
            asc: true,
            expanded,
            draggable: false,
            in_use: std::collections::HashMap::new(),
        }
    }
}

const ROW_H: f32 = 32.0;
const COL_DATE: f32 = 140.0;
const COL_KIND: f32 = 100.0;
const COL_SIZE: f32 = 86.0;

fn kind_is(c: &ContentItem) -> &str {
    if c.is_folder {
        return crate::i18n::t("Skráamappa", "Folder");
    }
    match c.media.as_str() {
        "Image" => crate::i18n::t("Mynd", "Picture"),
        "Video" => crate::i18n::t("Myndband", "Video"),
        "Audio" => crate::i18n::t("Hljóð", "Audio"),
        "Font" => crate::i18n::t("Letur", "Font"),
        "Text" => crate::i18n::t("Texti", "Text"),
        "WebPage" | "DeviceWebPage" => crate::i18n::t("Vefsíða", "Web page"),
        "" => crate::i18n::t("Skrá", "File"),
        other => other,
    }
}

fn size_is(c: &ContentItem) -> String {
    if c.is_folder {
        return String::new();
    }
    let kb = c.size.div_ceil(1024);
    // Explorer shows sizes in KB with thousands separators.
    let s = kb.to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push('.');
        }
        out.push(ch);
    }
    format!("{out} KB")
}

fn date_is(iso: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(iso)
        .map(|d| d.with_timezone(&chrono::Local).format("%d.%m.%Y %H:%M").to_string())
        .unwrap_or_else(|_| iso.replace('T', " ").chars().take(16).collect())
}

fn folder_name(path: &str) -> String {
    path.split('\\').filter(|p| !p.is_empty()).next_back().unwrap_or(crate::i18n::t("Efnissafn", "Content library")).to_string()
}

/// Paints a small icon for a folder or a file type into `r` (no font glyphs needed).
/// "In use on a screen": a small green screen with a play mark, on a file a presentation shows.
pub(super) fn in_use_mark(p: &egui::Painter, r: egui::Rect) {
    let green = Color32::from_rgb(0x4C, 0xAF, 0x50);
    p.circle_filled(r.center(), r.width() * 0.62, Color32::from_black_alpha(170));
    let screen = egui::Rect::from_center_size(r.center() - Vec2::new(0.0, r.height() * 0.06), Vec2::new(r.width() * 0.86, r.height() * 0.6));
    p.rect_stroke(screen, CornerRadius::same(2), Stroke::new(1.4_f32, green), egui::StrokeKind::Inside);
    let c = screen.center();
    let s = screen.height() * 0.22;
    p.add(egui::Shape::convex_polygon(vec![egui::pos2(c.x - s * 0.7, c.y - s), egui::pos2(c.x + s, c.y), egui::pos2(c.x - s * 0.7, c.y + s)], green, Stroke::NONE));
    p.line_segment([egui::pos2(c.x - screen.width() * 0.2, screen.bottom() + 2.0), egui::pos2(c.x + screen.width() * 0.2, screen.bottom() + 2.0)], Stroke::new(1.4_f32, green));
}

pub(super) fn paint_icon(p: &egui::Painter, r: egui::Rect, kind: &str) {
    let size = r.width();
    let white = Color32::WHITE;
    match kind {
        "Folder" | "FolderOpen" => {
            let tab = egui::Rect::from_min_size(r.min + Vec2::new(0.0, size * 0.1), Vec2::new(r.width() * 0.42, r.height() * 0.22));
            p.rect_filled(tab, CornerRadius::same(2), Color32::from_rgb(220, 160, 30));
            let body = egui::Rect::from_min_max(r.min + Vec2::new(0.0, size * 0.22), r.max - Vec2::new(0.0, size * 0.1));
            p.rect_filled(body, CornerRadius::same(2), Color32::from_rgb(250, 199, 72));
            if kind == "FolderOpen" {
                let front = egui::Rect::from_min_max(body.min + Vec2::new(size * 0.12, size * 0.18), body.max);
                p.rect_filled(front, CornerRadius::same(2), Color32::from_rgb(255, 214, 110));
            }
        }
        "Image" => {
            p.rect_filled(r, CornerRadius::same(3), Color32::from_rgb(56, 132, 230));
            let b = r.shrink(size * 0.16);
            p.add(egui::Shape::convex_polygon(
                vec![egui::pos2(b.left(), b.bottom()), egui::pos2(b.left() + b.width() * 0.4, b.top() + b.height() * 0.35), egui::pos2(b.right(), b.bottom())],
                white,
                Stroke::NONE,
            ));
            p.circle_filled(egui::pos2(b.right() - b.width() * 0.2, b.top() + b.height() * 0.2), size * 0.08, white);
        }
        "Video" => {
            p.rect_filled(r, CornerRadius::same(3), Color32::from_rgb(140, 82, 220));
            let c = r.center();
            let s = size * 0.2;
            p.add(egui::Shape::convex_polygon(vec![egui::pos2(c.x - s * 0.8, c.y - s), egui::pos2(c.x + s, c.y), egui::pos2(c.x - s * 0.8, c.y + s)], white, Stroke::NONE));
        }
        "Audio" => {
            p.rect_filled(r, CornerRadius::same(3), Color32::from_rgb(30, 160, 110));
            let c = r.center();
            p.circle_filled(egui::pos2(c.x - size * 0.08, c.y + size * 0.14), size * 0.1, white);
            p.line_segment([egui::pos2(c.x, c.y + size * 0.14), egui::pos2(c.x, c.y - size * 0.2)], Stroke::new(size * 0.07, white));
            p.line_segment([egui::pos2(c.x, c.y - size * 0.2), egui::pos2(c.x + size * 0.17, c.y - size * 0.1)], Stroke::new(size * 0.07, white));
        }
        "Group" => {
            // A screen group: two screens side by side.
            let w = r.width() * 0.46;
            let h = r.height() * 0.36;
            for (dx, dy) in [(0.0, 0.18), (0.5, 0.40)] {
                let s = egui::Rect::from_min_size(r.min + Vec2::new(r.width() * dx + r.width() * 0.02, r.height() * dy), Vec2::new(w, h));
                p.rect_filled(s, CornerRadius::same(2), Color32::from_rgb(64, 125, 245));
                p.rect_filled(s.shrink(size * 0.04), CornerRadius::same(1), Color32::from_rgb(150, 190, 255));
            }
        }
        "Presentation" => {
            p.rect_filled(r.shrink2(Vec2::new(0.0, size * 0.12)), CornerRadius::same(3), Color32::from_rgb(232, 110, 60));
            let c = r.center();
            let s = size * 0.17;
            p.add(egui::Shape::convex_polygon(vec![egui::pos2(c.x - s * 0.7, c.y - s), egui::pos2(c.x + s, c.y), egui::pos2(c.x - s * 0.7, c.y + s)], white, Stroke::NONE));
        }
        "Library" => {
            p.rect_filled(r.shrink(size * 0.05), CornerRadius::same(3), c_accent());
            let b = r.shrink(size * 0.25);
            p.rect_stroke(b, CornerRadius::same(1), Stroke::new(size * 0.07, white), egui::StrokeKind::Middle);
        }
        _ => {
            p.rect_filled(r.shrink2(Vec2::new(size * 0.12, 0.0)), CornerRadius::same(2), Color32::from_rgb(200, 206, 216));
            for k in 0..3 {
                let y = r.top() + r.height() * (0.35 + 0.18 * k as f32);
                p.line_segment([egui::pos2(r.left() + r.width() * 0.3, y), egui::pos2(r.right() - r.width() * 0.3, y)], Stroke::new(size * 0.05, Color32::from_rgb(110, 118, 135)));
            }
        }
    }
}

/// The item's own picture (BSN thumbnail, or the image itself) when loaded; its icon until then.
pub(super) fn paint_item(p: &egui::Painter, r: egui::Rect, c: &ContentItem, images: &mut ImageCache, max: u32) {
    if !c.is_folder && (c.media == "Image" || c.media == "Video") {
        let url = if !c.thumb_url.is_empty() { c.thumb_url.as_str() } else if c.media == "Image" { c.file_url.as_str() } else { "" };
        if let Some(t) = images.get(url, max) {
            p.rect_filled(r, CornerRadius::same(2), Color32::from_rgb(18, 20, 26));
            let f = super::images::paint_fit(p, r, &t);
            p.rect_stroke(f, CornerRadius::same(1), Stroke::new(1.0_f32, Color32::from_black_alpha(90)), egui::StrokeKind::Inside);
            if c.media == "Video" {
                let ctr = f.center();
                let s = (f.height() * 0.22).clamp(4.0, 16.0);
                p.circle_filled(ctr, s * 1.3, Color32::from_black_alpha(150));
                p.add(egui::Shape::convex_polygon(
                    vec![egui::pos2(ctr.x - s * 0.5, ctr.y - s * 0.7), egui::pos2(ctr.x + s * 0.8, ctr.y), egui::pos2(ctr.x - s * 0.5, ctr.y + s * 0.7)],
                    Color32::WHITE,
                    Stroke::NONE,
                ));
            }
            return;
        }
    }
    let side = r.height().min(r.width());
    paint_icon(p, egui::Rect::from_center_size(r.center(), Vec2::splat(side)), icon_kind(c));
}

fn icon_kind(c: &ContentItem) -> &str {
    if c.is_folder {
        "Folder"
    } else {
        &c.media
    }
}

impl Explorer {
    pub(super) fn go(&mut self, p: String) {
        let p = library::norm_path(&p);
        if p != self.path {
            self.back.push(std::mem::replace(&mut self.path, p.clone()));
            self.fwd.clear();
        }
        self.selected.clear();
        self.filter.clear();
        self.expand_to(&p);
    }

    fn expand_to(&mut self, p: &str) {
        let parts: Vec<&str> = p.split('\\').filter(|x| !x.is_empty()).collect();
        self.expanded.insert("\\".into());
        for i in 1..=parts.len() {
            self.expanded.insert(library::norm_path(&parts[..i].join("\\")));
        }
    }

    /// The item chosen last (the one a single-choice dialog uses).
    pub(super) fn selected_item<'a>(&self, items: &'a [ContentItem]) -> Option<&'a ContentItem> {
        let id = self.selected.last()?;
        items.iter().find(|c| &c.id == id)
    }

    /// Every chosen item, in the order they were chosen.
    pub(super) fn selected_items<'a>(&self, items: &'a [ContentItem]) -> Vec<&'a ContentItem> {
        self.selected.iter().filter_map(|id| items.iter().find(|c| &c.id == id)).collect()
    }

    fn is_selected(&self, id: &str) -> bool {
        self.selected.iter().any(|s| s == id)
    }

    /// A click: on its own it chooses one item, Ctrl adds or takes it away, Shift chooses
    /// everything from the last chosen item to this one (as in Explorer).
    fn click_select(&mut self, id: &str, ctrl: bool, shift: bool) {
        if ctrl {
            if let Some(i) = self.selected.iter().position(|s| s == id) {
                self.selected.remove(i);
            } else {
                self.selected.push(id.to_string());
            }
            self.anchor = Some(id.to_string());
        } else if shift {
            let a = self.anchor.as_ref().and_then(|a| self.order.iter().position(|x| x == a));
            let b = self.order.iter().position(|x| x == id);
            match (a, b) {
                (Some(a), Some(b)) => self.selected = self.order[a.min(b)..=a.max(b)].to_vec(),
                _ => {
                    self.selected = vec![id.to_string()];
                    self.anchor = Some(id.to_string());
                }
            }
        } else {
            self.selected = vec![id.to_string()];
            self.anchor = Some(id.to_string());
        }
    }

    fn visible<'a>(&self, items: &'a [ContentItem], only_media: Option<&str>) -> Vec<&'a ContentItem> {
        let f = self.filter.to_lowercase();
        let ok_media = |c: &ContentItem| c.is_folder || only_media.is_none_or(|m| c.media == m);
        let mut v: Vec<&ContentItem> = if f.is_empty() {
            items.iter().filter(|c| c.folder == self.path && ok_media(c)).collect()
        } else {
            // Explorer searches the open folder and everything below it.
            items.iter().filter(|c| c.folder.starts_with(&self.path) && c.name.to_lowercase().contains(&f) && ok_media(c)).collect()
        };
        v.sort_by(|a, b| {
            let o = match self.sort {
                SortCol::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
                SortCol::Date => a.uploaded.cmp(&b.uploaded),
                SortCol::Kind => kind_is(a).cmp(kind_is(b)),
                SortCol::Size => a.size.cmp(&b.size),
            };
            let o = if self.asc { o } else { o.reverse() };
            // Folders always come first, as in Explorer.
            b.is_folder.cmp(&a.is_folder).then(o)
        });
        v
    }

    /// Draws the whole browser in `height` points; returns what the person did.
    pub(super) fn show(&mut self, ui: &mut egui::Ui, salt: &str, items: &[ContentItem], only_media: Option<&str>, can_delete: bool, height: f32, images: &mut ImageCache) -> Option<ExEvent> {
        let mut event = None;
        let mut nav: Option<String> = None;
        self.expand_to(&self.path.clone());

        // ---- toolbar: ← → ↑ | address bar | view | search ----
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let nav_btn = |ui: &mut egui::Ui, t: &str, on: bool, tip: &str| {
                ui.add_enabled(on, egui::Button::new(RichText::new(t).size(15.0)).frame(false).min_size(Vec2::new(30.0, 30.0))).on_hover_text(tip)
            };
            if nav_btn(ui, "⬅", !self.back.is_empty(), crate::i18n::t("Til baka", "Back")).clicked() {
                if let Some(p) = self.back.pop() {
                    self.fwd.push(std::mem::replace(&mut self.path, p));
                    self.selected.clear();
                }
            }
            if nav_btn(ui, "➡", !self.fwd.is_empty(), crate::i18n::t("Áfram", "Forward")).clicked() {
                if let Some(p) = self.fwd.pop() {
                    self.back.push(std::mem::replace(&mut self.path, p));
                    self.selected.clear();
                }
            }
            let parts: Vec<String> = self.path.split('\\').filter(|p| !p.is_empty()).map(String::from).collect();
            if nav_btn(ui, "⬆", !parts.is_empty(), crate::i18n::t("Upp um eina möppu", "Up one folder")).clicked() {
                nav = Some(parts[..parts.len().saturating_sub(1)].join("\\"));
            }
            ui.add_space(4.0);
            let search_w = 230.0;
            let view_w = 110.0;
            let addr_w = (ui.available_width() - search_w - view_w - 16.0).max(200.0);
            egui::Frame::new()
                .fill(c_choice())
                .stroke(Stroke::new(1.0_f32, c_border()))
                .corner_radius(CornerRadius::same(4))
                .inner_margin(egui::Margin::symmetric(8, 4))
                .show(ui, |ui| {
                    ui.set_width(addr_w - 18.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        let (r, _) = ui.allocate_exact_size(Vec2::splat(18.0), egui::Sense::hover());
                        paint_icon(ui.painter(), r, "Library");
                        let crumb = |ui: &mut egui::Ui, t: &str| ui.add(egui::Button::new(RichText::new(t).color(c_text())).frame(false));
                        ui.label(RichText::new("›").color(c_muted()));
                        if crumb(ui, crate::i18n::t("Efnissafn", "Content library")).clicked() {
                            nav = Some("\\".into());
                        }
                        for (i, p) in parts.iter().enumerate() {
                            ui.label(RichText::new("›").color(c_muted()));
                            if crumb(ui, p).clicked() {
                                nav = Some(parts[..=i].join("\\"));
                            }
                        }
                    });
                });
            ui.add_space(4.0);
            for (v, t) in [(ExView::Details, crate::i18n::t("Listi", "List")), (ExView::Icons, crate::i18n::t("Tákn", "Icons"))] {
                if ui.add(egui::Button::new(t).selected(self.view == v)).on_hover_text(if v == ExView::Details { crate::i18n::t("Nánar (dálkar)", "Details (columns)") } else { crate::i18n::t("Stór tákn", "Large icons") }).clicked() {
                    self.view = v;
                }
            }
            ui.add_space(4.0);
            let hint = crate::tf!("Leita í {}", "Search {}", folder_name(&self.path));
            ui.add_sized([search_w, 30.0], egui::TextEdit::singleline(&mut self.filter).hint_text(hint));
        });
        ui.add_space(4.0);

        let shown = self.visible(items, only_media);
        self.order = shown.iter().map(|c| c.id.clone()).collect();
        // chosen items that are no longer shown (another folder, a search) don't stay chosen
        let order = &self.order;
        self.selected.retain(|id| order.contains(id));
        let body_h = (height - 80.0).max(200.0);
        let area_top = ui.cursor().top();

        // ---- body: tree | list ----
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            // Navigation pane
            // The folder tree only when there is room for it (narrow side panels show the list only).
            let tree_w = if ui.available_width() < 700.0 { 0.0 } else { 220.0 };
            if tree_w > 0.0 {
                ui.allocate_ui_with_layout(Vec2::new(tree_w, body_h), Layout::top_down(Align::Min), |ui| {
                    ui.set_min_size(Vec2::new(tree_w, body_h));
                    egui::ScrollArea::vertical().id_salt((salt, "tree")).max_height(body_h).auto_shrink([false, false]).show(ui, |ui| {
                        self.tree(ui, items, "\\", crate::i18n::t("Efnissafn", "Content library"), 0, &mut nav);
                    });
                });
                let (sep, _) = ui.allocate_exact_size(Vec2::new(9.0, body_h), egui::Sense::hover());
                ui.painter().line_segment([sep.center_top(), sep.center_bottom()], Stroke::new(1.0_f32, c_border()));
            }

            // Contents pane
            let w = ui.available_width();
            ui.allocate_ui_with_layout(Vec2::new(w, body_h), Layout::top_down(Align::Min), |ui| {
                ui.set_min_size(Vec2::new(w, body_h));
                match self.view {
                    ExView::Details => {
                        self.header(ui);
                        egui::ScrollArea::vertical().id_salt((salt, "list")).max_height(body_h - ROW_H).auto_shrink([false, false]).show(ui, |ui| {
                            for c in &shown {
                                self.row(ui, c, can_delete, &mut nav, &mut event, images);
                            }
                            self.empty_note(ui, shown.is_empty(), items.is_empty());
                        });
                    }
                    ExView::Icons => {
                        egui::ScrollArea::vertical().id_salt((salt, "icons")).max_height(body_h).auto_shrink([false, false]).show(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                                for c in &shown {
                                    self.tile(ui, c, can_delete, &mut nav, &mut event, images);
                                }
                            });
                            self.empty_note(ui, shown.is_empty(), items.is_empty());
                        });
                    }
                }
            });
        });

        // Keys while the pointer is over the browser: Delete, Ctrl+A, Esc.
        let area = egui::Rect::from_min_max(egui::pos2(ui.max_rect().left(), area_top), egui::pos2(ui.max_rect().right(), ui.cursor().top()));
        let hovered = ui.ctx().pointer_hover_pos().is_some_and(|p| area.contains(p));
        if hovered && !ui.ctx().wants_keyboard_input() {
            let (del, all, esc) = ui.input(|i| (i.key_pressed(egui::Key::Delete), i.modifiers.command && i.key_pressed(egui::Key::A), i.key_pressed(egui::Key::Escape)));
            if del && can_delete && !self.selected.is_empty() {
                self.delete_asked = true;
            }
            if all {
                self.selected = shown.iter().filter(|c| !c.is_folder).map(|c| c.id.clone()).collect();
            }
            if esc {
                self.selected.clear();
            }
        }

        // ---- status bar ----
        ui.separator();
        let chosen: Vec<&ContentItem> = self.selected_items(items);
        let chosen_files: Vec<&ContentItem> = chosen.iter().copied().filter(|c| !c.is_folder).collect();
        ui.horizontal(|ui| {
            let n = shown.len();
            let mut t = crate::tf!("{n} atriði", "{n} items");
            match chosen.len() {
                0 => {}
                1 => t.push_str(&crate::tf!("   1 atriði valið{}", "   1 item chosen{}", if chosen[0].is_folder { String::new() } else { format!("   {}", size_is(chosen[0])) })),
                k => {
                    let bytes: u64 = chosen_files.iter().map(|c| c.size).sum();
                    t.push_str(&crate::tf!("   {k} atriði valin   {}", "   {k} items chosen   {}", super::library_ui::size_text(bytes)));
                }
            }
            if !self.filter.is_empty() {
                t.push_str(crate::i18n::t("   (leitarniðurstöður)", "   (search results)"));
            }
            ui.label(RichText::new(t).size(12.5).color(c_muted()));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if can_delete && !chosen_files.is_empty() {
                    let label = if chosen_files.len() > 1 { crate::tf!("🗑  Eyða {}…", "🗑  Delete {}…", chosen_files.len()) } else { crate::i18n::t("🗑  Eyða…", "🗑  Delete…").to_string() };
                    if ui.add(egui::Button::new(RichText::new(label).size(13.0).color(c_red()))).on_hover_text(crate::i18n::t("Eyða völdum skrám úr efnissafninu (spurt fyrst). Ctrl/Shift + smellur velur fleiri.", "Delete the chosen files from the content library (asks first). Ctrl/Shift + click chooses more.")).clicked() {
                        self.delete_asked = true;
                    }
                }
                if let [c] = chosen.as_slice() {
                    if !c.is_folder && (c.media == "Image" || c.media == "Video") && ui.add(egui::Button::new(RichText::new(crate::i18n::t("👁  Forskoða", "👁  Preview")).size(13.0))).clicked() {
                        event = Some(ExEvent::Preview((*c).clone()));
                    }
                }
            });
        });

        if std::mem::take(&mut self.delete_asked) {
            let files: Vec<ContentItem> = self.selected_items(items).into_iter().filter(|c| !c.is_folder).cloned().collect();
            if !files.is_empty() {
                event = Some(ExEvent::Delete(files));
            }
        }
        if let Some(p) = nav {
            self.go(p);
        }
        event
    }

    fn empty_note(&self, ui: &mut egui::Ui, empty: bool, all_empty: bool) {
        if empty {
            ui.add_space(20.0);
            ui.vertical_centered(|ui| {
                let t = if !self.filter.is_empty() {
                    crate::i18n::t("Engin atriði passa við leitina.", "No items match the search.")
                } else if all_empty {
                    crate::i18n::t("Efnissafnið er tómt.", "The content library is empty.")
                } else {
                    crate::i18n::t("Þessi mappa er tóm.", "This folder is empty.")
                };
                ui.label(RichText::new(t).color(c_muted()));
            });
        }
    }

    fn tree(&mut self, ui: &mut egui::Ui, items: &[ContentItem], path: &str, name: &str, depth: usize, nav: &mut Option<String>) {
        let mut children: Vec<&ContentItem> = items.iter().filter(|c| c.is_folder && c.folder == path).collect();
        children.sort_by_key(|c| c.name.to_lowercase());
        let open = self.expanded.contains(path);
        let current = self.path == path;
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 24.0), egui::Sense::click());
        let p = ui.painter();
        if current {
            p.rect_filled(rect, CornerRadius::same(3), c_accent_soft());
        } else if resp.hovered() {
            p.rect_filled(rect, CornerRadius::same(3), c_neutral_soft());
        }
        let x0 = rect.left() + 4.0 + depth as f32 * 14.0;
        let arrow = egui::Rect::from_min_size(egui::pos2(x0, rect.top()), Vec2::new(14.0, rect.height()));
        if !children.is_empty() {
            let c = arrow.center();
            let s = 3.5;
            let pts = if open {
                vec![egui::pos2(c.x - s, c.y - s * 0.6), egui::pos2(c.x + s, c.y - s * 0.6), egui::pos2(c.x, c.y + s * 0.8)]
            } else {
                vec![egui::pos2(c.x - s * 0.6, c.y - s), egui::pos2(c.x + s * 0.8, c.y), egui::pos2(c.x - s * 0.6, c.y + s)]
            };
            p.add(egui::Shape::convex_polygon(pts, c_muted(), Stroke::NONE));
        }
        let icon = egui::Rect::from_min_size(egui::pos2(x0 + 16.0, rect.center().y - 8.0), Vec2::splat(16.0));
        paint_icon(p, icon, if depth == 0 { "Library" } else if current { "FolderOpen" } else { "Folder" });
        let text_rect = egui::Rect::from_min_max(egui::pos2(icon.right() + 6.0, rect.top()), rect.right_bottom());
        ui.painter_at(text_rect).text(
            egui::pos2(text_rect.left(), rect.center().y),
            egui::Align2::LEFT_CENTER,
            name,
            egui::FontId::proportional(14.0),
            if current { c_accent_text() } else { c_text() },
        );
        if resp.clicked() {
            let on_arrow = resp.interact_pointer_pos().map(|q| arrow.expand(2.0).contains(q)).unwrap_or(false);
            if on_arrow && !children.is_empty() {
                if open {
                    self.expanded.remove(path);
                } else {
                    self.expanded.insert(path.to_string());
                }
            } else {
                *nav = Some(path.to_string());
            }
        }
        if open {
            for c in children {
                let inner = c.inner_path();
                self.tree(ui, items, &inner, &c.name, depth + 1, nav);
            }
        }
    }

    fn header(&mut self, ui: &mut egui::Ui) {
        let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), ROW_H), egui::Sense::hover());
        let cols = self.columns(rect);
        let names = [(SortCol::Name, crate::i18n::t("Nafn", "Name")), (SortCol::Date, crate::i18n::t("Breytt", "Modified")), (SortCol::Kind, crate::i18n::t("Tegund", "Type")), (SortCol::Size, crate::i18n::t("Stærð", "Size"))];
        for (i, (col, label)) in names.iter().enumerate() {
            let r = cols[i];
            let resp = ui.interact(r, ui.id().with(("hdr", i)), egui::Sense::click());
            if resp.hovered() {
                ui.painter().rect_filled(r, CornerRadius::same(2), c_neutral_soft());
            }
            let mut t = label.to_string();
            if self.sort == *col {
                t.push_str(if self.asc { "  ⏶" } else { "  ⏷" });
            }
            let align = if *col == SortCol::Size { egui::Align2::RIGHT_CENTER } else { egui::Align2::LEFT_CENTER };
            let pos = if *col == SortCol::Size { egui::pos2(r.right() - 8.0, r.center().y) } else { egui::pos2(r.left() + 6.0, r.center().y) };
            ui.painter_at(r).text(pos, align, t, egui::FontId::proportional(13.5), c_muted());
            if i > 0 {
                ui.painter().line_segment([r.left_top() + Vec2::new(0.0, 5.0), r.left_bottom() - Vec2::new(0.0, 5.0)], Stroke::new(1.0_f32, c_border()));
            }
            if resp.clicked() {
                if self.sort == *col {
                    self.asc = !self.asc;
                } else {
                    self.sort = *col;
                    self.asc = true;
                }
            }
        }
        ui.painter().line_segment([rect.left_bottom(), rect.right_bottom()], Stroke::new(1.0_f32, c_border()));
    }

    fn columns(&self, rect: egui::Rect) -> [egui::Rect; 4] {
        // Narrow lists keep only Nafn and Stærð.
        let narrow = rect.width() < 560.0;
        let size_l = rect.right() - COL_SIZE;
        let kind_l = if narrow { size_l } else { size_l - COL_KIND };
        let date_l = if narrow { kind_l } else { kind_l - COL_DATE };
        let (t, b) = (rect.top(), rect.bottom());
        [
            egui::Rect::from_min_max(egui::pos2(rect.left(), t), egui::pos2(date_l, b)),
            egui::Rect::from_min_max(egui::pos2(date_l, t), egui::pos2(kind_l, b)),
            egui::Rect::from_min_max(egui::pos2(kind_l, t), egui::pos2(size_l, b)),
            egui::Rect::from_min_max(egui::pos2(size_l, t), egui::pos2(rect.right(), b)),
        ]
    }

    fn row(&mut self, ui: &mut egui::Ui, c: &ContentItem, can_delete: bool, nav: &mut Option<String>, event: &mut Option<ExEvent>, images: &mut ImageCache) {
        let sense = if self.draggable && !c.is_folder { egui::Sense::click_and_drag() } else { egui::Sense::click() };
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), ROW_H), sense);
        let sel = self.is_selected(&c.id);
        let p = ui.painter();
        if sel {
            p.rect_filled(rect, CornerRadius::same(2), c_accent_soft());
            p.rect_stroke(rect, CornerRadius::same(2), Stroke::new(1.0_f32, c_accent()), egui::StrokeKind::Inside);
        } else if resp.hovered() {
            p.rect_filled(rect, CornerRadius::same(2), c_neutral_soft());
        }
        let cols = self.columns(rect);
        let icon = egui::Rect::from_min_size(egui::pos2(cols[0].left() + 6.0, rect.center().y - 13.0), Vec2::new(36.0, 26.0));
        paint_item(p, icon, c, images, 96);
        let name_r = egui::Rect::from_min_max(egui::pos2(icon.right() + 8.0, rect.top()), egui::pos2(cols[0].right() - 6.0, rect.bottom()));
        let mut name = c.name.clone();
        if !self.filter.is_empty() && c.folder != self.path {
            name = format!("{name}   ({})", c.folder.trim_matches('\\').replace('\\', " › "));
        }
        let font = egui::FontId::proportional(14.0);
        let name_end = ui.painter_at(name_r).text(egui::pos2(name_r.left(), rect.center().y), egui::Align2::LEFT_CENTER, name, font.clone(), c_text()).right();
        // in use by a presentation: a small screen after the name
        if self.in_use.contains_key(&c.id) {
            let r = egui::Rect::from_min_size(egui::pos2((name_end + 8.0).min(name_r.right() - 16.0), rect.center().y - 7.0), Vec2::splat(14.0));
            in_use_mark(ui.painter(), r);
        }
        let small = egui::FontId::proportional(13.0);
        ui.painter_at(cols[1]).text(egui::pos2(cols[1].left() + 6.0, rect.center().y), egui::Align2::LEFT_CENTER, date_is(&c.uploaded), small.clone(), c_muted());
        ui.painter_at(cols[2]).text(egui::pos2(cols[2].left() + 6.0, rect.center().y), egui::Align2::LEFT_CENTER, kind_is(c), small.clone(), c_muted());
        ui.painter_at(cols[3]).text(egui::pos2(cols[3].right() - 8.0, rect.center().y), egui::Align2::RIGHT_CENTER, size_is(c), small, c_muted());
        let resp = resp.on_hover_text(self.hover_for(c));
        self.interact(&resp, c, can_delete, nav, event);
    }

    fn tile(&mut self, ui: &mut egui::Ui, c: &ContentItem, can_delete: bool, nav: &mut Option<String>, event: &mut Option<ExEvent>, images: &mut ImageCache) {
        let sense = if self.draggable && !c.is_folder { egui::Sense::click_and_drag() } else { egui::Sense::click() };
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(132.0, 126.0), sense);
        let sel = self.is_selected(&c.id);
        let p = ui.painter();
        if sel {
            p.rect_filled(rect, CornerRadius::same(4), c_accent_soft());
            p.rect_stroke(rect, CornerRadius::same(4), Stroke::new(1.0_f32, c_accent()), egui::StrokeKind::Inside);
        } else if resp.hovered() {
            p.rect_filled(rect, CornerRadius::same(4), c_neutral_soft());
        }
        let icon = egui::Rect::from_center_size(egui::pos2(rect.center().x, rect.top() + 44.0), Vec2::new(116.0, 76.0));
        if c.is_folder || (c.thumb_url.is_empty() && c.file_url.is_empty()) {
            paint_icon(p, egui::Rect::from_center_size(icon.center(), Vec2::splat(56.0)), icon_kind(c));
        } else {
            paint_item(p, icon, c, images, 256);
        }
        if self.in_use.contains_key(&c.id) {
            in_use_mark(ui.painter(), egui::Rect::from_min_size(egui::pos2(icon.right() - 18.0, icon.top() + 4.0), Vec2::splat(16.0)));
        }
        let galley = ui.painter().layout(c.name.clone(), egui::FontId::proportional(12.5), c_text(), rect.width() - 8.0);
        let text_pos = egui::pos2(rect.center().x - galley.size().x / 2.0, rect.top() + 88.0);
        ui.painter_at(rect.shrink(2.0)).galley(text_pos, galley, c_text());
        let resp = resp.on_hover_text(self.hover_for(c));
        self.interact(&resp, c, can_delete, nav, event);
    }

    /// The tooltip of a file: its name, and which presentations use it.
    fn hover_for(&self, c: &ContentItem) -> String {
        match self.in_use.get(&c.id) {
            Some(p) => crate::tf!("{}\nÍ notkun í: {}", "{}\nIn use in: {}", c.name, p.join(", ")),
            None => c.name.clone(),
        }
    }

    fn interact(&mut self, resp: &egui::Response, c: &ContentItem, can_delete: bool, nav: &mut Option<String>, event: &mut Option<ExEvent>) {
        if resp.clicked() {
            let m = resp.ctx.input(|i| i.modifiers);
            self.click_select(&c.id, m.command, m.shift);
        }
        if self.draggable && !c.is_folder && resp.drag_started() {
            if !self.is_selected(&c.id) {
                self.selected = vec![c.id.clone()];
                self.anchor = Some(c.id.clone());
            }
            egui::DragAndDrop::set_payload(&resp.ctx, c.clone());
        }
        if resp.double_clicked() {
            if c.is_folder {
                *nav = Some(c.inner_path());
            } else {
                *event = Some(ExEvent::Activate(c.clone()));
            }
        }
        if resp.secondary_clicked() && !self.is_selected(&c.id) {
            // right-click outside the chosen items chooses just this one
            self.selected = vec![c.id.clone()];
            self.anchor = Some(c.id.clone());
        }
        let many = self.selected.len();
        resp.context_menu(|ui| {
            if (c.media == "Image" || c.media == "Video") && !c.is_folder && ui.button(crate::i18n::t("👁  Forskoða", "👁  Preview")).clicked() {
                *event = Some(ExEvent::Preview(c.clone()));
                ui.close_menu();
            }
            if ui.button(if c.is_folder { crate::i18n::t("Opna", "Open") } else { crate::i18n::t("Velja / opna", "Choose / open") }).clicked() {
                if c.is_folder {
                    *nav = Some(c.inner_path());
                } else {
                    *event = Some(ExEvent::Activate(c.clone()));
                }
                ui.close_menu();
            }
            if !c.is_folder && ui.button(crate::i18n::t("✏  Endurnefna…", "✏  Rename…")).clicked() {
                *event = Some(ExEvent::Rename(c.clone()));
                ui.close_menu();
            }
            if can_delete && !c.is_folder {
                let label = if many > 1 { crate::tf!("🗑  Eyða {many} völdum…", "🗑  Delete {many} chosen…") } else { crate::i18n::t("🗑  Eyða…", "🗑  Delete…").to_string() };
                // a file a presentation shows can't be deleted: it is taken out of it first
                let used = self.in_use.get(&c.id).cloned();
                let r = ui.add_enabled(used.is_none() || many > 1, egui::Button::new(label));
                let r = match &used {
                    Some(p) => r.on_disabled_hover_text(crate::tf!(
                        "Í notkun í kynningunni: {}. Taktu skrána fyrst út úr henni.",
                        "In use in the presentation: {}. Take the file out of it first.",
                        p.join(", ")
                    )),
                    None => r,
                };
                if r.clicked() {
                    // the ids are turned into items (and folders left out) by the caller of show()
                    self.delete_asked = true;
                    ui.close_menu();
                }
            }
            if !c.is_folder {
                // (several chosen with Ctrl/Shift + click; see click_select)
                ui.separator();
                ui.label(RichText::new(format!("{} · {}", kind_is(c), size_is(c))).size(12.5).color(c_muted()));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choosing_several_like_explorer() {
        let mut e = Explorer::default();
        e.order = ["a", "b", "c", "d", "e"].iter().map(|s| s.to_string()).collect();
        e.click_select("b", false, false);
        assert_eq!(e.selected, vec!["b"]);
        e.click_select("d", false, true); // Shift: b..d
        assert_eq!(e.selected, vec!["b", "c", "d"]);
        e.click_select("c", true, false); // Ctrl takes c away
        assert_eq!(e.selected, vec!["b", "d"]);
        e.click_select("a", true, false); // Ctrl adds a
        assert_eq!(e.selected, vec!["b", "d", "a"]);
        e.click_select("e", false, true); // Shift from the last Ctrl-click: a..e
        assert_eq!(e.selected, vec!["a", "b", "c", "d", "e"]);
        e.click_select("c", false, false);
        assert_eq!(e.selected, vec!["c"]);
    }
}
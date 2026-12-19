//! The schedule page and the presentation list, laid out like the file browser: lists you
//! click, search and drag from, instead of drop-down menus (child of library_ui).
//!
//! Tímaáætlun: screen groups on the left (with what each is playing now), the chosen group's
//! week and its entries in the middle, the presentations on the right — drag one onto the
//! week (or double-click it) and say when it should play.

use super::*;
use chrono::Timelike;

const ROW: f32 = 46.0;

/// A colour per schedule entry, the same in the week view and the list.
pub(super) fn entry_color(k: usize) -> Color32 {
    const P: [(u8, u8, u8); 8] = [(64, 125, 245), (32, 165, 95), (235, 145, 45), (170, 90, 230), (230, 80, 120), (40, 170, 190), (200, 170, 40), (120, 140, 170)];
    let (r, g, b) = P[k % P.len()];
    Color32::from_rgb(r, g, b)
}

/// One row of a list, drawn like the file browser's rows: icon, title, a second line, and a
/// right-hand note. Returns the row's response (click, double-click, drag).
fn list_row(ui: &mut egui::Ui, selected: bool, kind: &str, title: &str, sub: &str, right: &str, sense: egui::Sense) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), ROW), sense);
    let p = ui.painter();
    if selected {
        p.rect_filled(rect, CornerRadius::same(4), c_accent_soft());
        p.rect_stroke(rect, CornerRadius::same(4), Stroke::new(1.0_f32, c_accent()), egui::StrokeKind::Inside);
    } else if resp.hovered() {
        p.rect_filled(rect, CornerRadius::same(4), c_neutral_soft());
    }
    let icon = egui::Rect::from_min_size(egui::pos2(rect.left() + 8.0, rect.center().y - 14.0), Vec2::splat(28.0));
    paint_icon(p, icon, kind);
    let right_w = if right.is_empty() { 0.0 } else { 72.0 };
    let text = egui::Rect::from_min_max(egui::pos2(icon.right() + 10.0, rect.top()), egui::pos2(rect.right() - right_w - 6.0, rect.bottom()));
    let tp = ui.painter_at(text);
    tp.text(egui::pos2(text.left(), rect.top() + 15.0), egui::Align2::LEFT_CENTER, title, egui::FontId::proportional(14.5), if selected { c_accent_text() } else { c_text() });
    tp.text(egui::pos2(text.left(), rect.top() + 33.0), egui::Align2::LEFT_CENTER, sub, egui::FontId::proportional(12.5), c_muted());
    if !right.is_empty() {
        let rr = egui::Rect::from_min_max(egui::pos2(rect.right() - right_w, rect.top()), rect.right_bottom());
        ui.painter_at(rr).text(egui::pos2(rr.right() - 8.0, rect.center().y), egui::Align2::RIGHT_CENTER, right, egui::FontId::proportional(12.5), c_muted());
    }
    resp.on_hover_text(title.to_string())
}

fn search_box(ui: &mut egui::Ui, text: &mut String, hint: &str) {
    ui.add_sized([ui.available_width(), 30.0], egui::TextEdit::singleline(text).hint_text(hint));
}

/// Minutes from the "HH:MM:SS" start time of an entry.
pub(super) fn start_minutes(e: &Value) -> u32 {
    let s = e.get("startTime").and_then(|x| x.as_str()).unwrap_or("00:00:00");
    parse_hm(&s[..s.len().min(5)]).unwrap_or(0)
}

fn local_date(e: &Value, key: &str) -> Option<NaiveDate> {
    let s = e.get(key).and_then(|x| x.as_str())?;
    chrono::DateTime::parse_from_rfc3339(s)
        .map(|d| d.with_timezone(&chrono::Local).date_naive())
        .ok()
        .or_else(|| NaiveDate::parse_from_str(&s[..s.len().min(10)], "%Y-%m-%d").ok())
}

/// Whether an entry plays on `day` (and from which minute, for how long).
pub(super) fn plays_on(e: &Value, day: NaiveDate) -> Option<(u32, u32)> {
    let start = start_minutes(e);
    let dur = library::duration_minutes(e.get("duration").and_then(|x| x.as_str()).unwrap_or("1.00:00:00"));
    if e.get("isRecurrent").and_then(|x| x.as_bool()).unwrap_or(false) {
        let mask = library::days_mask(e.get("daysOfWeek").and_then(|x| x.as_str()).unwrap_or("EveryDay"));
        if mask & (1 << day.weekday().num_days_from_sunday()) == 0 {
            return None;
        }
        if local_date(e, "recurrenceStartDate").is_some_and(|s| day < s) || local_date(e, "recurrenceEndDate").is_some_and(|en| day > en) {
            return None;
        }
        Some((start, dur))
    } else {
        (local_date(e, "eventDate") == Some(day)).then_some((start, dur))
    }
}

/// The entry playing now: entries that "grípa inn í" win, otherwise the first that plays.
pub(super) fn playing_now(schedule: &[Value]) -> Option<usize> {
    let now = chrono::Local::now();
    let today = now.date_naive();
    let m = now.hour() * 60 + now.minute();
    let on: Vec<usize> = schedule
        .iter()
        .enumerate()
        .filter(|(_, e)| plays_on(e, today).is_some_and(|(s, d)| m >= s && m < s + d))
        .map(|(k, _)| k)
        .collect();
    on.iter().copied().find(|k| schedule[*k].get("interruptScheduling").and_then(|x| x.as_bool()).unwrap_or(false)).or(on.first().copied())
}

impl App {
    // ---------- Kynningar: the list ----------

    /// The presentations as tiles. `merged`: beside the list of screens, where a tile can be
    /// dragged onto a screen.
    pub(super) fn presentation_list_view(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, merged: bool) {
        let mut new_pres = false;
        let mut save_all = false;
        // presentations left with unsaved changes: "Vista og birta allt" publishes them
        let pending = self.lib.stash.len();
        let pending_busy = self.lib.stash.iter().any(|o| o.saving);
        let stashed: Vec<String> = self.lib.stash.iter().map(|o| o.id.clone()).collect();
        let save_all_btn = |ui: &mut egui::Ui, save_all: &mut bool| {
            let label = if pending > 0 { crate::tf!("💾  Vista og birta allt ({})", "💾  Save and publish all ({})", pending) } else { crate::i18n::t("💾  Vista og birta allt", "💾  Save and publish all").to_string() };
            let btn = if pending > 0 && !pending_busy { primary_btn(&label) } else { secondary_btn(&label) };
            let r = ui
                .add_enabled(pending > 0 && !pending_busy, btn)
                .on_hover_text(crate::i18n::t("Birta aftur á BSN.cloud allar kynningar með óvistuðum breytingum (þú staðfestir fyrst)", "Publish again on BSN.cloud every presentation with unsaved changes (you confirm first)"))
                .on_disabled_hover_text(if pending_busy { crate::i18n::t("Er að birta…", "Publishing…") } else { crate::i18n::t("Engar óvistaðar breytingar. Breytingar á kynningu sem þú ferð úr án þess að vista geymast hér.", "No unsaved changes. Changes to a presentation you leave without saving are kept here.") });
            if r.clicked() {
                *save_all = true;
            }
        };
        let n = self.lib.presentations.as_ref().map(|p| p.len()).unwrap_or(0);
        let busy = self.lib.loading_presentations;
        let sub = if merged {
            crate::tf!("{n} kynningar. Dragðu kynningu á skjáahóp eða skjá til að spila hana þar.", "{n} presentations. Drag a presentation onto a screen group or screen to play it there.")
        } else {
            crate::tf!("{n} kynningar í BSN.cloud. Hver kynning hefur sína flís; tvísmelltu á myndina til að opna.", "{n} presentations in BSN.cloud. Each has its own tile; double-click the picture to open it.")
        };
        if merged {
            // compact heading: the tiles get the room
            ui.horizontal(|ui| {
                ui.label(RichText::new(crate::i18n::t("Kynningar", "Presentations")).size(15.0).color(Color32::WHITE));
                if busy {
                    ui.spinner();
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(secondary_btn(crate::i18n::t("+  Ný kynning", "+  New presentation"))).on_hover_text(crate::i18n::t("Ný kynning sem afrit af valinni kynningu (eða þeirri fyrstu): skiptu svo um myndir á tímalínunni", "A new presentation as a copy of the chosen one (or the first): then change the pictures on the timeline")).clicked() {
                        new_pres = true;
                    }
                    save_all_btn(ui, &mut save_all);
                });
            });
            ui.label(RichText::new(&sub).small().color(c_muted()));
            ui.add_space(4.0);
        } else {
            Self::header(ui, crate::i18n::t("Kynningar", "Presentations"), &sub, busy, |ui| save_all_btn(ui, &mut save_all));
        }
        if save_all {
            self.lib.save_all_ask = true;
        }
        if self.lib.save_all_ask {
            self.save_all_dialog(ctx);
        }
        let Some(list) = self.lib.presentations.clone() else { return };
        let mut open_pres = None;
        let mut play_pres = None;
        let mut ask_copy: Option<Presentation> = None;
        let mut ask_delete: Option<Presentation> = None;
        let mut ask_rename: Option<Presentation> = None;
        let h = if merged { (ui.available_height() - 60.0).max(200.0) } else { (ctx.screen_rect().height() - 300.0).max(380.0) };
        let min_tile = if merged { 175.0 } else { 250.0 };
        card().inner_margin(egui::Margin::same(10)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            search_box(ui, &mut self.lib.pres_filter, crate::i18n::t("Leita að kynningu", "Search presentations"));
            ui.add_space(6.0);
            let f = self.lib.pres_filter.to_lowercase();
            // Tiles: each presentation gets its own square with its picture and its buttons.
            let images = &mut self.images;
            let selected = &mut self.lib.pres_selected;
            egui::ScrollArea::vertical().id_salt("pres-tiles").max_height(h).auto_shrink([false, true]).show(ui, |ui| {
                let gap = 14.0;
                let avail = ui.available_width();
                let cols = ((avail + gap) / (min_tile + gap)).floor().max(1.0);
                // A little off for the frame's own border, so the last tile still fits in the row.
                let tile_w = ((avail - gap * (cols - 1.0)) / cols).floor() - 6.0;
                let thumb_h = ((tile_w - 24.0) * 9.0 / 16.0).min(170.0);
                ui.with_layout(Layout::left_to_right(Align::Min).with_main_wrap(true), |ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(gap, gap);
                    for (k, p) in list.iter().enumerate().filter(|(_, p)| f.is_empty() || p.name.to_lowercase().contains(&f)) {
                        let sel = *selected == Some(k);
                        let tile = ui.allocate_ui_with_layout(Vec2::new(tile_w, thumb_h + 150.0), Layout::top_down(Align::Min), |ui| {
                            egui::Frame::new()
                                .fill(c_card())
                                .stroke(Stroke::new(if sel { 2.0_f32 } else { 1.0 }, if sel { c_accent() } else { c_border() }))
                                .corner_radius(CornerRadius::same(12))
                                .inner_margin(egui::Margin::same(12))
                                .show(ui, |ui| {
                                    ui.with_layout(Layout::top_down(Align::Min), |ui| {
                                    ui.set_width(tile_w - 24.0);
                                    // The picture: the presentation's own thumbnail, or a drawn cover.
                                    let (r, pic) = ui.allocate_exact_size(Vec2::new(tile_w - 24.0, thumb_h), if merged { egui::Sense::click_and_drag() } else { egui::Sense::click() });
                                    let pnt = ui.painter();
                                    pnt.rect_filled(r, CornerRadius::same(8), pick((14, 18, 27), (232, 236, 244)));
                                    match images.get(&p.thumb_url, 512) {
                                        Some(t) => {
                                            super::super::images::paint_fit(pnt, r.shrink(2.0), &t);
                                        }
                                        None => {
                                            paint_icon(pnt, egui::Rect::from_center_size(r.center(), Vec2::splat(thumb_h * 0.4)), "Presentation");
                                        }
                                    }
                                    if merged && pic.drag_started() {
                                        egui::DragAndDrop::set_payload(ui.ctx(), p.clone());
                                    }
                                    let pic = if merged {
                                        pic.on_hover_cursor(egui::CursorIcon::Grab).on_hover_text(crate::i18n::t("Dragðu yfir skjá til að spila þar · tvísmelltu til að opna", "Drag onto a screen to play it there · double-click to open"))
                                    } else {
                                        pic.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(crate::i18n::t("Tvísmelltu til að opna", "Double-click to open"))
                                    };
                                    if pic.clicked() {
                                        *selected = Some(k);
                                    }
                                    if pic.double_clicked() {
                                        open_pres = Some(p.clone());
                                    }
                                    pic.context_menu(|ui| {
                                        if ui.button(crate::i18n::t("Opna", "Open")).clicked() {
                                            open_pres = Some(p.clone());
                                            ui.close_menu();
                                        }
                                        if ui.button(crate::i18n::t("✏  Endurnefna…", "✏  Rename…")).clicked() {
                                            ask_rename = Some(p.clone());
                                            ui.close_menu();
                                        }
                                        if ui.button(crate::i18n::t("Afrita sem nýja kynningu…", "Copy as a new presentation…")).clicked() {
                                            ask_copy = Some(p.clone());
                                            ui.close_menu();
                                        }
                                        if ui.button(RichText::new(crate::i18n::t("Eyða kynningunni…", "Delete presentation…")).color(c_red())).clicked() {
                                            ask_delete = Some(p.clone());
                                            ui.close_menu();
                                        }
                                    });
                                    ui.add_space(8.0);
                                    ui.add(egui::Label::new(RichText::new(&p.name).size(15.5).strong().color(c_text())).truncate());
                                    let sub = format!(
                                        "{}{}",
                                        if p.model.is_empty() { p.status.clone() } else { format!("{} · {}", p.model, p.status) },
                                        if p.modified.is_empty() { String::new() } else { format!(" · {}", date_text(&p.modified)) }
                                    );
                                    if stashed.contains(&p.id) {
                                        ui.add(egui::Label::new(RichText::new(crate::i18n::t("Óvistaðar breytingar", "Unsaved changes")).size(12.5).color(c_orange())).truncate());
                                    } else {
                                        ui.add(egui::Label::new(RichText::new(sub).size(12.5).color(c_muted())).truncate());
                                    }
                                    ui.add_space(8.0);
                                    // Two buttons side by side, or one above the other on a small tile.
                                    let stack = (tile_w - 24.0 - 8.0) / 2.0 < 96.0;
                                    let bw = if stack { tile_w - 24.0 } else { (tile_w - 24.0 - 8.0) / 2.0 };
                                    let row = if stack { Layout::top_down(Align::Min) } else { Layout::left_to_right(Align::Center) };
                                    ui.with_layout(row, |ui| {
                                        ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                                        let small = !stack && bw < 105.0;
                                        if ui.add_sized([bw, 34.0], secondary_btn(if small { crate::i18n::t("Opna", "Open") } else { crate::i18n::t("✏  Opna", "✏  Open") })).on_hover_text(crate::i18n::t("Skipta út myndum, breyta tímum", "Replace pictures, change times")).clicked() {
                                            open_pres = Some(p.clone());
                                        }
                                        if ui.add_sized([bw, 34.0], secondary_btn(if small { crate::i18n::t("Forskoða", "Preview") } else { crate::i18n::t("▶  Forskoða", "▶  Preview") })).on_hover_text(crate::i18n::t("Spila í forskoðunarglugga", "Play in a preview window")).clicked() {
                                            play_pres = Some(p.clone());
                                        }
                                    });
                                    // (No "Spila á hóp…" button: the tile is dragged onto a screen
                                    // group's tile instead.)
                                    });
                                });
                        });
                        let _ = tile;
                    }
                });
                if list.is_empty() {
                    ui.label(RichText::new(crate::i18n::t("Engar kynningar eru í þessu neti enn.", "There are no presentations in this network yet.")).color(c_muted()));
                } else if !f.is_empty() && !list.iter().any(|p| p.name.to_lowercase().contains(&f)) {
                    ui.label(RichText::new(crate::i18n::t("Engin kynning passar við leitina.", "No presentation matches the search.")).color(c_muted()));
                }
            });
        });
        if new_pres {
            let from = self.lib.pres_selected.and_then(|k| list.get(k)).or(list.first()).cloned();
            match from {
                Some(p) => self.ask_copy_presentation(&p),
                None => self.toast(crate::i18n::t("Búðu fyrstu kynninguna til í BA connected eða á bsn.cloud; eftir það má gera nýjar hér sem afrit.", "Make the first presentation in BA connected or on bsn.cloud; after that new ones can be made here as copies."), ToastKind::Info),
            }
        }
        if let Some(p) = ask_copy {
            self.ask_copy_presentation(&p);
        }
        if let Some(p) = ask_rename {
            self.ask_rename_presentation(&p);
        }
        if let Some(p) = ask_delete {
            self.ask_delete_presentation(&p);
        }
        if let Some(p) = open_pres {
            self.open_presentation(ctx, p.id, p.name);
        }
        if let Some(p) = play_pres {
            self.start_player(ctx, p.id, p.name, None);
        }
        if !merged {
            ui.add_space(6.0);
            ui.label(RichText::new(crate::i18n::t("Nýjar kynningar eru hannaðar í BA connected eða á bsn.cloud.", "New presentations are designed in BA connected or on bsn.cloud.")).size(12.5).color(c_muted()));
        }
    }

    /// A list of screen groups to pick from (used in the "Spila á hóp" window).
    pub(super) fn group_picker(&mut self, ui: &mut egui::Ui, groups: &[Group], height: f32) {
        search_box(ui, &mut self.lib.group_filter, crate::i18n::t("Leita að skjáahópi", "Search screen groups"));
        ui.add_space(4.0);
        let f = self.lib.group_filter.to_lowercase();
        egui::ScrollArea::vertical().id_salt("group-picker").max_height(height).auto_shrink([false, true]).show(ui, |ui| {
            for (i, g) in groups.iter().enumerate().filter(|(_, g)| f.is_empty() || g.name.to_lowercase().contains(&f)) {
                let sched = g.schedule();
                let now = playing_now(&sched).and_then(|k| sched[k].get("presentationName").and_then(|x| x.as_str()).map(String::from));
                let sub = match now {
                    Some(n) => crate::tf!("Spilar núna: {n}", "Playing now: {n}"),
                    None => crate::i18n::t("Ekkert á dagskrá núna", "Nothing scheduled now").into(),
                };
                if list_row(ui, self.lib.play_group == Some(i), "Group", &g.name, &sub, &crate::tf!("{} skjáir", "{} screens", g.devices), egui::Sense::click()).clicked() {
                    self.lib.play_group = Some(i);
                }
            }
        });
    }

    // ---------- Tímaáætlun ----------

    pub(super) fn schedule_view(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        let busy = self.lib.loading_groups || self.lib.loading_presentations || self.lib.saving;
        let (Some(groups), Some(pres)) = (self.lib.groups.clone(), self.lib.presentations.clone()) else {
            Self::header(ui, crate::i18n::t("Tímaáætlun", "Schedule"), crate::i18n::t("Sæki skjáahópa og kynningar…", "Loading screen groups and presentations…"), true, |_| {});
            return;
        };
        let mut reload = false;
        Self::header(ui, crate::i18n::t("Tímaáætlun", "Schedule"), crate::i18n::t("Veldu skjáahóp til vinstri. Dragðu kynningu frá hægri inn á vikuna til að setja hana á dagskrá.", "Choose a screen group on the left. Drag a presentation from the right into the week to schedule it."), busy, |ui| {
            if ui.add(secondary_btn(crate::i18n::t("⟳  Uppfæra", "⟳  Refresh"))).clicked() {
                reload = true;
            }
        });
        if reload {
            self.load_library(ctx, View::Schedule);
        }
        if groups.is_empty() {
            ui.label(RichText::new(crate::i18n::t("Engir skjáahópar eru í þessu neti.", "There are no screen groups in this network.")).color(c_muted()));
            return;
        }
        let total = ui.available_width();
        let left_w = 300.0_f32.min(total * 0.24);
        let right_w = 300.0_f32.min(total * 0.24);
        let mid_w = total - left_w - right_w - 28.0;
        let h = (ctx.screen_rect().height() - 290.0).max(460.0);
        let mut chosen_group = None;
        let mut add_with: Option<Option<usize>> = None;
        let mut remove = None;
        let mut save = false;
        let mut undo = false;
        let mut preview_entry: Option<(String, String)> = None;
        let dragging = egui::DragAndDrop::payload::<Presentation>(ctx);

        ui.horizontal_top(|ui| {
            // ---- groups ----
            ui.vertical(|ui| {
                ui.set_width(left_w);
                card().inner_margin(egui::Margin::same(10)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.set_min_height(h);
                    ui.label(RichText::new(crate::i18n::t("Skjáahópar", "Screen groups")).size(17.0).strong().color(c_text()));
                    ui.add_space(4.0);
                    search_box(ui, &mut self.lib.group_filter, crate::i18n::t("Leita að hópi", "Search groups"));
                    ui.add_space(4.0);
                    let f = self.lib.group_filter.to_lowercase();
                    egui::ScrollArea::vertical().id_salt("sched-groups").max_height(h - 80.0).auto_shrink([false, false]).show(ui, |ui| {
                        for (i, g) in groups.iter().enumerate().filter(|(_, g)| f.is_empty() || g.name.to_lowercase().contains(&f)) {
                            let sched = if self.lib.group == Some(i) { self.lib.edit.clone() } else { g.schedule() };
                            let now = playing_now(&sched).and_then(|k| sched[k].get("presentationName").and_then(|x| x.as_str()).map(String::from));
                            let sub = match now {
                                Some(n) => format!("▶ {n}"),
                                None => crate::i18n::t("Ekkert á dagskrá núna", "Nothing scheduled now").into(),
                            };
                            if list_row(ui, self.lib.group == Some(i), "Group", &g.name, &sub, &crate::tf!("{} skjáir", "{} screens", g.devices), egui::Sense::click()).clicked() {
                                chosen_group = Some(i);
                            }
                        }
                    });
                });
            });
            ui.add_space(14.0);

            // ---- the chosen group's week and entries ----
            ui.vertical(|ui| {
                ui.set_width(mid_w);
                let gi = self.lib.group.unwrap_or(0).min(groups.len() - 1);
                let g = &groups[gi];
                let frame = card().inner_margin(egui::Margin::same(14)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.set_min_height(h);
                    ui.horizontal(|ui| {
                        paint_icon(ui.painter(), egui::Rect::from_min_size(ui.cursor().min, Vec2::splat(30.0)), "Group");
                        ui.add_space(38.0);
                        ui.vertical(|ui| {
                            ui.label(RichText::new(&g.name).size(20.0).strong().color(c_text()));
                            let now = playing_now(&self.lib.edit).and_then(|k| self.lib.edit[k].get("presentationName").and_then(|x| x.as_str()).map(String::from));
                            let t = match now {
                                Some(n) => crate::tf!("{} skjáir  ·  spilar núna: {n}", "{} screens  ·  playing now: {n}", g.devices),
                                None => crate::tf!("{} skjáir  ·  ekkert á dagskrá núna", "{} screens  ·  nothing scheduled now", g.devices),
                            };
                            ui.label(RichText::new(t).size(13.0).color(c_muted()));
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.add(primary_btn(crate::i18n::t("➕  Bæta á dagskrá", "➕  Add to schedule")).min_size(Vec2::new(0.0, 36.0))).clicked() {
                                add_with = Some(None);
                            }
                        });
                    });
                    if self.lib.dirty {
                        ui.add_space(6.0);
                        egui::Frame::new().fill(c_orange_soft()).corner_radius(CornerRadius::same(8)).inner_margin(egui::Margin::symmetric(12, 8)).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(crate::i18n::t("Breytingar sem á eftir að vista", "Changes not saved yet")).strong().color(c_orange()));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.add_enabled_ui(!self.lib.saving, |ui| {
                                        if ui.add(primary_btn(crate::i18n::t("💾  Vista og senda á skjáina", "💾  Save and send to the screens"))).clicked() {
                                            save = true;
                                        }
                                    });
                                    if ui.add(secondary_btn(crate::i18n::t("Hætta við", "Cancel"))).clicked() {
                                        undo = true;
                                    }
                                });
                            });
                        });
                    }
                    ui.add_space(10.0);
                    self.week_view(ui, &self.lib.edit.clone(), dragging.is_some());
                    ui.add_space(12.0);
                    ui.label(RichText::new(crate::i18n::t("Á dagskrá", "Scheduled")).size(16.0).strong().color(c_text()));
                    ui.add_space(4.0);
                    if self.lib.edit.is_empty() {
                        ui.label(RichText::new(crate::i18n::t("Ekkert á dagskrá. Dragðu kynningu frá hægri hingað.", "Nothing scheduled. Drag a presentation here from the right.")).color(c_muted()));
                    }
                    for (k, e) in self.lib.edit.iter().enumerate() {
                        let (name, when) = describe(e);
                        ui.horizontal(|ui| {
                            let (sw, _) = ui.allocate_exact_size(Vec2::new(6.0, 38.0), egui::Sense::hover());
                            ui.painter().rect_filled(sw, CornerRadius::same(3), entry_color(k));
                            let w = (ui.available_width() - 230.0).max(160.0);
                            ui.allocate_ui(Vec2::new(w, 40.0), |ui| list_row(ui, false, "Presentation", &name, &when, "", egui::Sense::hover()));
                            if ui.add(secondary_btn(crate::i18n::t("▶  Forskoða", "▶  Preview"))).clicked() {
                                let id = e.get("presentationId").map(|x| match x { Value::String(s) => s.clone(), o => o.to_string() }).unwrap_or_default();
                                preview_entry = Some((id, name.clone()));
                            }
                            if ui.add(danger_btn(crate::i18n::t("Fjarlægja", "Remove"))).clicked() {
                                remove = Some(k);
                            }
                        });
                    }
                });
                // Dropping a presentation anywhere on the group's panel adds it.
                if let Some(p) = frame.response.dnd_release_payload::<Presentation>() {
                    let k = pres.iter().position(|x| x.id == p.id);
                    add_with = Some(k);
                }
                if dragging.is_some() && frame.response.contains_pointer() {
                    ui.painter().rect_stroke(frame.response.rect, CornerRadius::same(14), Stroke::new(2.5_f32, c_accent()), egui::StrokeKind::Outside);
                }
            });
            ui.add_space(14.0);

            // ---- presentations to drag from ----
            ui.vertical(|ui| {
                ui.set_width(right_w);
                card().inner_margin(egui::Margin::same(10)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.set_min_height(h);
                    ui.label(RichText::new(crate::i18n::t("Kynningar", "Presentations")).size(17.0).strong().color(c_text()));
                    ui.label(RichText::new(crate::i18n::t("Dragðu yfir á dagskrána eða tvísmelltu.", "Drag onto the schedule or double-click.")).size(12.5).color(c_muted()));
                    ui.add_space(4.0);
                    search_box(ui, &mut self.lib.pres_filter, crate::i18n::t("Leita að kynningu", "Search presentations"));
                    ui.add_space(4.0);
                    let f = self.lib.pres_filter.to_lowercase();
                    egui::ScrollArea::vertical().id_salt("sched-pres").max_height(h - 100.0).auto_shrink([false, false]).show(ui, |ui| {
                        for (k, p) in pres.iter().enumerate().filter(|(_, p)| f.is_empty() || p.name.to_lowercase().contains(&f)) {
                            let r = list_row(ui, false, "Presentation", &p.name, if p.model.is_empty() { &p.status } else { &p.model }, "", egui::Sense::click_and_drag());
                            if r.drag_started() {
                                egui::DragAndDrop::set_payload(ui.ctx(), p.clone());
                            }
                            if r.double_clicked() {
                                add_with = Some(Some(k));
                            }
                        }
                    });
                });
            });
        });

        // ---- what was done ----
        if let Some(i) = chosen_group {
            if self.lib.dirty && Some(i) != self.lib.group {
                self.toast(crate::i18n::t("Vistaðu eða hættu við breytingarnar á þessum hóp fyrst", "Save or cancel the changes to this group first"), ToastKind::Error);
            } else {
                self.lib.group = Some(i);
                self.lib.edit = groups[i].schedule();
            }
        }
        if let Some(k) = remove {
            self.lib_edit_checkpoint();
            self.lib.edit.remove(k);
            self.lib.dirty = true;
        }
        if undo {
            self.lib_edit_checkpoint();
            if let Some(i) = self.lib.group {
                self.lib.edit = groups[i].schedule();
            }
            self.lib.dirty = false;
        }
        if save {
            if let Some(i) = self.lib.group.or(Some(0)) {
                let schedule = self.lib.edit.clone();
                self.save_schedule(ctx, i, schedule);
            }
        }
        if let Some(k) = add_with {
            if self.lib.group.is_none() {
                self.lib.group = Some(0);
                self.lib.edit = groups[0].schedule();
            }
            self.lib.draft = Draft { presentation: k, ..Draft::default() };
            self.lib.add_open = true;
        }
        if let Some((id, name)) = preview_entry {
            self.start_player(ctx, id, name, None);
        }
        // (The drag ghost for a presentation is drawn for the whole window.)
        self.add_entry_dialog(ctx, &pres, &groups);
    }

    /// The week at a glance: a row per day (Mán–Sun), 0–24 h across, a coloured bar for each
    /// entry when it plays, and a red line at the time now.
    fn week_view(&self, ui: &mut egui::Ui, schedule: &[Value], drop_hint: bool) {
        let label_w = 46.0;
        let row_h = 30.0;
        let head = 20.0;
        let w = ui.available_width();
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, head + 7.0 * row_h), egui::Sense::hover());
        let p = ui.painter();
        p.rect_filled(rect, CornerRadius::same(8), c_choice());
        let grid = egui::Rect::from_min_max(egui::pos2(rect.left() + label_w, rect.top() + head), egui::pos2(rect.right() - 8.0, rect.bottom()));
        for hour in (0..=24).step_by(3) {
            let x = grid.left() + grid.width() * hour as f32 / 24.0;
            p.line_segment([egui::pos2(x, grid.top()), egui::pos2(x, grid.bottom())], Stroke::new(1.0_f32, c_border()));
            if hour < 24 {
                p.text(egui::pos2(x + 3.0, rect.top() + 10.0), egui::Align2::LEFT_CENTER, format!("{hour:02}:00"), egui::FontId::proportional(11.0), c_muted());
            }
        }
        let now = chrono::Local::now();
        let monday = now.date_naive() - chrono::Duration::days(now.weekday().num_days_from_monday() as i64);
        let names = [crate::i18n::t("Mán", "Mon"), crate::i18n::t("Þri", "Tue"), crate::i18n::t("Mið", "Wed"), "Fim", crate::i18n::t("Fös", "Fri"), "Lau", "Sun"];
        let mut hover_text = None;
        for d in 0..7 {
            let day = monday + chrono::Duration::days(d);
            let y = grid.top() + row_h * d as f32;
            let row = egui::Rect::from_min_max(egui::pos2(grid.left(), y), egui::pos2(grid.right(), y + row_h));
            let today = day == now.date_naive();
            p.text(egui::pos2(rect.left() + 10.0, row.center().y), egui::Align2::LEFT_CENTER, names[d as usize], egui::FontId::proportional(13.0), if today { c_accent_text() } else { c_text() });
            p.line_segment([egui::pos2(rect.left() + 6.0, row.bottom()), egui::pos2(grid.right(), row.bottom())], Stroke::new(1.0_f32, c_border()));
            let active: Vec<(usize, u32, u32)> = schedule.iter().enumerate().filter_map(|(k, e)| plays_on(e, day).map(|(s, du)| (k, s, du))).collect();
            let lanes = active.len().clamp(1, 4) as f32;
            for (lane, (k, s, du)) in active.iter().enumerate() {
                let x0 = grid.left() + grid.width() * (*s as f32 / 1440.0);
                let x1 = grid.left() + grid.width() * (((*s + *du).min(1440)) as f32 / 1440.0);
                let lh = (row_h - 6.0) / lanes;
                let ly = row.top() + 3.0 + lh * (lane as f32 % lanes);
                let bar = egui::Rect::from_min_max(egui::pos2(x0, ly), egui::pos2(x1.max(x0 + 3.0), ly + lh - 1.0));
                p.rect_filled(bar, CornerRadius::same(3), entry_color(*k));
                if lh > 13.0 {
                    let name = schedule[*k].get("presentationName").and_then(|x| x.as_str()).unwrap_or("");
                    ui.painter_at(bar).text(bar.left_center() + Vec2::new(5.0, 0.0), egui::Align2::LEFT_CENTER, name, egui::FontId::proportional(11.5), Color32::WHITE);
                }
                if resp.hovered() && resp.hover_pos().is_some_and(|q| bar.contains(q)) {
                    let (n, wtxt) = describe(&schedule[*k]);
                    hover_text = Some(format!("{n}\n{wtxt}"));
                }
            }
            if today {
                let x = grid.left() + grid.width() * ((now.hour() * 60 + now.minute()) as f32 / 1440.0);
                p.line_segment([egui::pos2(x, row.top()), egui::pos2(x, row.bottom())], Stroke::new(2.0_f32, c_red()));
            }
        }
        if drop_hint {
            p.rect_filled(rect, CornerRadius::same(8), c_accent_soft().gamma_multiply(0.6));
            p.text(rect.center(), egui::Align2::CENTER_CENTER, crate::i18n::t("Slepptu til að setja á dagskrá", "Drop to schedule"), egui::FontId::proportional(18.0), c_accent_text());
        }
        if let Some(t) = hover_text {
            resp.on_hover_text(t);
        }
    }

    /// "Setja á dagskrá": which presentation (a list), when, and add it to the group's schedule.
    fn add_entry_dialog(&mut self, ctx: &egui::Context, pres: &[Presentation], groups: &[Group]) {
        if !self.lib.add_open {
            return;
        }
        let group_name = self.lib.group.and_then(|i| groups.get(i)).map(|g| g.name.clone()).unwrap_or_default();
        let mut close = false;
        let mut add = false;
        modal(ctx, "add-entry", |ui| {
            ui.set_width(620.0);
            let d = &mut self.lib.draft;
            let title = match d.presentation.and_then(|i| pres.get(i)) {
                Some(p) => crate::tf!("Setja „{}“ á dagskrá", "Schedule “{}”", p.name),
                None => crate::i18n::t("Setja kynningu á dagskrá", "Schedule a presentation").to_string(),
            };
            ui.label(RichText::new(title).size(20.0).strong().color(c_text()));
            ui.label(RichText::new(crate::tf!("hjá skjáahópnum „{group_name}“", "for the screen group “{group_name}”")).color(c_muted()));
            ui.add_space(10.0);
            if d.presentation.is_none() {
                ui.label(RichText::new(crate::i18n::t("Veldu kynningu", "Choose a presentation")).strong().color(c_text()));
                search_box(ui, &mut self.lib.pres_filter, crate::i18n::t("Leita að kynningu", "Search presentations"));
                let f = self.lib.pres_filter.to_lowercase();
                egui::ScrollArea::vertical().id_salt("add-pres").max_height(240.0).show(ui, |ui| {
                    for (k, p) in pres.iter().enumerate().filter(|(_, p)| f.is_empty() || p.name.to_lowercase().contains(&f)) {
                        if list_row(ui, false, "Presentation", &p.name, if p.model.is_empty() { &p.status } else { &p.model }, "", egui::Sense::click()).clicked() {
                            self.lib.draft.presentation = Some(k);
                        }
                    }
                });
                ui.add_space(8.0);
                if ui.add(secondary_btn(crate::i18n::t("Hætta við", "Cancel"))).clicked() {
                    close = true;
                }
                return;
            }
            // When: three big choices.
            ui.label(RichText::new(crate::i18n::t("Hvenær á hún að spilast?", "When should it play?")).strong().color(c_text()));
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                for (w, t, s) in [(When::Always, "Alltaf", crate::i18n::t("allan sólarhringinn, alla daga", "around the clock, every day")), (When::Days, crate::i18n::t("Ákveðna daga", "Certain days"), "t.d. virka daga 8–18"), (When::Once, "Einu sinni", crate::i18n::t("einn ákveðinn dag", "one certain day"))] {
                    let on = d.when == w;
                    let b = egui::Button::new(RichText::new(format!("{t}\n{s}")).color(if on { c_accent_text() } else { c_text() }))
                        .fill(if on { c_accent_soft() } else { c_choice() })
                        .stroke(Stroke::new(if on { 2.0_f32 } else { 1.0 }, if on { c_accent() } else { c_border() }))
                        .corner_radius(CornerRadius::same(8))
                        .min_size(Vec2::new(190.0, 52.0));
                    if ui.add(b).clicked() {
                        d.when = w;
                    }
                }
            });
            ui.add_space(8.0);
            egui::Grid::new("add-when").num_columns(2).spacing([14.0, 10.0]).show(ui, |ui| {
                if d.when == When::Days {
                    ui.label(RichText::new(crate::i18n::t("Dagar", "Days")).color(c_muted()));
                    ui.horizontal(|ui| {
                        for &i in WEEK_ORDER.iter() {
                            let on = d.days & (1 << i) != 0;
                            if ui.add(egui::Button::new(DAYS_IS[i]).selected(on).min_size(Vec2::new(46.0, 30.0))).clicked() {
                                d.days ^= 1 << i;
                            }
                        }
                        ui.separator();
                        if ui.add(secondary_btn(crate::i18n::t("Virka daga", "Weekdays"))).clicked() {
                            d.days = 62;
                        }
                        if ui.add(secondary_btn(crate::i18n::t("Helgar", "Weekends"))).clicked() {
                            d.days = 65;
                        }
                    });
                    ui.end_row();
                }
                if d.when != When::Always {
                    ui.label(RichText::new(crate::i18n::t("Tími", "Time")).color(c_muted()));
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut d.all_day, crate::i18n::t("Allan daginn", "All day"));
                        if !d.all_day {
                            ui.label(crate::i18n::t("frá", "from"));
                            ui.add_sized([70.0, 28.0], egui::TextEdit::singleline(&mut d.start));
                            ui.label("til");
                            ui.add_sized([70.0, 28.0], egui::TextEdit::singleline(&mut d.end));
                        }
                    });
                    ui.end_row();
                    ui.label(RichText::new(if d.when == When::Once { crate::i18n::t("Dagur", "Day") } else { crate::i18n::t("Byrjar", "Starts") }).color(c_muted()));
                    ui.horizontal(|ui| {
                        ui.add_sized([110.0, 28.0], egui::TextEdit::singleline(&mut d.start_date).hint_text(crate::i18n::t("ÁÁÁÁ-MM-DD", "YYYY-MM-DD")));
                        if d.when == When::Days {
                            ui.checkbox(&mut d.ends, crate::i18n::t("Endar", "Ends"));
                            if d.ends {
                                ui.add_sized([110.0, 28.0], egui::TextEdit::singleline(&mut d.end_date).hint_text(crate::i18n::t("ÁÁÁÁ-MM-DD", "YYYY-MM-DD")));
                            }
                        }
                    });
                    ui.end_row();
                }
                ui.label("");
                ui.checkbox(&mut d.interrupt, crate::i18n::t("Hefur forgang (grípur inn í aðra dagskrá)", "Takes priority (interrupts other scheduled items)"));
                ui.end_row();
            });
            if let Some(e) = &d.error {
                ui.label(RichText::new(e).color(c_red()));
            }
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if ui.add_sized([170.0, 40.0], primary_btn(crate::i18n::t("➕  Setja á dagskrá", "➕  Schedule"))).clicked() {
                    add = true;
                }
                if ui.add_sized([110.0, 40.0], secondary_btn(crate::i18n::t("Annarri kynningu", "Another presentation"))).clicked() {
                    d.presentation = None;
                }
                if ui.add_sized([110.0, 40.0], secondary_btn(crate::i18n::t("Hætta við", "Cancel"))).clicked() {
                    close = true;
                }
            });
        });
        if add {
            match self.build_entry(pres) {
                Ok(v) => {
                    self.lib_edit_checkpoint();
                    self.lib.edit.push(v);
                    self.lib.dirty = true;
                    self.lib.draft.error = None;
                    close = true;
                    self.toast(crate::i18n::t("Bætt á dagskrá – ýttu á „Vista og senda á skjáina“", "Added to the schedule – press “Save and send to the screens”"), ToastKind::Info);
                }
                Err(e) => self.lib.draft.error = Some(e),
            }
        }
        if close {
            self.lib.add_open = false;
        }
    }
}

/// What "Vista og birta allt" will change for one presentation.
struct SaveAllRow {
    name: String,
    changes: Vec<String>,
    groups: Vec<String>,
    screens: Vec<String>,
}

impl App {
    /// The screens (by name) in the groups with these names, and how many more screens those
    /// groups have that aren't on the screen list.
    fn screens_in_groups(&self, names: &[String]) -> (Vec<String>, usize) {
        let groups = self.lib.groups.as_deref().unwrap_or(&[]);
        let mut screens: Vec<String> = Vec::new();
        let mut missing = 0;
        for (gi, g) in groups.iter().enumerate().filter(|(_, g)| names.contains(&g.name)) {
            let here: Vec<String> = self.players.iter().filter(|p| self.in_group(p, g, gi == 0)).map(|p| p.title()).collect();
            missing += (g.devices as usize).saturating_sub(here.len());
            for s in here {
                if !screens.contains(&s) {
                    screens.push(s);
                }
            }
        }
        (screens, missing)
    }

    /// "Vista og birta allt?": every presentation with unsaved changes, what changes in it and
    /// the screens that get it; on yes they are all published again.
    pub(super) fn save_all_dialog(&mut self, ctx: &egui::Context) {
        if self.lib.stash.is_empty() {
            self.lib.save_all_ask = false;
            return;
        }
        let rows: Vec<SaveAllRow> = self
            .lib
            .stash
            .iter()
            .map(|o| {
                let groups = o.detail.as_ref().map(|d| d.groups.clone()).unwrap_or_default();
                let (screens, _) = self.screens_in_groups(&groups);
                SaveAllRow { name: o.name.clone(), changes: o.tl.changes(), groups, screens }
            })
            .collect();
        let mut all_groups: Vec<String> = Vec::new();
        for r in &rows {
            for g in &r.groups {
                if !all_groups.contains(g) {
                    all_groups.push(g.clone());
                }
            }
        }
        let (all_screens, missing) = self.screens_in_groups(&all_groups);
        let mut decided = None;
        modal(ctx, "save-all", |ui| {
            ui.set_width(540.0);
            ui.label(RichText::new(crate::i18n::t("Vista og birta allt?", "Save and publish all?")).size(20.0).strong().color(c_text()));
            ui.add_space(4.0);
            let lead = if rows.len() == 1 {
                crate::i18n::t("Þessi kynning með óvistuðum breytingum verður birt aftur á BSN.cloud:", "This presentation with unsaved changes will be published again on BSN.cloud:").to_string()
            } else {
                crate::tf!("{} kynningar með óvistuðum breytingum verða birtar aftur á BSN.cloud:", "{} presentations with unsaved changes will be published again on BSN.cloud:", rows.len())
            };
            ui.label(RichText::new(lead).color(c_muted()));
            ui.add_space(8.0);
            egui::ScrollArea::vertical().id_salt("save-all-list").max_height(300.0).show(ui, |ui| {
                for r in &rows {
                    ui.label(RichText::new(&r.name).strong().color(c_text()));
                    for ch in r.changes.iter().take(6) {
                        ui.label(RichText::new(format!("   {ch}")).small().color(c_text()));
                    }
                    if r.changes.len() > 6 {
                        ui.label(RichText::new(crate::tf!("   og {} fleiri breytingar", "   and {} more changes", r.changes.len() - 6)).small().color(c_muted()));
                    }
                    let on = if r.groups.is_empty() {
                        crate::i18n::t("   Enginn skjáhópur spilar hana núna.", "   No screen group plays it now.").to_string()
                    } else if r.screens.is_empty() {
                        crate::tf!("   Hópar: {}", "   Groups: {}", r.groups.join(", "))
                    } else {
                        crate::tf!("   Hópar: {} · skjáir: {}", "   Groups: {} · screens: {}", r.groups.join(", "), r.screens.join(", "))
                    };
                    ui.label(RichText::new(on).small().color(c_muted()));
                    ui.add_space(6.0);
                }
            });
            ui.separator();
            ui.label(RichText::new(crate::i18n::t("Skjáir sem breytast", "Screens that change")).strong().color(c_text()));
            if all_screens.is_empty() && missing == 0 {
                ui.label(RichText::new(crate::i18n::t("Engir skjáir á skjálistanum þínum spila þessar kynningar núna.", "No screens on your screen list play these presentations now.")).color(c_muted()));
            } else {
                for s in &all_screens {
                    ui.label(RichText::new(format!("–  {s}")).color(c_text()));
                }
                if missing > 0 {
                    ui.label(RichText::new(crate::tf!("+ {missing} skjáir sem eru ekki á skjálistanum þínum", "+ {missing} screens that aren't on your screen list")).color(c_muted()));
                }
            }
            ui.add_space(4.0);
            ui.label(RichText::new(crate::i18n::t("Skjáirnir sækja nýja efnið við næstu tengingu.", "The screens get the new content when they next connect.")).small().color(c_muted()));
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                if ui.add_sized([200.0, 38.0], primary_btn(crate::i18n::t("Já, vista og birta allt", "Yes, save and publish all"))).clicked() {
                    decided = Some(true);
                }
                if ui.add_sized([110.0, 38.0], secondary_btn(crate::i18n::t("Hætta við", "Cancel"))).clicked() {
                    decided = Some(false);
                }
            });
        });
        match decided {
            Some(true) => {
                self.lib.save_all_ask = false;
                let mut jobs = Vec::new();
                for o in self.lib.stash.iter_mut().filter(|o| !o.saving) {
                    if let Some(d) = o.detail.clone() {
                        o.saving = true;
                        o.error = None;
                        jobs.push((o.id.clone(), d, o.tl.specs()));
                    }
                }
                for (id, d, slides) in jobs {
                    let id2 = id.clone();
                    self.lib_spawn(
                        ctx,
                        move |t| LibMsg::Republished { result: library::save_timeline(&t, &d, &slides).map(|(b, a)| Some((d.entity.clone(), b, a))), id },
                        move |e| LibMsg::Republished { id: id2, result: Err(e) },
                    );
                }
            }
            Some(false) => self.lib.save_all_ask = false,
            None => {}
        }
    }

    /// Leaves the open presentation; unsaved changes on its timeline are kept for later
    /// ("Vista og birta allt", or opening it again).
    pub(super) fn leave_presentation(&mut self) {
        let Some(mut o) = self.lib.open.take() else { return };
        if o.tl.dirty() && o.detail.is_some() {
            o.confirm = false;
            o.picking = None;
            let name = o.name.clone();
            self.lib.stash.retain(|s| s.id != o.id);
            self.lib.stash.push(o);
            self.toast(
                crate::tf!("Breytingarnar á „{name}“ eru geymdar. „Vista og birta allt“ birtir þær.", "The changes to “{name}” are kept. “Save and publish all” publishes them."),
                ToastKind::Info,
            );
        }
    }
}

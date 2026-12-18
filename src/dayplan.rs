//! "Dagskrá dagsins": a screen group's schedule for one day, inside the open presentation
//! (child of library_ui). Every entry that plays that day is a bar on a 24-hour line, like a
//! clip on the editor's timeline: drag it to move it, drag its ends to change when it starts
//! and stops, drop a presentation on the line to have it play then (e.g. something else in the
//! evening), or add this presentation for a part of the day with one click. The changes are a
//! draft of the group's schedule (the same one the Tímaáætlun tab shows) until they're saved.

use super::plan_ui::{entry_color, plays_on, start_minutes};
use chrono::Timelike;
use super::*;

const LABEL_W: f32 = 170.0;
const ROW_H: f32 = 30.0;
const RULER_H: f32 = 22.0;
const SNAP: i64 = 15;

#[derive(Clone, Copy, PartialEq)]
enum DDrag {
    Move { k: usize, grab: i64 },
    Left { k: usize },
    Right { k: usize },
}

#[derive(Default)]
pub(crate) struct DayState {
    /// Which weekday is shown (0 = Sunday … 6 = Saturday); today when not chosen.
    weekday: Option<u32>,
    pub(crate) selected: Option<usize>,
    drag: Option<DDrag>,
    /// The presentation the group was chosen for (a new presentation picks its own group).
    for_pres: String,
    /// The start / end fields of the chosen entry while they're typed in.
    start_txt: String,
    end_txt: String,
    txt_for: Option<usize>,
}

/// The date of `wd` (0 = Sunday) this week, from today on.
fn date_for_weekday(wd: u32) -> NaiveDate {
    let today = chrono::Local::now().date_naive();
    let t = today.weekday().num_days_from_sunday();
    today + chrono::Duration::days(((wd + 7 - t) % 7) as i64)
}

fn hm(m: i64) -> String {
    let m = m.clamp(0, 1440);
    format!("{:02}:{:02}", m / 60, m % 60)
}

fn snap(m: i64) -> i64 {
    ((m as f64 / SNAP as f64).round() as i64 * SNAP).clamp(0, 1440)
}

fn duration_of(e: &Value) -> i64 {
    library::duration_minutes(e.get("duration").and_then(|x| x.as_str()).unwrap_or("1.00:00:00")) as i64
}

fn same_id(v: Option<&Value>, id: &str) -> bool {
    match v {
        Some(Value::String(s)) => s == id,
        Some(Value::Number(n)) => n.to_string() == id,
        _ => false,
    }
}

/// Monday first, as Icelandic calendars show the week.
const WEEK: [(u32, &str); 7] = [(1, "Mán"), (2, "Þri"), (3, "Mið"), (4, "Fim"), (5, "Fös"), (6, "Lau"), (0, "Sun")];

impl App {
    /// The day's schedule of a group the presentation `pres_id` plays on.
    pub(super) fn day_plan(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, pres_id: &str, pres_name: &str) {
        let Some(groups) = self.lib.groups.clone() else {
            if !self.lib.loading_groups && self.signed_in() {
                self.load_library(ctx, View::Schedule);
            }
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(RichText::new(crate::i18n::t("Sæki skjáahópa og dagskrá…", "Loading screen groups and schedule…")).color(c_muted()));
            });
            return;
        };
        if groups.is_empty() {
            ui.label(RichText::new(crate::i18n::t("Engir skjáahópar eru í þessu neti.", "There are no screen groups in this network.")).color(c_muted()));
            return;
        }
        let presentations = self.lib.presentations.clone().unwrap_or_default();
        // The groups that play this presentation come first.
        let playing: Vec<usize> = (0..groups.len()).filter(|&gi| groups[gi].schedule().iter().any(|e| same_id(e.get("presentationId"), pres_id))).collect();
        if self.lib.day.for_pres != pres_id {
            self.lib.day.for_pres = pres_id.to_string();
            self.lib.day.selected = None;
            if !self.lib.dirty {
                if let Some(&gi) = playing.first() {
                    self.lib.group = Some(gi);
                    self.lib.edit = groups[gi].schedule();
                }
            }
        }
        let gi = match self.lib.group.filter(|&g| g < groups.len()) {
            Some(g) => g,
            None => {
                let g = playing.first().copied().unwrap_or(0);
                self.lib.group = Some(g);
                self.lib.edit = groups[g].schedule();
                g
            }
        };
        let wd = self.lib.day.weekday.unwrap_or_else(|| chrono::Local::now().date_naive().weekday().num_days_from_sunday());
        let date = date_for_weekday(wd);
        let today = date == chrono::Local::now().date_naive();
        let mut switch_to: Option<usize> = None;
        let mut save = false;
        let mut cancel = false;
        let mut add: Option<(Presentation, i64, i64)> = None;

        // ---- the bar along the top: group, day, save
        ui.horizontal(|ui| {
            ui.label(RichText::new(crate::i18n::t("Skjáahópur", "Screen group")).small().color(c_muted()));
            for &g in &playing {
                if ui.add(egui::Button::new(RichText::new(&groups[g].name).size(12.5)).selected(g == gi)).on_hover_text(crate::i18n::t("Hópur sem spilar þessa kynningu", "Group that plays this presentation")).clicked() && g != gi {
                    switch_to = Some(g);
                }
            }
            if !playing.contains(&gi) {
                let _ = ui.add(egui::Button::new(RichText::new(&groups[gi].name).size(12.5)).selected(true));
            }
            ui.menu_button(RichText::new(crate::i18n::t("Annar hópur…", "Another group…")).size(12.5), |ui| {
                egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                    for (g, grp) in groups.iter().enumerate() {
                        if ui.selectable_label(g == gi, &grp.name).clicked() {
                            switch_to = Some(g);
                            ui.close_menu();
                        }
                    }
                });
            });
            ui.add_space(10.0);
            ui.label(RichText::new(crate::i18n::t("Dagur", "Day")).small().color(c_muted()));
            for (d, name) in WEEK.map(|(d, n)| (d, crate::i18n::day(n))) {
                let label = if d == chrono::Local::now().date_naive().weekday().num_days_from_sunday() { format!("{name}•") } else { name.to_string() };
                if ui.add(egui::Button::new(RichText::new(label).size(12.5)).selected(d == wd)).clicked() {
                    self.lib.day.weekday = Some(d);
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if self.lib.saving {
                    ui.spinner();
                    ui.label(RichText::new(crate::i18n::t("Vista…", "Saving…")).small().color(c_muted()));
                } else if self.lib.dirty {
                    if ui.add(primary_btn(crate::i18n::t("💾  Vista dagskrá", "💾  Save schedule"))).on_hover_text(crate::tf!("Vista dagskrá hópsins „{}“ í BSN.cloud", "Save the schedule of the group “{}” in BSN.cloud", groups[gi].name)).clicked() {
                        save = true;
                    }
                    if ui.add(secondary_btn(crate::i18n::t("Hætta við", "Cancel"))).clicked() {
                        cancel = true;
                    }
                    ui.label(RichText::new(crate::i18n::t("● óvistað", "● unsaved")).small().color(c_orange()));
                }
            });
        });
        // ---- one click: this presentation for a part of the day
        ui.horizontal(|ui| {
            ui.label(RichText::new(crate::tf!("Bæta „{pres_name}“ við:", "Add “{pres_name}”:")).small().color(c_muted()));
            let this = presentations.iter().find(|p| p.id == pres_id).cloned().unwrap_or(Presentation {
                id: pres_id.to_string(),
                name: pres_name.to_string(),
                status: String::new(),
                model: String::new(),
                modified: String::new(),
                thumb_url: String::new(),
            });
            for (label, s, e) in [(crate::i18n::t("Morgun 06–11", "Morning 06–11"), 360, 660), (crate::i18n::t("Hádegi 11–14", "Midday 11–14"), 660, 840), (crate::i18n::t("Síðdegi 14–18", "Afternoon 14–18"), 840, 1080), (crate::i18n::t("Kvöld 18–24", "Evening 18–24"), 1080, 1440), (crate::i18n::t("Allan daginn", "All day"), 0, 1440)] {
                if ui.small_button(format!("+ {label}")).clicked() {
                    add = Some((this.clone(), s, e - s));
                }
            }
            ui.label(RichText::new(crate::i18n::t("· eða dragðu kynningu úr listanum hægra megin á línuna", "· or drag a presentation from the list on the right onto the line")).small().color(c_muted()));
        });
        ui.add_space(4.0);

        // ---- the day line, and the chosen entry / presentations on the right
        let side_w = 250.0_f32.min(ui.available_width() * 0.35);
        let strip_w = (ui.available_width() - side_w - 12.0).max(300.0);
        let h = ui.available_height().max(120.0);
        ui.horizontal_top(|ui| {
            let (area, _) = ui.allocate_exact_size(Vec2::new(strip_w, h), egui::Sense::hover());
            self.day_strip(ctx, ui, area, date, today, pres_id, &mut add);
            ui.add_space(12.0);
            ui.vertical(|ui| {
                ui.set_width(side_w);
                self.day_side(ui, &presentations, h);
            });
        });

        // ---- what happened
        if let Some((p, s, d)) = add {
            self.lib_edit_checkpoint();
            let e = library::entry_json(&NewEntry {
                presentation_id: p.id.clone(),
                presentation_name: p.name.clone(),
                recurring: true,
                days: 127,
                start_minutes: s.clamp(0, 1439) as u32,
                duration_minutes: d.clamp(SNAP, 1440) as u32,
                start_date: chrono::Local::now().date_naive(),
                end_date: None,
                interrupt: false,
            });
            self.lib.edit.push(e);
            self.lib.dirty = true;
            self.lib.day.selected = Some(self.lib.edit.len() - 1);
        }
        if let Some(g) = switch_to {
            if self.lib.dirty {
                self.toast(crate::tf!("Vistaðu eða hættu við breytingarnar á dagskrá hópsins „{}“ fyrst.", "Save or cancel the changes to the schedule of the group “{}” first.", groups[gi].name), ToastKind::Info);
            } else {
                self.lib.group = Some(g);
                self.lib.edit = groups[g].schedule();
                self.lib.day.selected = None;
            }
        }
        if cancel {
            self.lib_edit_checkpoint();
            self.lib.edit = groups[gi].schedule();
            self.lib.dirty = false;
            self.lib.day.selected = None;
        }
        if save {
            let schedule = self.lib.edit.clone();
            self.save_schedule(ctx, gi, schedule);
        }
    }

    /// The 24-hour line with a bar for every entry that plays on `date`.
    #[allow(clippy::too_many_arguments)]
    fn day_strip(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, area: egui::Rect, date: NaiveDate, today: bool, pres_id: &str, add: &mut Option<(Presentation, i64, i64)>) {
        let p = ui.painter_at(area);
        p.rect_filled(area, 4.0, Color32::from_rgb(0x17, 0x18, 0x1B));
        let line_l = area.left() + LABEL_W;
        let line_w = (area.right() - 10.0 - line_l).max(50.0);
        let x_of = |m: i64| line_l + (m as f32 / 1440.0) * line_w;
        let m_of = |x: f32| (((x - line_l) / line_w) * 1440.0).round() as i64;
        // ruler: an hour per tick, a label every three hours
        for hr in 0..=24 {
            let x = x_of(hr * 60);
            let major = hr % 3 == 0;
            p.line_segment([egui::pos2(x, area.top() + RULER_H - if major { 8.0 } else { 4.0 }), egui::pos2(x, area.top() + RULER_H)], Stroke::new(1.0_f32, Color32::from_gray(90)));
            if major {
                p.line_segment([egui::pos2(x, area.top() + RULER_H), egui::pos2(x, area.bottom())], Stroke::new(1.0_f32, Color32::from_white_alpha(10)));
                if hr < 24 {
                    p.text(egui::pos2(x + 3.0, area.top() + 8.0), egui::Align2::LEFT_CENTER, format!("{hr:02}:00"), egui::FontId::proportional(10.0), Color32::from_gray(140));
                }
            }
        }
        // the rows: the entries that play this day, in the order they start
        let mut rows: Vec<(usize, i64, i64)> = self
            .lib
            .edit
            .iter()
            .enumerate()
            .filter_map(|(k, e)| plays_on(e, date).map(|(s, d)| (k, s as i64, d as i64)))
            .collect();
        rows.sort_by_key(|(k, s, _)| (*s, *k));
        if rows.is_empty() {
            p.text(egui::pos2(line_l + line_w / 2.0, area.top() + RULER_H + 30.0), egui::Align2::CENTER_CENTER, crate::i18n::t("Ekkert á dagskrá þennan dag – dragðu kynningu hingað", "Nothing scheduled this day – drag a presentation here"), egui::FontId::proportional(12.5), c_muted());
        }
        let pointer = ctx.pointer_latest_pos();
        let mut select: Option<usize> = None;
        let mut start_drag: Option<DDrag> = None;
        for (row, (k, s, d)) in rows.iter().enumerate() {
            let top = area.top() + RULER_H + 6.0 + row as f32 * (ROW_H + 4.0);
            if top + ROW_H > area.bottom() {
                p.text(egui::pos2(area.left() + 8.0, area.bottom() - 8.0), egui::Align2::LEFT_CENTER, crate::tf!("+ {} fleiri", "+ {} more", rows.len() - row), egui::FontId::proportional(11.0), c_muted());
                break;
            }
            let e = &self.lib.edit[*k];
            let name = e.get("presentationName").and_then(|x| x.as_str()).unwrap_or("").to_string();
            let mine = same_id(e.get("presentationId"), pres_id);
            let chosen = self.lib.day.selected == Some(*k);
            // label
            let lr = egui::Rect::from_min_size(egui::pos2(area.left() + 8.0, top), Vec2::new(LABEL_W - 14.0, ROW_H));
            let lp = ui.painter_at(lr);
            lp.text(egui::pos2(lr.left(), lr.top() + 9.0), egui::Align2::LEFT_CENTER, &name, egui::FontId::proportional(12.5), if mine { Color32::WHITE } else { c_text() });
            let days = if e.get("isRecurrent").and_then(|x| x.as_bool()).unwrap_or(false) {
                match library::days_mask(e.get("daysOfWeek").and_then(|x| x.as_str()).unwrap_or("EveryDay")) {
                    127 => crate::i18n::t("alla daga", "every day").to_string(),
                    62 => crate::i18n::t("virka daga", "weekdays").to_string(),
                    65 => crate::i18n::t("um helgar", "weekends").to_string(),
                    m => WEEK.iter().filter(|(d, _)| m & (1 << d) != 0).map(|(_, n)| crate::i18n::day(n)).collect::<Vec<_>>().join(", "),
                }
            } else {
                crate::i18n::t("bara þennan dag", "this day only").to_string()
            };
            lp.text(egui::pos2(lr.left(), lr.top() + 23.0), egui::Align2::LEFT_CENTER, format!("{}–{} · {days}", hm(*s), hm(s + d)), egui::FontId::proportional(10.5), c_muted());
            // bar
            let bar = egui::Rect::from_min_max(egui::pos2(x_of(*s), top), egui::pos2(x_of((s + d).min(1440)).max(x_of(*s) + 4.0), top + ROW_H));
            let col = entry_color(*k);
            p.rect_filled(bar, 4.0, if mine { col } else { col.linear_multiply(0.55) });
            if e.get("interruptScheduling").and_then(|x| x.as_bool()).unwrap_or(false) {
                p.rect_stroke(bar, 4.0, Stroke::new(1.5_f32, c_orange()), egui::StrokeKind::Inside);
            }
            if chosen {
                p.rect_stroke(bar, 4.0, Stroke::new(2.0_f32, Color32::WHITE), egui::StrokeKind::Inside);
            }
            ui.painter_at(bar.shrink(2.0)).text(egui::pos2(bar.left() + 6.0, bar.center().y), egui::Align2::LEFT_CENTER, format!("{name}  {}–{}", hm(*s), hm(s + d)), egui::FontId::proportional(11.5), Color32::WHITE);
            // dragging the bar and its ends
            let body = ui.interact(bar, ui.id().with(("day-bar", *k)), egui::Sense::click_and_drag());
            let le = ui.interact(egui::Rect::from_min_size(bar.min - Vec2::new(3.0, 0.0), Vec2::new(8.0, ROW_H)), ui.id().with(("day-l", *k)), egui::Sense::drag());
            let re = ui.interact(egui::Rect::from_min_size(egui::pos2(bar.right() - 5.0, bar.top()), Vec2::new(8.0, ROW_H)), ui.id().with(("day-r", *k)), egui::Sense::drag());
            if le.hovered() || re.hovered() || le.dragged() || re.dragged() {
                ctx.set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            }
            let body = body.on_hover_text(crate::tf!("{name}\n{}–{} · {days}\nDragðu til að færa, dragðu endana til að breyta tímanum.", "{name}\n{}–{} · {days}\nDrag to move, drag the ends to change the time.", hm(*s), hm(s + d)));
            if le.drag_started() {
                start_drag = Some(DDrag::Left { k: *k });
            } else if re.drag_started() {
                start_drag = Some(DDrag::Right { k: *k });
            } else if body.drag_started() {
                let grab = pointer.map(|q| m_of(q.x) - s).unwrap_or(0);
                start_drag = Some(DDrag::Move { k: *k, grab });
            }
            if body.clicked() || body.drag_started() || le.drag_started() || re.drag_started() {
                select = Some(*k);
            }
        }
        // now
        if today {
            let now = chrono::Local::now();
            let m = (now.hour() * 60 + now.minute()) as i64;
            let x = x_of(m);
            p.line_segment([egui::pos2(x, area.top() + RULER_H), egui::pos2(x, area.bottom())], Stroke::new(1.5_f32, c_red()));
        }
        if let Some(k) = select {
            self.lib.day.selected = Some(k);
        }
        if let Some(dg) = start_drag {
            self.lib_edit_checkpoint();
            self.lib.day.drag = Some(dg);
        }
        // while dragging
        let down = ctx.input(|i| i.pointer.primary_down());
        if let (Some(dg), Some(q)) = (self.lib.day.drag, pointer) {
            if down {
                let m = m_of(q.x);
                let (k, s, d) = match dg {
                    DDrag::Move { k, .. } | DDrag::Left { k } | DDrag::Right { k } => {
                        let e = &self.lib.edit[k];
                        (k, start_minutes(e) as i64, duration_of(e))
                    }
                };
                let (ns, nd) = match dg {
                    DDrag::Move { grab, .. } => (snap(m - grab).clamp(0, 1440 - d.min(1440)), d),
                    DDrag::Left { .. } => {
                        let end = s + d;
                        let ns = snap(m).clamp(0, end - SNAP);
                        (ns, end - ns)
                    }
                    DDrag::Right { .. } => (s, (snap(m) - s).clamp(SNAP, 1440 - s)),
                };
                if (ns, nd) != (s, d) {
                    library::retime_entry(&mut self.lib.edit[k], ns as u32, nd as u32);
                    self.lib.dirty = true;
                    self.lib.day.txt_for = None;
                }
                ctx.request_repaint();
            } else {
                self.lib.day.drag = None;
            }
        }
        // a presentation dropped on the line plays from that time (three hours)
        if let (Some(pr), Some(q)) = (egui::DragAndDrop::payload::<Presentation>(ctx), pointer) {
            if area.contains(q) && q.x >= line_l {
                let m = snap(m_of(q.x)).min(1440 - SNAP);
                let x = x_of(m);
                p.line_segment([egui::pos2(x, area.top()), egui::pos2(x, area.bottom())], Stroke::new(2.0_f32, Color32::from_rgb(0x5A, 0xA9, 0xE6)));
                p.text(egui::pos2(x + 6.0, area.bottom() - 10.0), egui::Align2::LEFT_CENTER, crate::tf!("„{}“ frá {}", "“{}” from {}", pr.name, hm(m)), egui::FontId::proportional(11.5), Color32::WHITE);
                if ctx.input(|i| i.pointer.any_released()) {
                    if let Some(pr) = egui::DragAndDrop::take_payload::<Presentation>(ctx) {
                        *add = Some(((*pr).clone(), m, 180.min(1440 - m)));
                    }
                }
            }
        }
    }

    /// The chosen entry's settings, and the presentations to drag onto the line.
    fn day_side(&mut self, ui: &mut egui::Ui, presentations: &[Presentation], h: f32) {
        let mut remove: Option<usize> = None;
        let sel = self.lib.day.selected.filter(|&k| k < self.lib.edit.len());
        if let Some(k) = sel {
            let e = self.lib.edit[k].clone();
            let name = e.get("presentationName").and_then(|x| x.as_str()).unwrap_or("").to_string();
            let (s, d) = (start_minutes(&e) as i64, duration_of(&e));
            if self.lib.day.txt_for != Some(k) {
                self.lib.day.txt_for = Some(k);
                self.lib.day.start_txt = hm(s);
                self.lib.day.end_txt = hm(s + d);
            }
            card().inner_margin(egui::Margin::same(8)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&name).strong().color(Color32::WHITE));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.menu_button(RichText::new(crate::i18n::t("Skipta…", "Replace…")).size(12.0), |ui| {
                            egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                                for p in presentations {
                                    if ui.button(&p.name).clicked() {
                                        self.lib_edit_checkpoint();
                                        library::set_entry_presentation(&mut self.lib.edit[k], &p.id, &p.name);
                                        self.lib.dirty = true;
                                        ui.close_menu();
                                    }
                                }
                            });
                        });
                    });
                });
                // days
                let mask = if e.get("isRecurrent").and_then(|x| x.as_bool()).unwrap_or(false) {
                    library::days_mask(e.get("daysOfWeek").and_then(|x| x.as_str()).unwrap_or("EveryDay"))
                } else {
                    0
                };
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    for (dd, n) in WEEK.map(|(d, n)| (d, crate::i18n::day(n))) {
                        let on = mask & (1 << dd) != 0;
                        if ui.add(egui::Button::new(RichText::new(n).size(11.5)).selected(on)).clicked() {
                            let new = if on { mask & !(1 << dd) } else { mask | (1 << dd) };
                            if new != 0 {
                                self.lib_edit_checkpoint();
                                library::set_entry_days(&mut self.lib.edit[k], new);
                                self.lib.dirty = true;
                            }
                        }
                    }
                });
                if mask == 0 {
                    ui.label(RichText::new(crate::i18n::t("Spilast bara einn dag. Veldu daga til að það endurtaki sig.", "Plays on one day only. Choose days to make it repeat.")).small().color(c_muted()));
                }
                // times
                let mut apply = false;
                ui.horizontal(|ui| {
                    ui.label(RichText::new(crate::i18n::t("Frá", "From")).small().color(c_muted()));
                    let a = ui.add(egui::TextEdit::singleline(&mut self.lib.day.start_txt).desired_width(46.0));
                    ui.label(RichText::new("til").small().color(c_muted()));
                    let b = ui.add(egui::TextEdit::singleline(&mut self.lib.day.end_txt).desired_width(46.0));
                    apply = (a.lost_focus() || b.lost_focus()) && (self.lib.day.start_txt != hm(s) || self.lib.day.end_txt != hm(s + d));
                });
                if apply {
                    let ns = parse_hm(self.lib.day.start_txt.trim()).map(|x| x as i64);
                    let ne = if self.lib.day.end_txt.trim() == "24:00" { Some(1440) } else { parse_hm(self.lib.day.end_txt.trim()).map(|x| x as i64) };
                    match (ns, ne) {
                        (Some(a), Some(b)) if b > a => {
                            self.lib_edit_checkpoint();
                            library::retime_entry(&mut self.lib.edit[k], a as u32, (b - a) as u32);
                            self.lib.dirty = true;
                        }
                        _ => self.toast(crate::i18n::t("Tímarnir eiga að vera á forminu HH:MM og lokatími á eftir upphafstíma.", "The times should look like HH:MM, with the end after the start."), ToastKind::Error),
                    }
                    self.lib.day.txt_for = None;
                }
                let mut interrupt = e.get("interruptScheduling").and_then(|x| x.as_bool()).unwrap_or(false);
                if ui.checkbox(&mut interrupt, RichText::new(crate::i18n::t("Grípur inn í annað á dagskrá", "Interrupts other scheduled items")).size(12.0)).changed() {
                    self.lib_edit_checkpoint();
                    self.lib.edit[k]["interruptScheduling"] = Value::from(interrupt);
                    self.lib.dirty = true;
                }
                if ui.add(danger_btn(crate::i18n::t("Taka af dagskrá", "Take off the schedule"))).clicked() {
                    remove = Some(k);
                }
            });
            ui.add_space(6.0);
        }
        ui.label(RichText::new(crate::i18n::t("Kynningar – dragðu á línuna", "Presentations – drag onto the line")).small().color(c_muted()));
        let list_h = (h - if sel.is_some() { 190.0 } else { 20.0 }).max(60.0);
        egui::ScrollArea::vertical().id_salt("day-pres").max_height(list_h).auto_shrink([false, true]).show(ui, |ui| {
            for p in presentations {
                let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 24.0), egui::Sense::drag());
                if resp.hovered() {
                    ui.painter().rect_filled(r, 3.0, Color32::from_white_alpha(10));
                }
                paint_icon(ui.painter(), egui::Rect::from_min_size(r.min + Vec2::new(4.0, 4.0), Vec2::splat(16.0)), "Presentation");
                ui.painter_at(r).text(egui::pos2(r.left() + 26.0, r.center().y), egui::Align2::LEFT_CENTER, &p.name, egui::FontId::proportional(12.5), c_text());
                let resp = resp.on_hover_cursor(egui::CursorIcon::Grab);
                if resp.drag_started() {
                    egui::DragAndDrop::set_payload(ui.ctx(), p.clone());
                }
            }
        });
        if let Some(k) = remove {
            self.lib_edit_checkpoint();
            self.lib.edit.remove(k);
            self.lib.dirty = true;
            self.lib.day.selected = None;
            self.lib.day.txt_for = None;
        }
    }
}

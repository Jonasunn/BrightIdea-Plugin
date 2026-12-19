//! Afturkalla / Endurgera (Ctrl+Z / Ctrl+Y, also Ctrl+Shift+Z) for everything the program
//! does, as far back as the session goes (child of app.rs).
//!
//! Each thing done is a `Step` holding what undoes it. Undoing runs those operations and moves
//! the step to the redo list holding what does it again, and the other way round. Changes in
//! BSN.cloud and on the screens are undone by doing the opposite there: a schedule saved again
//! as it was, a screen moved back to its group, a presentation published as it was, an
//! uploaded file deleted (asked first, as every delete is), deleted files uploaded again from
//! the copies kept when they were deleted, brightness / volume / power / input / rotation set
//! back. Draft edits (a schedule not saved yet) are undone on the spot. The open
//! presentation's timeline has its own undo, used first while it has steps.
//! What can't be taken back (a restart, a screenshot) isn't recorded.

use super::*;
use crate::library::ContentItem;

#[derive(Clone)]
pub(super) enum Op {
    /// The schedule draft (group, entries, unsaved) as it was.
    Draft { group: Option<usize>, edit: Vec<Value>, dirty: bool },
    Level { ip: String, level: Level, v: f32 },
    Power { ip: String, on: bool },
    Output { ip: String, out: &'static str },
    Rotate { ip: String },
    /// Move the screen with this serial number into the group with this id.
    Move { serial: String, group_id: String },
    /// Save this schedule for the group with this id.
    Schedule { group_id: String, schedule: Vec<Value> },
    /// Upload these files (local path, content-library folder).
    Upload { files: Vec<(PathBuf, String)> },
    /// Delete these library files (folder, name) – asked first.
    DeleteFiles { refs: Vec<(String, String)> },
    /// Publish a presentation with these documents.
    Republish { id: String, entity: Value, project: Value, autoplay: Value, files: Vec<Value> },
    /// Take away a file copied onto the computer.
    DeleteLocal(PathBuf),
    /// Copy a library file onto the computer again.
    CopyLocal { item: ContentItem, dir: PathBuf },
}

#[derive(Clone)]
pub(super) struct Step {
    pub(super) label: String,
    /// What undoes it (run in reverse order).
    pub(super) ops: Vec<Op>,
    /// What does it again; worked out while undoing when not known beforehand.
    pub(super) back: Option<Vec<Op>>,
}

/// Steps kept (a long working day's worth).
const KEEP: usize = 5000;

impl App {
    /// Remembers something just done, with what undoes it (nothing while undoing / redoing).
    pub(super) fn record(&mut self, label: impl Into<String>, ops: Vec<Op>, back: Option<Vec<Op>>) {
        if self.replaying || ops.is_empty() {
            return;
        }
        self.history.push(Step { label: label.into(), ops, back });
        if self.history.len() > KEEP {
            self.history.remove(0);
        }
        self.future.clear();
    }

    /// The schedule draft is about to change: remember it as it is.
    pub(super) fn lib_edit_checkpoint(&mut self) {
        let op = Op::Draft { group: self.lib.group, edit: self.lib.edit.clone(), dirty: self.lib.dirty };
        self.record(crate::i18n::t("Breyting á dagskrá", "Schedule change"), vec![op], None);
    }

    /// Ctrl+Z (`redo` false) or Ctrl+Y (`redo` true).
    pub(super) fn undo_redo(&mut self, ctx: &egui::Context, redo: bool) {
        let step = if redo { self.future.pop() } else { self.history.pop() };
        let Some(step) = step else {
            self.toast(if redo { crate::i18n::t("Ekkert til að endurgera", "Nothing to redo") } else { crate::i18n::t("Ekkert til að afturkalla", "Nothing to undo") }, ToastKind::Info);
            return;
        };
        self.replaying = true;
        let mut inverse = Vec::new();
        for op in step.ops.iter().rev().cloned() {
            if let Some(inv) = self.run_op(ctx, op) {
                inverse.push(inv);
            }
        }
        self.replaying = false;
        inverse.reverse();
        let other = Step { label: step.label.clone(), ops: step.back.clone().unwrap_or(inverse), back: Some(step.ops) };
        if redo {
            self.history.push(other);
        } else {
            self.future.push(other);
        }
        self.toast(format!("{}: {}", if redo { crate::i18n::t("Endurgert", "Redone") } else { crate::i18n::t("Afturkallað", "Undone") }, step.label), ToastKind::Info);
    }

    fn player_by_ip(&self, ip: &str) -> Option<usize> {
        self.players.iter().position(|p| p.ip == ip)
    }

    /// Does one operation; returns what would undo it when that's only known now.
    fn run_op(&mut self, ctx: &egui::Context, op: Op) -> Option<Op> {
        match op {
            Op::Draft { group, edit, dirty } => {
                let now = Op::Draft { group: self.lib.group, edit: self.lib.edit.clone(), dirty: self.lib.dirty };
                self.lib.group = group;
                self.lib.edit = edit;
                self.lib.dirty = dirty;
                self.lib.day.selected = None;
                Some(now)
            }
            Op::Level { ip, level, v } => {
                let i = self.player_by_ip(&ip)?;
                let before = self.players[i].sent.as_ref().map(|d| match level {
                    Level::Brightness => d.brightness,
                    Level::Volume => d.volume,
                    Level::Contrast => d.contrast,
                });
                self.apply(ctx, Action::SetLevel(i, level, v));
                before.map(|b| Op::Level { ip, level, v: b })
            }
            Op::Power { ip, on } => {
                let i = self.player_by_ip(&ip)?;
                self.apply(ctx, Action::Power(i, on));
                Some(Op::Power { ip, on: !on })
            }
            Op::Output { ip, out } => {
                let i = self.player_by_ip(&ip)?;
                let before = self.players[i].display.as_ref().map(|d| if d.output == "HDMI2" { "HDMI2" } else { "HDMI1" });
                self.apply(ctx, Action::Output(i, out));
                before.map(|b| Op::Output { ip, out: b })
            }
            Op::Rotate { ip } => {
                let i = self.player_by_ip(&ip)?;
                self.apply(ctx, Action::Rotate(i));
                Some(Op::Rotate { ip })
            }
            Op::Move { serial, group_id } => {
                let pi = self.players.iter().position(|p| p.serial == serial)?;
                let from = self.players[pi].group_id.clone();
                let gi = self.lib.groups.as_ref()?.iter().position(|g| g.id == group_id)?;
                self.move_screen(ctx, pi, gi);
                Some(Op::Move { serial, group_id: from })
            }
            Op::Schedule { group_id, schedule } => {
                let groups = self.lib.groups.clone()?;
                let gi = groups.iter().position(|g| g.id == group_id)?;
                let before = groups[gi].schedule();
                self.lib.group = Some(gi);
                self.lib.edit = schedule.clone();
                self.lib.dirty = false;
                self.save_schedule(ctx, gi, schedule);
                Some(Op::Schedule { group_id, schedule: before })
            }
            Op::Upload { files } => {
                let mut by_folder: Vec<(String, Vec<PathBuf>)> = Vec::new();
                for (p, f) in files {
                    match by_folder.iter_mut().find(|(x, _)| *x == f) {
                        Some((_, v)) => v.push(p),
                        None => by_folder.push((f, vec![p])),
                    }
                }
                for (folder, paths) in by_folder {
                    self.upload_files_to(ctx, paths, &folder);
                }
                None
            }
            Op::DeleteFiles { refs } => {
                let content = self.lib.content.clone().unwrap_or_default();
                let items: Vec<ContentItem> = refs
                    .iter()
                    .filter_map(|(folder, name)| content.iter().filter(|c| !c.is_folder && c.folder == *folder && c.name == *name).max_by(|a, b| a.uploaded.cmp(&b.uploaded)).cloned())
                    .collect();
                if items.is_empty() {
                    self.toast(crate::i18n::t("Skrárnar fundust ekki lengur í efnissafninu.", "The files weren't in the content library any more."), ToastKind::Info);
                } else {
                    // deleting is always asked about first
                    self.lib.confirm = Some(library_ui::confirm_delete(items, false));
                }
                None
            }
            Op::Republish { id, entity, project, autoplay, files } => {
                self.republish_docs(ctx, id, entity, project, autoplay, files);
                None
            }
            Op::DeleteLocal(path) => {
                match std::fs::remove_file(&path) {
                    Ok(()) => self.files.refresh_listing(),
                    Err(e) => self.toast(crate::tf!("Gat ekki tekið „{}“ í burtu: {e}", "Couldn't take “{}” away: {e}", path.display()), ToastKind::Error),
                }
                None
            }
            Op::CopyLocal { item, dir } => {
                self.copy_to_dir(ctx, item, dir);
                None
            }
        }
    }

    /// Ctrl+Z / Ctrl+Y / Ctrl+Shift+Z, unless a text field has the keys or the open
    /// presentation's timeline undoes its own edits (`timeline_had_undo`, read before it drew).
    pub(super) fn undo_keys(&mut self, ctx: &egui::Context, timeline_had_undo: bool, timeline_had_redo: bool) {
        if ctx.wants_keyboard_input() {
            return;
        }
        let (undo, redo) = ctx.input(|i| {
            let z = i.key_pressed(egui::Key::Z);
            (i.modifiers.command && !i.modifiers.shift && z, i.modifiers.command && (i.key_pressed(egui::Key::Y) || (i.modifiers.shift && z)))
        });
        if undo && !timeline_had_undo {
            self.undo_redo(ctx, false);
        }
        if redo && !timeline_had_redo {
            self.undo_redo(ctx, true);
        }
    }

    /// The "Breyta" menu: undo / redo with what they'll do, and the latest steps.
    pub(super) fn edit_menu(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        let u = self.history.last().map(|s| s.label.clone());
        let r = self.future.last().map(|s| s.label.clone());
        if ui.add_enabled(u.is_some(), egui::Button::new(crate::tf!("Afturkalla {}   Ctrl+Z", "Undo {}   Ctrl+Z", u.clone().map(|l| format!("„{l}“")).unwrap_or_default()))).clicked() {
            ui.close_menu();
            self.undo_redo(ctx, false);
        }
        if ui.add_enabled(r.is_some(), egui::Button::new(crate::tf!("Endurgera {}   Ctrl+Y", "Redo {}   Ctrl+Y", r.clone().map(|l| format!("„{l}“")).unwrap_or_default()))).clicked() {
            ui.close_menu();
            self.undo_redo(ctx, true);
        }
        if !self.history.is_empty() {
            ui.separator();
            ui.label(RichText::new(crate::tf!("Saga ({} skref)", "History ({} steps)", self.history.len())).small().color(c_muted()));
            let n = self.history.len();
            let mut back_to: Option<usize> = None;
            for (k, s) in self.history.iter().enumerate().rev().take(12) {
                if ui.button(RichText::new(&s.label).size(12.5)).on_hover_text(crate::i18n::t("Afturkalla allt að og með þessu", "Undo everything up to and including this")).clicked() {
                    back_to = Some(k);
                }
            }
            if let Some(k) = back_to {
                ui.close_menu();
                for _ in k..n {
                    self.undo_redo(ctx, false);
                }
            }
        }
        ui.separator();
        // the cached copies of BSN.cloud files (videos for the timeline, pictures for previews)
        let (files, bytes) = crate::library::cache_usage(self.history.is_empty());
        let r = ui
            .add_enabled(files > 0, egui::Button::new(crate::i18n::t("🗑  Hreinsa skyndiminni…", "🗑  Clear the cache…")))
            .on_hover_text(crate::tf!(
                "{} skrár ({}) sem BrightIdea hefur sótt til að forskoða og spila. Þær sækjast aftur þegar þarf.",
                "{} files ({}) BrightIdea has fetched to preview and play. They are fetched again when needed.",
                files,
                library_ui::size_text(bytes)
            ))
            .on_disabled_hover_text(crate::i18n::t("Skyndiminnið er tómt.", "The cache is empty."));
        if r.clicked() {
            ui.close_menu();
            self.confirm_clear_cache = Some((files, bytes));
        }
    }
}

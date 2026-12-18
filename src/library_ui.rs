//! The account views: content library, presentations and schedules (child of app.rs).

use super::*;
use crate::library::{self, ContentItem, Group, NewEntry, PresFile, Presentation, PresentationDetail, UploadResult};
use super::explorer::{paint_icon, ExEvent, Explorer};
use super::images::{Source, ViewItem};

#[path = "plan_ui.rs"]
mod plan_ui;
#[path = "timeline.rs"]
mod timeline;
#[path = "dayplan.rs"]
mod dayplan;

/// The "are you sure?" question before deleting library files (`record`: remember it for
/// Afturkalla).
pub(super) fn confirm_delete(items: Vec<ContentItem>, record: bool) -> Confirm {
    Confirm::DeleteContent(items, record)
}
use chrono::{Datelike, NaiveDate};

#[derive(Clone, Copy, PartialEq, Default)]
pub(super) enum View {
    #[default]
    Screens,
    Content,
    Presentations,
    Schedule,
}

pub(super) enum LibMsg {
    Content(Result<Vec<ContentItem>, String>),
    Presentations(Result<Vec<Presentation>, String>),
    Groups(Result<Vec<Group>, String>),
    UploadProgress { job: usize, frac: f32 },
    UploadDone { job: usize, result: Result<UploadResult, String> },
    /// Files deleted from the library; `restore` holds copies kept to undo it with.
    Deleted { name: String, result: Result<(), String>, restore: Vec<(PathBuf, String)>, refs: Vec<(String, String)>, record: bool },
    /// A schedule saved; with the group's id, schedule and name before it (for Afturkalla).
    ScheduleSaved(Result<Group, String>, Option<(String, Vec<Value>, String)>),
    Detail { id: String, result: Result<PresentationDetail, String> },
    /// A presentation published again; with its entity and documents before and after when the
    /// change can be undone.
    Republished { id: String, result: Result<Option<(Value, library::Docs, library::Docs)>, String> },
    PlayerDetail { id: String, result: Result<PresentationDetail, String> },
    /// A screen was moved to another group (by serial number).
    Moved { serial: String, group_id: String, group_name: String, name: String, result: Result<(), String>, from: Option<String> },
    /// A group or presentation made or deleted (texts for success and failure; what to read again).
    Changed { ok: String, fail: String, result: Result<(), String>, groups: bool, presentations: bool },
}

/// The preview player for one presentation.


/// A library item for a presentation file: the library's own entry when found (it has the
/// thumbnail), otherwise one made from the presentation's file entry.
fn item_for_file(f: &PresFile, content: &[ContentItem]) -> ContentItem {
    content.iter().find(|c| c.id == f.id).or_else(|| content.iter().find(|c| c.name == f.name)).cloned().unwrap_or_else(|| ContentItem {
        id: f.id.clone(),
        name: f.name.clone(),
        size: f.size,
        media: f.media.clone(),
        folder: "\\".into(),
        uploaded: String::new(),
        hash: f.hash.clone(),
        is_folder: false,
        file_url: f.url.clone(),
        thumb_url: String::new(),
    })
}

/// A presentation opened for editing.
pub(super) struct OpenPres {
    id: String,
    name: String,
    detail: Option<PresentationDetail>,
    loading: bool,
    /// The presentation on a timeline (ReelNotes' editor timeline).
    tl: timeline::Timeline,
    /// The content library beside the player, to drag from.
    side: Explorer,
    /// The timeline item whose file is being chosen.
    picking: Option<usize>,
    /// The bottom shows "Dagskrá dagsins" instead of the timeline.
    bottom_day: bool,
    picker: Explorer,
    saving: bool,
    confirm: bool,
    error: Option<String>,
}

pub(super) struct UploadJob {
    name: String,
    frac: f32,
    done: Option<Result<String, String>>,
    /// Where it came from and went (for Afturkalla).
    path: PathBuf,
    folder: String,
    record: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum When {
    Always,
    Days,
    Once,
}

pub(super) struct Draft {
    presentation: Option<usize>,
    when: When,
    days: u8,
    all_day: bool,
    start: String,
    end: String,
    start_date: String,
    ends: bool,
    end_date: String,
    interrupt: bool,
    error: Option<String>,
}

impl Default for Draft {
    fn default() -> Self {
        let today = chrono::Local::now().date_naive();
        Draft {
            presentation: None,
            when: When::Always,
            days: 62,
            all_day: true,
            start: "08:00".into(),
            end: "18:00".into(),
            start_date: today.format("%Y-%m-%d").to_string(),
            ends: false,
            end_date: (today + chrono::Duration::days(30)).format("%Y-%m-%d").to_string(),
            interrupt: false,
            error: None,
        }
    }
}

pub(super) enum Confirm {
    /// Delete these files from the content library (one or several); `true`: remember it for
    /// Afturkalla (false when the delete itself comes from an undo / redo).
    DeleteContent(Vec<ContentItem>, bool),
    PlayAlways { presentation: usize, group: usize, screen: Option<String> },
    MoveScreen { player: usize, group: usize },
}

#[derive(Default)]
pub(super) struct Library {
    /// "Nýr hópur" / "Ný kynning": the name being typed.
    pub(super) name_dialog: Option<NameDialog>,
    /// "Eyða hópnum…" / "Eyða kynningunni…": waiting for a yes.
    pub(super) delete_ask: Option<DeleteAsk>,
    /// Share of the screens column the screen groups take (the line under them is dragged to
    /// move it; 0 = not chosen yet).
    pub(super) groups_frac: f32,
    pub(super) content: Option<Vec<ContentItem>>,
    presentations: Option<Vec<Presentation>>,
    pub(super) groups: Option<Vec<Group>>,
    loading_content: bool,
    loading_presentations: bool,
    loading_groups: bool,
    uploads: Vec<UploadJob>,
    error: Option<String>,
    /// Group whose schedule is being edited, the edited copy, and whether it changed.
    pub(super) group: Option<usize>,
    pub(super) edit: Vec<Value>,
    pub(super) dirty: bool,
    saving: bool,
    draft: Draft,
    play_group: Option<usize>,
    play_dialog: Option<usize>,
    pub(super) confirm: Option<Confirm>,
    /// The content library's file browser (its `path` is the open folder).
    explorer: Explorer,
    /// Presentation being read for the preview window (id, name).
    playing: Option<(String, String)>,
    /// `--sample-library`: show made-up content without signing in (to look at the browser).
    pub(super) sample: bool,
    open: Option<OpenPres>,
    pres_filter: String,
    group_filter: String,
    pres_selected: Option<usize>,
    /// The "Setja á dagskrá" window is open.
    add_open: bool,
    /// "Dagskrá dagsins" in the open presentation.
    pub(super) day: dayplan::DayState,
}

const DAYS_IS: [&str; 7] = ["Sun", "Mán", "Þri", "Mið", "Fim", "Fös", "Lau"];
const WEEK_ORDER: [usize; 7] = [1, 2, 3, 4, 5, 6, 0];

fn days_is(mask: u8) -> String {
    match mask {
        127 => "Alla daga".into(),
        62 => "Virka daga".into(),
        65 => "Um helgar".into(),
        0 => "Engan dag".into(),
        m => WEEK_ORDER.iter().filter(|&&i| m & (1 << i) != 0).map(|&i| DAYS_IS[i]).collect::<Vec<_>>().join(", "),
    }
}

pub(super) fn size_text(b: u64) -> String {
    if b >= 1 << 30 {
        format!("{:.1} GB", b as f64 / (1u64 << 30) as f64)
    } else if b >= 1 << 20 {
        format!("{:.1} MB", b as f64 / (1u64 << 20) as f64)
    } else {
        format!("{} KB", b.div_ceil(1024))
    }
}

fn date_text(iso: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(iso)
        .map(|d| d.with_timezone(&chrono::Local).format("%d.%m.%Y").to_string())
        .unwrap_or_else(|_| iso.split('T').next().unwrap_or("").to_string())
}

fn parse_hm(s: &str) -> Option<u32> {
    let (h, m) = s.trim().split_once(':')?;
    let (h, m) = (h.parse::<u32>().ok()?, m.parse::<u32>().ok()?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}


fn media_is(m: &str) -> &str {
    match m {
        "Image" => "Mynd",
        "Video" => "Myndband",
        "Audio" => "Hljóð",
        "Font" => "Letur",
        "Text" => "Texti",
        "WebPage" | "DeviceWebPage" => "Vefsíða",
        "" => "—",
        other => other,
    }
}

/// A plain sentence for one schedule entry in BSN format.
fn describe(e: &Value) -> (String, String) {
    let name = e.get("presentationName").and_then(|x| x.as_str()).unwrap_or("Kynning").to_string();
    let recurring = e.get("isRecurrent").and_then(|x| x.as_bool()).unwrap_or(false);
    let start = e.get("startTime").and_then(|x| x.as_str()).unwrap_or("00:00:00");
    let minutes = library::duration_minutes(e.get("duration").and_then(|x| x.as_str()).unwrap_or("1.00:00:00"));
    let start_m = parse_hm(&start[..start.len().min(5)]).unwrap_or(0);
    let time = if minutes >= 1440 {
        "allan daginn".to_string()
    } else {
        let end = (start_m + minutes) % 1440;
        format!("kl. {:02}:{:02}–{:02}:{:02}", start_m / 60, start_m % 60, end / 60, end % 60)
    };
    let interrupt = e.get("interruptScheduling").and_then(|x| x.as_bool()).unwrap_or(false);
    let mut when = if recurring {
        let days = library::days_mask(e.get("daysOfWeek").and_then(|x| x.as_str()).unwrap_or("EveryDay"));
        let mut w = format!("{}, {time}", days_is(days));
        let from = e.get("recurrenceStartDate").and_then(|x| x.as_str()).map(date_text).unwrap_or_default();
        let to = e.get("recurrenceEndDate").and_then(|x| x.as_str()).map(date_text);
        match to {
            Some(t) if !t.is_empty() => w.push_str(&format!(" · {from}–{t}")),
            _ if !from.is_empty() => w.push_str(&format!(" · frá {from}")),
            _ => {}
        }
        w
    } else {
        let d = e.get("eventDate").and_then(|x| x.as_str()).map(date_text).unwrap_or_default();
        format!("{d}, {time}")
    };
    if interrupt {
        when.push_str(" · grípur inn í");
    }
    (name, when)
}

/// Made-up library contents for `--sample-library` (no account needed).
pub(super) fn sample_content() -> Vec<ContentItem> {
    let item = |name: &str, folder: &str, media: &str, size: u64, date: &str| ContentItem {
        id: format!("{folder}{name}"),
        name: name.into(),
        size,
        media: media.into(),
        folder: folder.into(),
        uploaded: format!("{date}T10:15:00Z"),
        hash: String::new(),
        is_folder: media == "Folder",
        file_url: String::new(),
        thumb_url: String::new(),
    };
    vec![
        item("Kaffihús", "\\", "Folder", 0, "2026-06-05"),
        item("Myndbönd", "\\", "Folder", 0, "2026-04-30"),
        item("Árstíðir", "\\", "Folder", 0, "2026-11-04"),
        item("Vetur", "\\Kaffihús\\", "Folder", 0, "2026-09-05"),
        item("Sumar", "\\Kaffihús\\", "Folder", 0, "2026-04-08"),
        item("Viðburðir", "\\Kaffihús\\", "Folder", 0, "2026-04-19"),
        item("hadegisrettir.jpg", "\\Kaffihús\\", "Image", 1_254_000, "2026-03-27"),
        item("kaffi-vikunnar.png", "\\Kaffihús\\", "Image", 845_000, "2026-11-04"),
        item("haustlitir.mp4", "\\Myndbönd\\", "Video", 48_200_000, "2025-09-25"),
        item("opnunartimar.jpg", "\\", "Image", 1_200_000, "2024-03-27"),
        item("rolegt-undirspil.mp3", "\\", "Audio", 5_400_000, "2025-12-01"),
    ]
}

/// Made-up presentations and screen groups for `--sample-library`.
pub(super) fn sample_plan() -> (Vec<Presentation>, Vec<Group>) {
    let p = |id: &str, name: &str, model: &str| Presentation {
        id: id.into(),
        name: name.into(),
        status: "Published".into(),
        model: model.into(),
        modified: "2026-11-04T09:20:00Z".into(),
        thumb_url: String::new(),
    };
    let pres = vec![p("1", "Hádegisseðill", "HD224"), p("2", "Kaffibarinn", "XT1143"), p("3", "Stemning í anddyri", "XT1143"), p("4", "Vetrartilboð", "HD224")];
    let today = chrono::Local::now().date_naive();
    let entry = |pi: usize, recurring: bool, days: u8, start: u32, dur: u32, interrupt: bool| {
        library::entry_json(&NewEntry {
            presentation_id: pres[pi].id.clone(),
            presentation_name: pres[pi].name.clone(),
            recurring,
            days,
            start_minutes: start,
            duration_minutes: dur,
            start_date: today,
            end_date: None,
            interrupt,
        })
    };
    let group = |id: &str, name: &str, devices: u64, schedule: Vec<Value>| Group {
        id: id.into(),
        name: name.into(),
        devices,
        entity: serde_json::json!({ "id": id, "name": name, "devicesCount": devices, "schedule": schedule }),
    };
    let groups = vec![
        group("10", "Allir skjáir", 4, vec![entry(1, true, 127, 0, 1440, false)]),
        group("11", "Kaffibar", 2, vec![entry(0, true, 62, 7 * 60, 11 * 60, false), entry(2, true, 65, 9 * 60, 10 * 60, false), entry(3, false, 0, 12 * 60, 120, true)]),
        group("12", "Fundarsalir", 3, vec![]),
    ];
    (pres, groups)
}

impl Library {
    /// A presentation is open for editing.
    pub(super) fn editing(&self) -> bool {
        self.open.is_some()
    }

    /// Whether the open presentation's timeline has its own steps to undo / redo.
    pub(super) fn timeline_undo_state(&self) -> (bool, bool) {
        self.open.as_ref().map(|o| (o.tl.can_undo() && !o.bottom_day, o.tl.can_redo() && !o.bottom_day)).unwrap_or((false, false))
    }

    pub(super) fn set_sample_plan(&mut self, pres: Vec<Presentation>, groups: Vec<Group>) {
        self.group = Some(1);
        self.edit = groups[1].schedule();
        self.presentations = Some(pres);
        self.groups = Some(groups);
    }

    /// `--open-sample`: the sample "Hádegisseðill" open on its timeline (no account needed).
    pub(super) fn open_sample(&mut self) {
        let content = self.content.clone().unwrap_or_default();
        let pick = |name: &str| content.iter().find(|c| c.name == name).cloned();
        let seq: Vec<(&str, &str, Option<u32>)> = vec![
            ("hadegisrettir.jpg", "Image", Some(15)),
            ("kaffi-vikunnar.png", "Image", Some(10)),
            ("haustlitir.mp4", "Video", None),
            ("opnunartimar.jpg", "Image", Some(8)),
        ];
        let files: Vec<PresFile> = seq
            .iter()
            .filter_map(|(n, _, _)| pick(n))
            .map(|c| PresFile { url: c.file_url.clone(), id: c.id.clone(), name: c.name.clone(), kind: "Media".into(), media: c.media.clone(), size: c.size, hash: String::new() })
            .collect();
        let sequence = seq
            .iter()
            .enumerate()
            .map(|(i, (n, k, s))| library::PlayItem { state: format!("s{i}"), file: n.to_string(), kind: k.to_string(), secs: *s })
            .collect();
        let d = PresentationDetail {
            entity: serde_json::json!({ "id": "1", "name": "Hádegisseðill", "deviceModel": "HD224", "status": "Published" }),
            files,
            groups: vec!["Kaffibar".into()],
            durations: Default::default(),
            sequence,
        };
        let mut tl = timeline::Timeline::default();
        tl.load(&d, &content);
        tl.selected = Some(1);
        self.open = Some(OpenPres {
            id: "1".into(),
            name: "Hádegisseðill".into(),
            detail: Some(d),
            loading: false,
            tl,
            side: Explorer::default(),
            bottom_day: std::env::args().any(|a| a == "--open-day"),
            picking: None,
            picker: Explorer::default(),
            saving: false,
            confirm: false,
            error: None,
        });
    }

    /// The open library folder as shown to the person ("Efnissafn › Shared").
    pub(super) fn drop_folder_label(&self) -> String {
        let parts: Vec<&str> = self.explorer.path.split('\\').filter(|p| !p.is_empty()).collect();
        if parts.is_empty() {
            "Efnissafn".into()
        } else {
            format!("Efnissafn › {}", parts.join(" › "))
        }
    }
}

impl App {
    // ---------- loading ----------

    fn lib_spawn(&self, ctx: &egui::Context, f: impl FnOnce(Tokens) -> LibMsg + Send + 'static, fail: impl FnOnce(String) -> LibMsg + Send + 'static) {
        let session = self.session.clone();
        self.spawn(ctx, move || {
            Msg::Lib(match bsn::session_tokens(&session) {
                Ok(t) => f(t),
                Err(e) => fail(e),
            })
        });
    }

    pub(super) fn load_library(&mut self, ctx: &egui::Context, view: View) {
        if !self.signed_in() {
            return;
        }
        match view {
            View::Content if !self.lib.loading_content => {
                self.lib.loading_content = true;
                self.lib_spawn(ctx, |t| LibMsg::Content(library::content(&t)), |e| LibMsg::Content(Err(e)));
            }
            View::Presentations | View::Schedule => {
                if !self.lib.loading_presentations {
                    self.lib.loading_presentations = true;
                    self.lib_spawn(ctx, |t| LibMsg::Presentations(library::presentations(&t)), |e| LibMsg::Presentations(Err(e)));
                }
                if !self.lib.loading_groups {
                    self.lib.loading_groups = true;
                    self.lib_spawn(ctx, |t| LibMsg::Groups(library::groups(&t)), |e| LibMsg::Groups(Err(e)));
                }
            }
            _ => {}
        }
    }

    pub(super) fn upload_files(&mut self, ctx: &egui::Context, files: Vec<PathBuf>) {
        let folder = self.lib.explorer.path.clone();
        self.upload_files_to(ctx, files, &folder);
    }

    /// Uploads files into a given folder of the content library (a file with the same name
    /// there is replaced).
    pub(super) fn upload_files_to(&mut self, ctx: &egui::Context, files: Vec<PathBuf>, target: &str) {
        if !self.signed_in() {
            self.toast("Skráðu þig inn á BrightSign aðganginn til að hlaða upp efni", ToastKind::Error);
            return;
        }
        for path in files.into_iter().filter(|p| p.is_file()) {
            let job = self.lib.uploads.len();
            let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            // Files go into the folder they were dropped on (by default the one open in Efni).
            let folder = library::norm_path(target);
            self.lib.uploads.push(UploadJob { name, frac: 0.0, done: None, path: path.clone(), folder: folder.clone(), record: !self.replaying });
            // A file with the same name in that folder is replaced (and swapped in its presentations).
            let file_name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            let existing = self
                .lib
                .content
                .as_ref()
                .and_then(|all| all.iter().find(|c| !c.is_folder && c.folder == folder && c.name.eq_ignore_ascii_case(&file_name)).cloned());
            let session = self.session.clone();
            let tx = self.tx.clone();
            let c = ctx.clone();
            thread::spawn(move || {
                let progress = |frac: f32| {
                    let _ = tx.send(Msg::Lib(LibMsg::UploadProgress { job, frac }));
                    c.request_repaint();
                };
                let result = bsn::session_tokens(&session).and_then(|t| library::upload_replacing(&t, &path, &folder, existing, &progress));
                let _ = tx.send(Msg::Lib(LibMsg::UploadDone { job, result }));
                c.request_repaint();
            });
        }
    }

    pub(super) fn on_lib(&mut self, ctx: &egui::Context, m: LibMsg) {
        let lib = &mut self.lib;
        match m {
            LibMsg::Content(r) => {
                lib.loading_content = false;
                match r {
                    Ok(c) => {
                        // Files from Safn that were dropped on a timeline go onto it now.
                        if let Some(o) = lib.open.as_mut() {
                            o.tl.resolve_pending(&c);
                        }
                        lib.content = Some(c);
                        lib.error = None;
                    }
                    Err(e) => lib.error = Some(e),
                }
            }
            LibMsg::Presentations(r) => {
                lib.loading_presentations = false;
                match r {
                    Ok(p) => lib.presentations = Some(p),
                    Err(e) => lib.error = Some(e),
                }
            }
            LibMsg::Groups(r) => {
                lib.loading_groups = false;
                match r {
                    Ok(g) => {
                        if lib.group.is_none_or(|i| i >= g.len()) {
                            lib.group = if g.is_empty() { None } else { Some(0) };
                        }
                        if !lib.dirty {
                            lib.edit = lib.group.and_then(|i| g.get(i)).map(|g| g.schedule()).unwrap_or_default();
                        }
                        lib.groups = Some(g);
                    }
                    Err(e) => lib.error = Some(e),
                }
            }
            LibMsg::UploadProgress { job, frac } => {
                if let Some(j) = lib.uploads.get_mut(job) {
                    j.frac = frac;
                }
            }
            LibMsg::UploadDone { job, result } => {
                // A new file can be undone (it's deleted again, after asking).
                if let (Ok(UploadResult::Uploaded(_)), Some(j)) = (&result, lib.uploads.get(job)) {
                    if j.record {
                        let (label, refs, files) = (format!("Hlaðið upp „{}“", j.name), vec![(j.folder.clone(), j.name.clone())], vec![(j.path.clone(), j.folder.clone())]);
                        self.record(label, vec![undo::Op::DeleteFiles { refs }], Some(vec![undo::Op::Upload { files }]));
                    }
                }
                let lib = &mut self.lib;
                let (name, text) = match lib.uploads.get_mut(job) {
                    Some(j) => {
                        j.frac = 1.0;
                        let r = match &result {
                            Ok(UploadResult::Uploaded(_)) => Ok("Komið í efnissafnið".to_string()),
                            Ok(UploadResult::AlreadyThere) => Ok("Var þegar í efnissafninu (eins skrá)".to_string()),
                            Ok(UploadResult::Replaced { presentations, failed, temp_name }) => {
                                let mut t = if *presentations == 0 {
                                    "Eldri útgáfu skipt út (engin kynning notaði hana)".to_string()
                                } else {
                                    format!("Skipt út – {presentations} kynning(ar) birtar aftur; skjáirnir sýna nýju útgáfuna við næstu tengingu")
                                };
                                if let Some(n) = temp_name {
                                    t.push_str(&format!(". BSN.cloud leyfði ekki sama nafn, svo nýja skráin heitir „{n}“"));
                                }
                                if failed.is_empty() {
                                    Ok(t)
                                } else {
                                    Err(format!("{t}. Tókst ekki í: {}. Eldri útgáfan var því ekki fjarlægð.", failed.join("; ")))
                                }
                            }
                            Err(e) => Err(e.clone()),
                        };
                        j.done = Some(r.clone());
                        (j.name.clone(), r)
                    }
                    None => return,
                };
                match text {
                    Ok(t) => self.toast(format!("„{name}“: {t}"), ToastKind::Ok),
                    Err(e) => self.toast(format!("„{name}“ fór ekki upp: {e}"), ToastKind::Error),
                }
                if self.lib.uploads.iter().all(|j| j.done.is_some()) {
                    self.load_library(ctx, View::Content);
                }
            }
            LibMsg::Deleted { name, result, restore, refs, record } => match result {
                Ok(()) => {
                    if record && !restore.is_empty() {
                        self.record(format!("Eytt: {name}"), vec![undo::Op::Upload { files: restore }], Some(vec![undo::Op::DeleteFiles { refs }]));
                    }
                    self.toast(format!("„{name}“ var eytt úr efnissafninu (Ctrl+Z setur það aftur inn)"), ToastKind::Info);
                    self.load_library(ctx, View::Content);
                }
                Err(e) => {
                    self.toast(format!("Gat ekki eytt öllu ({name}): {e}"), ToastKind::Error);
                    self.load_library(ctx, View::Content);
                }
            },
            LibMsg::Detail { id, result } => {
                if let Some(o) = lib.open.as_mut().filter(|o| o.id == id) {
                    o.loading = false;
                    match result {
                        Ok(d) => {
                            o.tl.load(&d, lib.content.as_deref().unwrap_or(&[]));
                            o.detail = Some(d);
                            o.error = None;
                        }
                        Err(e) => o.error = Some(e),
                    }
                }
            }
            LibMsg::PlayerDetail { id, result } => {
                if let Some((pid, name)) = lib.playing.take().filter(|(pid, _)| *pid == id) {
                    let _ = pid;
                    match result {
                        Ok(d) => self.play_in_viewer(ctx, &name, &d),
                        Err(e) => self.toast(format!("Gat ekki opnað „{name}“: {e}"), ToastKind::Error),
                    }
                }
            }
            LibMsg::Republished { id, result } => {
                let name = lib.open.as_ref().map(|o| o.name.clone()).unwrap_or_default();
                if let Some(o) = lib.open.as_mut().filter(|o| o.id == id) {
                    o.saving = false;
                }
                match result {
                    Ok(docs) => {
                        if let Some((entity, before, after)) = docs {
                            let op = |d: library::Docs| undo::Op::Republish { id: id.clone(), entity: entity.clone(), project: d.project, autoplay: d.autoplay, files: d.files };
                            self.record(format!("Kynningin „{name}“ birt"), vec![op(before)], Some(vec![op(after)]));
                        }
                        self.toast(format!("„{name}“ var birt aftur með nýja efninu. Skjáirnir sækja það við næstu tengingu."), ToastKind::Ok);
                        if self.lib.open.as_ref().is_some_and(|o| o.id == id) {
                            self.open_presentation(ctx, id, name);
                        }
                    }
                    Err(e) => {
                        if let Some(o) = self.lib.open.as_mut() {
                            o.error = Some(e.clone());
                        }
                        self.toast(format!("Kynningin var ekki vistuð: {e}"), ToastKind::Error);
                    }
                }
            }
            LibMsg::Changed { ok, fail, result, groups, presentations } => match result {
                Ok(()) => {
                    self.toast(ok, ToastKind::Ok);
                    if groups {
                        self.lib.groups = None;
                    }
                    if presentations {
                        self.lib.presentations = None;
                    }
                    self.load_library(ctx, View::Presentations);
                }
                Err(e) => self.toast(format!("{fail}: {e}"), ToastKind::Error),
            },
            LibMsg::Moved { serial, group_id, group_name, name, result, from } => match result {
                Ok(()) => {
                    if let Some(from) = from.filter(|f| !f.is_empty()) {
                        self.record(
                            format!("„{name}“ færður í „{group_name}“"),
                            vec![undo::Op::Move { serial: serial.clone(), group_id: from }],
                            Some(vec![undo::Op::Move { serial: serial.clone(), group_id: group_id.clone() }]),
                        );
                    }
                    for p in self.players.iter_mut().filter(|p| p.serial == serial) {
                        p.group_id = group_id.clone();
                        p.group_name = group_name.clone();
                    }
                    self.toast(format!("„{name}“ er kominn í hópinn „{group_name}“ og spilar dagskrá hans við næstu tengingu."), ToastKind::Ok);
                    // The groups' screen counts and the account's device list changed.
                    self.load_library(ctx, View::Schedule);
                    self.load_cloud_devices(ctx);
                }
                Err(e) => self.toast(format!("Gat ekki fært „{name}“ í hópinn „{group_name}“: {e}"), ToastKind::Error),
            },
            LibMsg::ScheduleSaved(r, before) => {
                if let (Ok(g), Some((gid, old, gname))) = (&r, before) {
                    let after = g.schedule();
                    if old != after {
                        self.record(format!("Dagskrá „{gname}“ vistuð"), vec![undo::Op::Schedule { group_id: gid.clone(), schedule: old }], Some(vec![undo::Op::Schedule { group_id: gid, schedule: after }]));
                    }
                }
                let lib = &mut self.lib;
                lib.saving = false;
                match r {
                    Ok(g) => {
                        let name = g.name.clone();
                        // the saved group's slot (found by id: an undo may save another group)
                        let slot_i = lib.groups.as_ref().and_then(|gs| gs.iter().position(|x| x.id == g.id));
                        if lib.group == slot_i {
                            lib.edit = g.schedule();
                            lib.dirty = false;
                        }
                        if let (Some(groups), Some(i)) = (lib.groups.as_mut(), slot_i) {
                            if let Some(slot) = groups.get_mut(i) {
                                *slot = g;
                            }
                        }
                        self.toast(format!("Tímaáætlun hópsins „{name}“ var vistuð. Skjáirnir sækja hana við næstu tengingu."), ToastKind::Ok);
                    }
                    Err(e) => self.toast(format!("Tímaáætlunin var ekki vistuð: {e}"), ToastKind::Error),
                }
            }
        }
    }

    pub(super) fn save_schedule(&mut self, ctx: &egui::Context, group: usize, schedule: Vec<Value>) {
        let Some(g) = self.lib.groups.as_ref().and_then(|g| g.get(group)) else { return };
        let id = g.id.clone();
        // what the group had, so Afturkalla can save it back
        let before = (!self.replaying).then(|| (g.id.clone(), g.schedule(), g.name.clone()));
        self.lib.saving = true;
        self.lib_spawn(ctx, move |t| LibMsg::ScheduleSaved(library::save_schedule(&t, &id, schedule), before), |e| LibMsg::ScheduleSaved(Err(e), None));
    }

    /// Publishes a presentation with given documents (Afturkalla / Endurgera of a timeline save).
    pub(super) fn republish_docs(&mut self, ctx: &egui::Context, id: String, entity: Value, project: Value, autoplay: Value, files: Vec<Value>) {
        if let Some(o) = self.lib.open.as_mut().filter(|o| o.id == id) {
            o.saving = true;
        }
        let id2 = id.clone();
        self.lib_spawn(
            ctx,
            move |t| LibMsg::Republished { result: library::publish_docs(&t, &entity, project, autoplay, files).map(|_| None), id },
            move |e| LibMsg::Republished { id: id2, result: Err(e) },
        );
    }

    // ---------- drawing ----------

    /// Document tabs over the middle, drawn like ReelNotes' "Rýna" / "Klippa" tabs
    /// (ui.rs `doc_tab`): the open tab in the panel grey with a line along its top.
    pub(super) fn tabs_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("tabs")
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(c_bg()).inner_margin(egui::Margin { left: 8, right: 8, top: 5, bottom: 0 }))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 1.0;
                    let editing = self.lib.open.as_ref().map(|o| o.name.clone());
                    for (v, label, tip) in [
                        (View::Screens, "▶  Skjáir og kynningar", "Skjáirnir og kynningarnar sem þeir spila (Ctrl+1)"),
                        (View::Content, "🗀  Efni", "Efnissafnið í BrightSign aðganginum (Ctrl+2)"),
                        (View::Schedule, "📅  Tímaáætlun", "Hvað hver skjáahópur spilar og hvenær (Ctrl+3)"),
                    ] {
                        let label = match (&editing, v) {
                            (Some(n), View::Screens) => format!("✂  {n}"),
                            _ => label.to_string(),
                        };
                        if doc_tab(ui, &label, tip, self.view == v) && self.view != v {
                            self.view = v;
                            self.load_library(ctx, v);
                        }
                    }
                });
            });
    }

    /// Skjáir og kynningar: the presentation tiles beside the list of screens.
    pub(super) fn screen_tiles(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        if self.lib.sample {
            let total = ui.available_height();
            let groups_h = self.groups_height(total);
            self.group_tiles(ctx, ui, groups_h);
            self.groups_split(ui, total);
            self.presentation_list_view(ctx, ui, true);
            return;
        }
        if !self.signed_in() {
            card().inner_margin(egui::Margin::same(24)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("Kynningar").size(22.0).strong().color(c_text()));
                ui.add_space(6.0);
                ui.label(RichText::new("Kynningarnar eru geymdar í BrightSign aðganginum þínum (BSN.cloud). Skráðu þig inn til að sjá þær hér og draga þær yfir skjáina.").color(c_muted()));
                ui.add_space(14.0);
                if ui.add_sized([200.0, 40.0], primary_btn("👤  Skrá inn")).clicked() {
                    self.show_account = true;
                }
            });
            return;
        }
        if !self.account.loaded_devices && self.account.network.is_none() {
            ui.label(RichText::new("Sæki upplýsingar úr aðganginum…").color(c_muted()));
            return;
        }
        // Fetch the presentations and screen groups the first time (not again after an error).
        if self.lib.error.is_none() && (self.lib.presentations.is_none() || self.lib.groups.is_none()) {
            self.load_library(ctx, View::Presentations);
        }
        if let Some(e) = self.lib.error.clone() {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(e).color(c_red()));
                if ui.add(secondary_btn("Reyna aftur")).clicked() {
                    self.lib.error = None;
                }
            });
            ui.add_space(8.0);
        }
        // The screen groups on top (drop screens and presentations on them), the
        // presentations below.
        let total = ui.available_height();
        let groups_h = self.groups_height(total);
        self.group_tiles(ctx, ui, groups_h);
        self.groups_split(ui, total);
        self.presentation_list_view(ctx, ui, true);
    }

    /// Height of the screen groups above the presentations (the person moves the split).
    fn groups_height(&self, total: f32) -> f32 {
        let frac = if self.lib.groups_frac > 0.0 { self.lib.groups_frac } else { 0.36 };
        (total * frac).clamp(90.0, (total - 140.0).max(90.0))
    }

    /// The line between the screen groups and the presentations: drag it up or down.
    fn groups_split(&mut self, ui: &mut egui::Ui, total: f32) {
        let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 12.0), egui::Sense::drag());
        let resp = resp.on_hover_text("Dragðu til að færa skilin milli skjáhópa og kynninga");
        let hot = resp.hovered() || resp.dragged();
        if hot {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
        }
        let c = r.center();
        let col = if hot { c_accent() } else { c_border() };
        ui.painter().line_segment([egui::pos2(c.x - 28.0, c.y), egui::pos2(c.x + 28.0, c.y)], Stroke::new(if hot { 3.0 } else { 2.0 }, col));
        if resp.dragged() && total > 0.0 {
            let h = self.groups_height(total) + resp.drag_delta().y;
            self.lib.groups_frac = (h / total).clamp(0.08, 0.92);
        }
        if resp.drag_stopped() {
            // remembered at once (and the next time ReelNotes opens)
            self.save_store();
        }
    }

    /// Whether screen `p` is in group `g` (sample screens are in the first sample group).
    fn in_group(&self, p: &Player, g: &Group, first: bool) -> bool {
        if !p.group_id.is_empty() {
            return p.group_id == g.id;
        }
        if !p.group_name.is_empty() {
            return p.group_name == g.name;
        }
        self.lib.sample && first
    }

    /// The screen groups as tiles: a screen dropped on one moves into that group, a
    /// presentation dropped on one plays on every screen in it.
    pub(super) fn group_tiles(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, height: f32) {
        let Some(groups) = self.lib.groups.clone() else {
            card().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Skjáahópar").size(15.0).color(Color32::WHITE));
                    ui.spinner();
                });
            });
            return;
        };
        let pres_drag = egui::DragAndDrop::payload::<Presentation>(ctx);
        let screen_drag = egui::DragAndDrop::payload::<ScreenDrag>(ctx);
        let mut play: Option<(Presentation, usize)> = None;
        let mut move_to: Option<(usize, usize)> = None;
        let mut open: Option<usize> = None;
        // Each group's screens (place in the list, name, status colour), alphabetically.
        let members: Vec<Vec<(usize, String, Color32)>> = groups
            .iter()
            .enumerate()
            .map(|(gi, g)| {
                let mut v: Vec<(usize, String, Color32)> = self
                    .players
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| self.in_group(p, g, gi == 0))
                    .map(|(i, p)| {
                        let dot = if p.demo {
                            c_accent()
                        } else {
                            match p.online {
                                Some(true) => c_green(),
                                Some(false) => c_red(),
                                None => Color32::from_gray(110),
                            }
                        };
                        (i, p.title(), dot)
                    })
                    .collect();
                v.sort_by_key(|(_, n, _)| super::sort_key(n));
                v
            })
            .collect();
        let chosen_screen = self.selected;
        let mut pick_screen: Option<usize> = None;
        let mut new_group = false;
        let mut ask_delete: Option<usize> = None;
        card().inner_margin(egui::Margin::same(10)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new("Skjáahópar").size(15.0).color(Color32::WHITE));
                ui.label(RichText::new(format!("{}", groups.len())).small().color(c_muted()));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(secondary_btn("+  Nýr hópur")).on_hover_text("Búa til nýjan skjáhóp").clicked() {
                        new_group = true;
                    }
                    ui.add(egui::TextEdit::singleline(&mut self.lib.group_filter).hint_text("🔍 Leita að hópi").desired_width(170.0));
                });
            });
            ui.label(RichText::new("Hver skjár er takki á flís síns hóps: dragðu hann á annan hóp til að færa hann þangað. Dragðu kynningu á hóp til að spila hana á öllum skjám hópsins. Tvísmelltu á heiti hóps til að sjá tímaáætlun hans, hægrismelltu til að eyða honum.").small().color(c_muted()));
            ui.add_space(4.0);
            let f = self.lib.group_filter.to_lowercase();
            let released = ctx.input(|i| i.pointer.any_released());
            let pointer = ctx.pointer_latest_pos();
            egui::ScrollArea::vertical().id_salt("group-tiles").max_height(height).auto_shrink([false, true]).show(ui, |ui| {
                let gap = 8.0;
                let avail = ui.available_width();
                let cols = ((avail + gap) / (190.0 + gap)).floor().max(1.0);
                let tile_w = ((avail - gap * (cols - 1.0)) / cols).floor() - 2.0;
                ui.with_layout(Layout::left_to_right(Align::Min).with_main_wrap(true), |ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(gap, gap);
                    for (gi, g) in groups.iter().enumerate().filter(|(_, g)| f.is_empty() || g.name.to_lowercase().contains(&f)) {
                        let sched = g.schedule();
                        let now = plan_ui::playing_now(&sched).and_then(|k| sched[k].get("presentationName").and_then(|x| x.as_str()).map(String::from));
                        let screens = &members[gi];
                        // the screen being dragged out of this group (shown faded)
                        let dragged_from_here = screen_drag.as_ref().is_some_and(|s| screens.iter().any(|(i, _, _)| *i == s.0));
                        let tile = ui.allocate_ui_with_layout(Vec2::new(tile_w, 0.0), Layout::top_down(Align::Min), |ui| {
                            egui::Frame::new()
                                .fill(c_choice())
                                .stroke(Stroke::new(1.0_f32, c_line()))
                                .corner_radius(CornerRadius::same(4))
                                .inner_margin(egui::Margin::same(8))
                                .show(ui, |ui| {
                                    ui.set_width(tile_w - 16.0);
                                    // heading: the group, how many screens, what it plays now
                                    let head = ui
                                        .horizontal(|ui| {
                                            let (r, _) = ui.allocate_exact_size(Vec2::new(22.0, 16.0), egui::Sense::hover());
                                            paint_icon(ui.painter(), r, "Group");
                                            ui.add(egui::Label::new(RichText::new(&g.name).size(14.5).color(Color32::WHITE)).truncate());
                                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                let count = if g.devices > 0 { g.devices as usize } else { screens.len() };
                                                ui.label(RichText::new(format!("{count} skjáir")).small().color(c_muted()));
                                            });
                                        })
                                        .response;
                                    let head = ui.interact(head.rect, ui.id().with(("group-head", gi)), egui::Sense::click()).on_hover_text("Tvísmelltu til að sjá tímaáætlun hópsins");
                                    if head.double_clicked() {
                                        open = Some(gi);
                                    }
                                    head.context_menu(|ui| {
                                        if ui.button("Sjá tímaáætlun hópsins").clicked() {
                                            open = Some(gi);
                                            ui.close_menu();
                                        }
                                        if ui.button(RichText::new("Eyða hópnum…").color(c_red())).clicked() {
                                            ask_delete = Some(gi);
                                            ui.close_menu();
                                        }
                                    });
                                    match &now {
                                        Some(n) => ui.add(egui::Label::new(RichText::new(format!("▶ {n}")).size(12.0).color(c_green())).truncate()),
                                        None => ui.label(RichText::new("Ekkert á dagskrá núna").size(12.0).color(c_muted())),
                                    };
                                    ui.add_space(4.0);
                                    // the screens, each its own button
                                    let missing = (g.devices as usize).saturating_sub(screens.len());
                                    if screens.is_empty() && missing == 0 {
                                        ui.label(RichText::new("Engir skjáir – dragðu skjá hingað").small().color(c_muted()));
                                    }
                                    ui.horizontal_wrapped(|ui| {
                                        ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
                                        for (pi, name, dot) in screens {
                                            let font = egui::FontId::proportional(12.0);
                                            let g = ui.painter().layout_no_wrap(name.clone(), font, c_text());
                                            let w = (g.size().x + 26.0).min(tile_w - 16.0);
                                            let (r, resp) = ui.allocate_exact_size(Vec2::new(w, 22.0), egui::Sense::click_and_drag());
                                            let chosen = chosen_screen == Some(*pi);
                                            let lifted = screen_drag.as_ref().is_some_and(|s| s.0 == *pi);
                                            let fill = if chosen { Color32::from_rgb(0x08, 0x09, 0x0B) } else if resp.hovered() { Color32::from_rgb(0x3A, 0x3B, 0x3E) } else { c_button() };
                                            let p = ui.painter();
                                            p.rect_filled(r, CornerRadius::same(11), if lifted { fill.linear_multiply(0.4) } else { fill });
                                            if chosen {
                                                p.rect_stroke(r, CornerRadius::same(11), Stroke::new(1.0_f32, c_accent()), egui::StrokeKind::Inside);
                                            }
                                            p.circle_filled(egui::pos2(r.left() + 10.0, r.center().y), 3.5, *dot);
                                            let text_r = egui::Rect::from_min_max(egui::pos2(r.left() + 18.0, r.top()), r.max);
                                            p.with_clip_rect(text_r).galley(egui::pos2(text_r.left(), r.center().y - g.size().y / 2.0), g, if lifted { c_muted() } else { c_text() });
                                            let resp = resp.on_hover_cursor(egui::CursorIcon::Grab).on_hover_text(format!("{name}\nDragðu á annan hóp til að færa skjáinn þangað, smelltu til að velja hann."));
                                            if resp.drag_started() {
                                                egui::DragAndDrop::set_payload(ui.ctx(), ScreenDrag(*pi));
                                            }
                                            if resp.clicked() {
                                                pick_screen = Some(*pi);
                                            }
                                        }
                                    });
                                    if missing > 0 {
                                        ui.label(RichText::new(format!("+ {missing} skjáir sem eru ekki á skjálistanum þínum")).small().color(c_muted()))
                                            .on_hover_text("Bættu þeim við úr BrightSign aðganginum (Aðgangur › Aðgangurinn minn) til að sjá þá hér.");
                                    }
                                });
                        });
                        // dropping onto the tile (anywhere on it)
                        let r = tile.response.rect;
                        let over = pointer.is_some_and(|p| r.contains(p));
                        let screen_here = screen_drag.is_some() && !dragged_from_here;
                        if over && (pres_drag.is_some() || screen_here) {
                            let p = ui.painter();
                            p.rect_filled(r, CornerRadius::same(4), c_accent_soft().gamma_multiply(0.5));
                            p.rect_stroke(r, CornerRadius::same(4), Stroke::new(2.0_f32, c_accent()), egui::StrokeKind::Inside);
                            let hint = if pres_drag.is_some() { "Slepptu: spila á öllum skjám hópsins" } else { "Slepptu: færa skjáinn í þennan hóp" };
                            p.text(r.center_bottom() - Vec2::new(0.0, 12.0), egui::Align2::CENTER_CENTER, hint, egui::FontId::proportional(11.5), Color32::WHITE);
                            if released {
                                if let Some(pr) = egui::DragAndDrop::take_payload::<Presentation>(ctx) {
                                    play = Some(((*pr).clone(), gi));
                                } else if let Some(s) = egui::DragAndDrop::take_payload::<ScreenDrag>(ctx) {
                                    move_to = Some((s.0, gi));
                                }
                            }
                        }
                    }
                });
                if groups.is_empty() {
                    ui.label(RichText::new("Engir skjáahópar eru í þessu neti.").color(c_muted()));
                }
            });
        });
        if new_group {
            self.ask_new_group();
        }
        if let Some(gi) = ask_delete {
            let screens = members.get(gi).map(|m| m.len()).unwrap_or(0).max(groups[gi].devices as usize);
            self.ask_delete_group(&groups[gi], screens);
        }
        if let Some(pi) = pick_screen {
            self.selected = Some(pi);
            if self.players.get(pi).is_some_and(|p| p.display.is_none() && !p.loading_display) {
                self.refresh(ctx, pi);
            }
        }
        if let Some((pr, gi)) = play {
            match self.lib.presentations.as_ref().and_then(|l| l.iter().position(|x| x.id == pr.id)) {
                Some(k) => self.lib.confirm = Some(Confirm::PlayAlways { presentation: k, group: gi, screen: None }),
                None => self.toast(format!("Fann ekki kynninguna „{}“.", pr.name), ToastKind::Error),
            }
        }
        if let Some((pi, gi)) = move_to {
            let already = self.players.get(pi).is_some_and(|p| self.in_group(p, &groups[gi], gi == 0));
            if already {
                self.toast(format!("„{}“ er þegar í hópnum „{}“.", self.players[pi].title(), groups[gi].name), ToastKind::Info);
            } else {
                self.lib.confirm = Some(Confirm::MoveScreen { player: pi, group: gi });
            }
        }
        if let Some(gi) = open {
            if !self.lib.dirty {
                self.lib.group = Some(gi);
                self.lib.edit = groups[gi].schedule();
            }
            self.view = View::Schedule;
        }
    }

    /// Moves screen `pi` into group `gi` in BSN.cloud (after the person said yes).
    pub(super) fn move_screen(&mut self, ctx: &egui::Context, pi: usize, gi: usize) {
        let Some(g) = self.lib.groups.as_ref().and_then(|l| l.get(gi)).cloned() else { return };
        let Some(p) = self.players.get_mut(pi) else { return };
        let name = p.title();
        if self.lib.sample || p.demo {
            p.group_id = g.id.clone();
            p.group_name = g.name.clone();
            self.toast(format!("„{name}“ er kominn í hópinn „{}“ (sýnidæmi).", g.name), ToastKind::Ok);
            return;
        }
        if p.serial.is_empty() {
            self.toast(format!("„{name}“ er ekki í BrightSign aðganginum, svo ekki er hægt að setja hann í skjáahóp."), ToastKind::Error);
            return;
        }
        let (bsn_id, serial) = (p.bsn_id.clone(), p.serial.clone());
        // where it was, so Afturkalla can move it back (nothing while undoing)
        let from = (!self.replaying).then(|| p.group_id.clone());
        let (gid, gname) = (g.id.clone(), g.name.clone());
        let (serial2, gid2, gname2, name2) = (serial.clone(), gid.clone(), gname.clone(), name.clone());
        self.toast(format!("Færi „{name}“ í hópinn „{gname}“…"), ToastKind::Info);
        self.lib_spawn(
            ctx,
            move |t| {
                let result = (if bsn_id.is_empty() { bsn::device_id_for_serial(&t, &serial) } else { Ok(bsn_id) }).and_then(|id| bsn::move_device_to_group(&t, &id, &gid));
                LibMsg::Moved { serial, group_id: gid, group_name: gname, name, result, from }
            },
            move |e| LibMsg::Moved { serial: serial2, group_id: gid2, group_name: gname2, name: name2, result: Err(e), from: None },
        );
    }

    /// The screen group screen `i` belongs to and what its schedule plays right now:
    /// (group name, what's playing). `None` for the group when the screen isn't in one.
    /// The presentations in the schedule of screen `i`'s group (id, name), without repeats.
    pub(super) fn screen_presentations(&self, i: usize) -> Vec<(String, String)> {
        let Some(player) = self.players.get(i) else { return Vec::new() };
        let Some(groups) = self.lib.groups.as_deref() else { return Vec::new() };
        let g = groups.iter().find(|g| !player.group_id.is_empty() && g.id == player.group_id).or_else(|| groups.iter().find(|g| !player.group_name.is_empty() && g.name == player.group_name));
        let mut out: Vec<(String, String)> = Vec::new();
        for e in g.map(|g| g.schedule()).unwrap_or_default() {
            let id = match e.get("presentationId") {
                Some(Value::String(s)) => s.clone(),
                Some(Value::Number(n)) => n.to_string(),
                _ => continue,
            };
            let name = e.get("presentationName").and_then(|x| x.as_str()).unwrap_or("").to_string();
            if !id.is_empty() && !out.iter().any(|(x, _)| *x == id) {
                out.push((id, name));
            }
        }
        out
    }

    pub(super) fn screen_group_info(&self, i: usize) -> (Option<String>, String) {
        let Some(player) = self.players.get(i) else { return (None, String::new()) };
        let groups = self.lib.groups.as_deref();
        let mut found = groups.and_then(|g| {
            g.iter().find(|g| !player.group_id.is_empty() && g.id == player.group_id).or_else(|| g.iter().find(|g| !player.group_name.is_empty() && g.name == player.group_name))
        });
        // Sample library: the sample screen belongs to the first sample group.
        if found.is_none() && self.lib.sample && player.group_id.is_empty() && player.group_name.is_empty() {
            found = groups.and_then(|g| g.first());
        }
        let name = found.map(|g| g.name.clone()).or_else(|| (!player.group_name.is_empty()).then(|| player.group_name.clone()));
        let Some(name) = name else { return (None, String::new()) };
        let playing = match found {
            Some(g) => {
                let sched = g.schedule();
                match plan_ui::playing_now(&sched).and_then(|k| sched[k].get("presentationName").and_then(|x| x.as_str()).map(String::from)) {
                    Some(n) => n,
                    None => "Ekkert á dagskrá núna".into(),
                }
            }
            None if self.lib.loading_groups => "Sæki dagskrá…".into(),
            None => "Óþekkt".into(),
        };
        (Some(name), playing)
    }

    /// A presentation was dropped on screen `i`: play it on that screen's group (after asking).
    pub(super) fn assign_to_screen(&mut self, ctx: &egui::Context, i: usize, p: Presentation) {
        let Some(player) = self.players.get(i) else { return };
        let screen = player.title();
        let (gid, mut gname) = (player.group_id.clone(), player.group_name.clone());
        // Sample library (for trying it out): sample screens belong to the first sample group.
        if self.lib.sample && gid.is_empty() && gname.is_empty() {
            gname = self.lib.groups.as_ref().and_then(|g| g.first()).map(|g| g.name.clone()).unwrap_or_default();
        }
        if gid.is_empty() && gname.is_empty() {
            self.toast(
                format!("„{screen}“ er ekki tengdur skjáahópi í BrightSign aðganginum, svo ekki er hægt að senda kynningu á hann. Bættu honum við úr aðganginum fyrst."),
                ToastKind::Error,
            );
            return;
        }
        let Some(groups) = self.lib.groups.clone() else {
            self.toast("Sæki skjáahópana… reyndu aftur eftir augnablik.", ToastKind::Info);
            self.load_library(ctx, View::Schedule);
            return;
        };
        let g = groups.iter().position(|g| !gid.is_empty() && g.id == gid).or_else(|| groups.iter().position(|g| g.name == gname));
        let k = self.lib.presentations.as_ref().and_then(|l| l.iter().position(|x| x.id == p.id));
        match (g, k) {
            (Some(g), Some(k)) => self.lib.confirm = Some(Confirm::PlayAlways { presentation: k, group: g, screen: Some(screen) }),
            (None, _) => self.toast(format!("Fann ekki skjáahópinn „{gname}“ sem „{screen}“ er í."), ToastKind::Error),
            (_, None) => self.toast(format!("Fann ekki kynninguna „{}“.", p.name), ToastKind::Error),
        }
    }

    fn sign_in_needed(&mut self, ui: &mut egui::Ui, what: &str) {
        ui.vertical_centered(|ui| {
            ui.add_space(60.0);
            card().inner_margin(egui::Margin::same(32)).show(ui, |ui| {
                ui.set_width(520.0);
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new(what).size(22.0).strong().color(c_text()));
                    ui.add_space(8.0);
                    ui.label(RichText::new("Þetta er geymt í BrightSign aðganginum þínum (BSN.cloud). Skráðu þig inn til að halda áfram.").color(c_muted()));
                    ui.add_space(16.0);
                    if ui.add_sized([200.0, 42.0], primary_btn("👤  Skrá inn")).clicked() {
                        self.show_account = true;
                    }
                });
            });
        });
    }

    pub(super) fn library_view(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        let titles = [(View::Content, "Efnissafn"), (View::Presentations, "Kynningar"), (View::Schedule, "Tímaáætlun")];
        let title = titles.iter().find(|(v, _)| *v == self.view).map(|(_, t)| *t).unwrap_or("");
        if self.lib.sample {
            match self.view {
                View::Content => self.content_view(ctx, ui),
                View::Presentations => self.presentations_view(ctx, ui),
                View::Schedule => self.schedule_view(ctx, ui),
                View::Screens => {}
            }
            return;
        }
        if !self.signed_in() {
            self.sign_in_needed(ui, title);
            return;
        }
        if !self.account.loaded_devices && self.account.network.is_none() {
            ui.label(RichText::new("Sæki upplýsingar úr aðganginum…").color(c_muted()));
            return;
        }
        if let Some(e) = self.lib.error.clone() {
            ui.label(RichText::new(e).color(c_red()));
            ui.add_space(8.0);
        }
        match self.view {
            View::Content => self.content_view(ctx, ui),
            View::Presentations => self.presentations_view(ctx, ui),
            View::Schedule => self.schedule_view(ctx, ui),
            View::Screens => {}
        }
    }

    fn header(ui: &mut egui::Ui, title: &str, sub: &str, busy: bool, add: impl FnOnce(&mut egui::Ui)) {
        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new(title).size(22.0).strong().color(c_text()));
                    ui.label(RichText::new(sub).size(13.5).color(c_muted()));
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    add(ui);
                    if busy {
                        ui.spinner();
                    }
                });
            });
        });
        ui.add_space(12.0);
    }

    fn content_view(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        let count = self.lib.content.as_ref().map(|c| c.len()).unwrap_or(0);
        let mut pick = false;
        let mut reload = false;
        Self::header(
            ui,
            "Efnissafn",
            &format!("{count} skrár í BSN.cloud. Dragðu skrár inn í gluggann eða veldu „Hlaða upp“."),
            self.lib.loading_content,
            |ui| {
                if ui.add(primary_btn("⬆  Hlaða upp skrám").min_size(Vec2::new(0.0, 38.0))).clicked() {
                    pick = true;
                }
                if ui.add(secondary_btn("⟳  Uppfæra")).clicked() {
                    reload = true;
                }
            },
        );
        if pick {
            if let Some(files) = rfd::FileDialog::new()
                .set_title("Veldu skrár til að hlaða upp")
                .add_filter("Myndir, myndbönd og hljóð", &["jpg", "jpeg", "png", "bmp", "gif", "mp4", "mov", "ts", "mpg", "mkv", "m4v", "webm", "mp3", "wav", "aac", "m4a"])
                .add_filter("Allar skrár", &["*"])
                .pick_files()
            {
                self.upload_files(ctx, files);
            }
        }
        if reload {
            self.load_library(ctx, View::Content);
        }

        if !self.lib.uploads.is_empty() {
            let mut clear = false;
            card().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Upphleðslur").strong().color(c_text()));
                    if self.lib.uploads.iter().all(|j| j.done.is_some()) {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.add(secondary_btn("Hreinsa")).clicked() {
                                clear = true;
                            }
                        });
                    }
                });
                for j in &self.lib.uploads {
                    ui.horizontal(|ui| {
                        ui.add_sized([260.0, 22.0], egui::Label::new(RichText::new(&j.name).color(c_text())).truncate());
                        match &j.done {
                            None => {
                                ui.add(egui::ProgressBar::new(j.frac).desired_width(260.0).show_percentage());
                            }
                            Some(Ok(t)) => {
                                ui.label(RichText::new(format!("✔ {t}")).color(c_green()));
                            }
                            Some(Err(e)) => {
                                ui.label(RichText::new(format!("✖ {e}")).color(c_red()));
                            }
                        }
                    });
                }
            });
            if clear {
                self.lib.uploads.clear();
            }
            ui.add_space(12.0);
        }

        let Some(items) = self.lib.content.clone() else {
            if self.lib.loading_content {
                ui.label(RichText::new("Sæki efnissafnið…").color(c_muted()));
            }
            return;
        };
        // A Windows-Explorer-style browser: tree, address bar, sortable details, right-click menu.
        let height = (ui.ctx().screen_rect().height() - 330.0).max(420.0);
        let ev = card()
            .inner_margin(egui::Margin::same(10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                // Files can be dragged out onto Safn (copied to the computer).
                self.lib.explorer.draggable = true;
                self.lib.explorer.show(ui, "content", &items, None, true, height, &mut self.images)
            })
            .inner;
        match ev {
            Some(ExEvent::Delete(c)) => self.lib.confirm = Some(Confirm::DeleteContent(c, true)),
            Some(ExEvent::Activate(c)) | Some(ExEvent::Preview(c)) if c.media == "Image" || c.media == "Video" => self.preview_content(ctx, &c),
            _ => {}
        }
    }

    fn open_presentation(&mut self, ctx: &egui::Context, id: String, name: String) {
        // Opening again (after saving or "Uppfæra") keeps the zoom and the library's folder.
        let (tl, side, bottom_day) = match self.lib.open.take().filter(|o| o.id == id) {
            Some(o) => (timeline::Timeline::keep_view(&o.tl), o.side, o.bottom_day),
            None => (timeline::Timeline::default(), Explorer::default(), false),
        };
        self.lib.open = Some(OpenPres {
            id: id.clone(),
            name,
            detail: None,
            loading: true,
            tl,
            side,
            bottom_day,
            picking: None,
            picker: Explorer::default(),
            saving: false,
            confirm: false,
            error: None,
        });
        let id2 = id.clone();
        self.lib_spawn(
            ctx,
            move |t| LibMsg::Detail { result: library::presentation_detail(&t, &id), id },
            move |e| LibMsg::Detail { id: id2, result: Err(e) },
        );
        if self.lib.content.is_none() {
            self.load_library(ctx, View::Content);
        }
    }

    // (The presentation editor with its timeline is in timeline.rs.)

    // ---------- presentation preview player ----------

    /// Opens the player for a presentation; reads it first when it isn't loaded yet.
    pub(super) fn start_player(&mut self, ctx: &egui::Context, id: String, name: String, detail: Option<PresentationDetail>) {
        if let Some(d) = detail {
            self.play_in_viewer(ctx, &name, &d);
            return;
        }
        self.lib.playing = Some((id.clone(), name));
        self.toast("Les kynninguna…", ToastKind::Info);
        {
            let id2 = id.clone();
            self.lib_spawn(
                ctx,
                move |t| LibMsg::PlayerDetail { result: library::presentation_detail(&t, &id), id },
                move |e| LibMsg::PlayerDetail { id: id2, result: Err(e) },
            );
        }
        if self.lib.content.is_none() {
            self.load_library(ctx, View::Content);
        }
    }

    /// Plays a presentation in the preview window: its main zone in order, each picture for its
    /// own time and each video to its end, all saved in the local cache first.
    fn play_in_viewer(&mut self, ctx: &egui::Context, name: &str, d: &PresentationDetail) {
        let content = self.lib.content.clone().unwrap_or_default();
        let items: Vec<ViewItem> = d
            .sequence
            .iter()
            .map(|it| {
                let url = d
                    .files
                    .iter()
                    .find(|f| f.name == it.file)
                    .map(|f| f.url.clone())
                    .filter(|u| !u.is_empty())
                    .or_else(|| content.iter().find(|c| c.name == it.file).map(|c| c.file_url.clone()))
                    .unwrap_or_default();
                ViewItem { name: it.file.clone(), kind: it.kind.clone(), secs: it.secs, source: Source::Url(url) }
            })
            .collect();
        if items.is_empty() {
            self.toast(format!("Engin myndaröð fannst í „{name}“."), ToastKind::Error);
            return;
        }
        self.open_viewer(ctx, name.to_string(), items);
    }

    /// The file picker and the publish confirmation for the open presentation.
    fn presentation_dialogs(&mut self, ctx: &egui::Context) {
        let content = self.lib.content.clone();
        let Some(o) = self.lib.open.as_mut() else { return };
        let Some(d) = o.detail.clone() else { return };
        if let Some(k) = o.picking {
            let Some(old) = o.tl.clips.get(k).map(|s| s.item.clone()) else {
                o.picking = None;
                return;
            };
            let mut chosen: Option<ContentItem> = None;
            let mut preview_req: Option<ContentItem> = None;
            let mut close = false;
            modal(ctx, "pick-file", |ui| {
                ui.set_width(900.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("Skipta út „{}“", old.name)).size(19.0).strong().color(c_text()));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.add(secondary_btn("Loka")).clicked() {
                            close = true;
                        }
                    });
                });
                ui.label(RichText::new(format!("Veldu {} úr efnissafninu.", media_is(&old.media).to_lowercase())).color(c_muted()));
                ui.add_space(6.0);
                let Some(items) = &content else {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Sæki efnissafnið…");
                    });
                    return;
                };
                // Like a Windows "Open" dialog: the browser, then the chosen file and Velja / Hætta við.
                match o.picker.show(ui, "picker", items, Some(&old.media), false, 470.0, &mut self.images) {
                    Some(ExEvent::Activate(c)) => chosen = Some(c),
                    Some(ExEvent::Preview(c)) => preview_req = Some(c),
                    _ => {}
                }
                let sel = o.picker.selected_item(items).filter(|c| !c.is_folder).cloned();
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Skráarheiti:").color(c_muted()));
                    egui::Frame::new()
                        .fill(c_choice())
                        .stroke(Stroke::new(1.0_f32, c_border()))
                        .corner_radius(CornerRadius::same(4))
                        .inner_margin(egui::Margin::symmetric(8, 5))
                        .show(ui, |ui| {
                            ui.set_width(460.0);
                            ui.label(RichText::new(sel.as_ref().map(|c| c.name.as_str()).unwrap_or("")).color(c_text()));
                        });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.add_sized([110.0, 34.0], secondary_btn("Hætta við")).clicked() {
                            close = true;
                        }
                        ui.add_enabled_ui(sel.is_some(), |ui| {
                            if ui.add_sized([110.0, 34.0], primary_btn("Velja")).clicked() {
                                chosen = sel.clone();
                            }
                        });
                    });
                });
            });
            if let Some(c) = chosen {
                if c.media == old.media || old.media.is_empty() {
                    o.tl.replace(k, c);
                } else {
                    o.error = Some(format!("„{}“ er {} en „{}“ er {}; veldu skrá af sömu tegund.", c.name, media_is(&c.media), old.name, media_is(&old.media)));
                }
                close = true;
            }
            if close {
                o.picking = None;
            }
            if let Some(c) = preview_req {
                self.preview_content(ctx, &c);
            }
            return;
        }
        if o.confirm {
            let mut decided = None;
            let groups = if d.groups.is_empty() { String::new() } else { format!(" Skjáir í hópunum {} fá nýja efnið við næstu tengingu.", d.groups.join(", ")) };
            let changes = o.tl.changes();
            let add_note = " Breytingar á röð og nýjum atriðum fara í spilunarskrá skjáanna; ef kynningin er síðar opnuð og vistuð í BA connected gildir útgáfan þar.".to_string();
            modal(ctx, "publish-pres", |ui| {
                ui.set_width(480.0);
                ui.label(RichText::new("Vista og birta?").size(20.0).strong().color(c_text()));
                ui.add_space(6.0);
                for ch in &changes {
                    ui.label(RichText::new(ch).color(c_text()));
                }
                ui.add_space(6.0);
                ui.label(RichText::new(format!("Kynningin „{}“ verður birt aftur á BSN.cloud.{groups}{add_note}", o.name)).color(c_muted()));
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    if ui.add_sized([170.0, 38.0], primary_btn("Já, vista og birta")).clicked() {
                        decided = Some(true);
                    }
                    if ui.add_sized([110.0, 38.0], secondary_btn("Hætta við")).clicked() {
                        decided = Some(false);
                    }
                });
            });
            match decided {
                Some(true) => {
                    o.confirm = false;
                    o.saving = true;
                    o.error = None;
                    let slides = o.tl.specs();
                    let id = o.id.clone();
                    let id2 = id.clone();
                    self.lib_spawn(
                        ctx,
                        move |t| LibMsg::Republished { result: library::save_timeline(&t, &d, &slides).map(|(b, a)| Some((d.entity.clone(), b, a))), id },
                        move |e| LibMsg::Republished { id: id2, result: Err(e) },
                    );
                }
                Some(false) => o.confirm = false,
                None => {}
            }
        }
    }

    fn presentations_view(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        if self.lib.open.is_some() {
            self.presentation_editor(ctx, ui);
            return;
        }
        self.presentation_list_view(ctx, ui, false);
    }

    fn build_entry(&self, pres: &[Presentation]) -> Result<Value, String> {
        let d = &self.lib.draft;
        let p = d.presentation.and_then(|i| pres.get(i)).ok_or("Veldu kynningu.")?;
        let today = chrono::Local::now().date_naive();
        let (recurring, days, start, duration, start_date, end_date) = match d.when {
            When::Always => (true, 127u8, 0, 1440, today, None),
            When::Days | When::Once => {
                let (start, duration) = if d.all_day {
                    (0, 1440)
                } else {
                    let s = parse_hm(&d.start).ok_or("Upphafstími á að vera á forminu HH:MM, t.d. 08:00.")?;
                    let e = parse_hm(&d.end).ok_or("Lokatími á að vera á forminu HH:MM, t.d. 18:00.")?;
                    if e <= s {
                        return Err("Lokatími þarf að vera á eftir upphafstíma.".into());
                    }
                    (s, e - s)
                };
                let sd = NaiveDate::parse_from_str(d.start_date.trim(), "%Y-%m-%d").map_err(|_| "Dagsetning á að vera á forminu ÁÁÁÁ-MM-DD.")?;
                if d.when == When::Once {
                    (false, 1u8 << sd.weekday().num_days_from_sunday(), start, duration, sd, None)
                } else {
                    if d.days == 0 {
                        return Err("Veldu að minnsta kosti einn dag.".into());
                    }
                    let ed = if d.ends {
                        let ed = NaiveDate::parse_from_str(d.end_date.trim(), "%Y-%m-%d").map_err(|_| "Lokadagur á að vera á forminu ÁÁÁÁ-MM-DD.")?;
                        if ed < sd {
                            return Err("Lokadagur þarf að vera á eftir upphafsdegi.".into());
                        }
                        Some(ed)
                    } else {
                        None
                    };
                    (true, d.days, start, duration, sd, ed)
                }
            }
        };
        Ok(library::entry_json(&NewEntry {
            presentation_id: p.id.clone(),
            presentation_name: p.name.clone(),
            recurring,
            days,
            start_minutes: start,
            duration_minutes: duration,
            start_date,
            end_date,
            interrupt: d.interrupt,
        }))
    }

    pub(super) fn library_dialogs(&mut self, ctx: &egui::Context) {
        self.manage_dialogs(ctx);
        self.presentation_dialogs(ctx);
        // "Play on a group"
        if let Some(k) = self.lib.play_dialog {
            let (Some(pres), Some(groups)) = (self.lib.presentations.clone(), self.lib.groups.clone()) else {
                self.lib.play_dialog = None;
                return;
            };
            let Some(p) = pres.get(k) else {
                self.lib.play_dialog = None;
                return;
            };
            let mut close = false;
            let mut always = false;
            let mut to_schedule = false;
            modal(ctx, "play", |ui| {
                ui.set_width(480.0);
                ui.label(RichText::new(format!("Spila „{}“", p.name)).size(20.0).strong().color(c_text()));
                ui.add_space(8.0);
                ui.label(RichText::new("Veldu skjáahóp").strong().color(c_text()));
                self.group_picker(ui, &groups, 300.0);
                ui.add_space(14.0);
                ui.add_enabled_ui(self.lib.play_group.is_some() && !self.lib.saving, |ui| {
                    if ui.add_sized([440.0, 40.0], primary_btn("Spila alltaf (kemur í stað núverandi dagskrár)")).clicked() {
                        always = true;
                    }
                    ui.add_space(6.0);
                    if ui.add_sized([440.0, 38.0], secondary_btn("Setja í tímaáætlun á ákveðnum tímum…")).clicked() {
                        to_schedule = true;
                    }
                });
                ui.add_space(6.0);
                if ui.add_sized([440.0, 34.0], secondary_btn("Hætta við")).clicked() {
                    close = true;
                }
            });
            if always {
                if let Some(g) = self.lib.play_group {
                    self.lib.confirm = Some(Confirm::PlayAlways { presentation: k, group: g, screen: None });
                }
                close = true;
            }
            if to_schedule {
                self.lib.draft.presentation = Some(k);
                self.lib.draft.when = When::Days;
                if !self.lib.dirty {
                    self.lib.group = self.lib.play_group;
                    self.lib.edit = self.lib.play_group.and_then(|i| groups.get(i)).map(|g| g.schedule()).unwrap_or_default();
                }
                self.view = View::Schedule;
                close = true;
            }
            if close {
                self.lib.play_dialog = None;
            }
        }

        // Confirmations
        let Some(c) = self.lib.confirm.take() else { return };
        let (title, text, ok) = match &c {
            Confirm::DeleteContent(items, _) if items.len() == 1 => (
                "Eyða skrá?".to_string(),
                format!("Ertu viss? „{}“ verður eytt úr efnissafninu í BSN.cloud. Kynningar sem nota hana hætta að geta sýnt hana.", items[0].name),
                "Já, eyða".to_string(),
            ),
            Confirm::DeleteContent(items, _) => {
                let mut names: Vec<String> = items.iter().take(6).map(|c| format!("• {}", c.name)).collect();
                if items.len() > 6 {
                    names.push(format!("… og {} til viðbótar", items.len() - 6));
                }
                (
                    format!("Eyða {} skrám?", items.len()),
                    format!("Ertu viss? Þessum {} skrám verður eytt úr efnissafninu í BSN.cloud:\n{}\nKynningar sem nota þær hætta að geta sýnt þær.", items.len(), names.join("\n")),
                    format!("Já, eyða {}", items.len()),
                )
            }
            Confirm::PlayAlways { presentation, group, screen } => {
                let p = self.lib.presentations.as_ref().and_then(|l| l.get(*presentation)).map(|p| p.name.clone()).unwrap_or_default();
                let g = self.lib.groups.as_ref().and_then(|l| l.get(*group)).map(|g| (g.name.clone(), g.schedule().len(), g.devices)).unwrap_or_default();
                let text = match screen {
                    Some(s) => format!(
                        "Skjárinn „{s}“ er í skjáahópnum „{}“ ({} skjáir). „{p}“ spilast þá allan sólarhringinn alla daga á öllum skjám hópsins. {} atriði sem nú eru á dagskrá hópsins verða fjarlægð.",
                        g.0, g.2, g.1
                    ),
                    None => format!("„{p}“ spilast allan sólarhringinn alla daga á hópnum „{}“. {} atriði sem nú eru á dagskrá hópsins verða fjarlægð.", g.0, g.1),
                };
                ("Spila þessa kynningu?".to_string(), text, "Já, spila".to_string())
            }
            Confirm::MoveScreen { player, group } => {
                let s = self.players.get(*player).map(|p| p.title()).unwrap_or_default();
                let from = self.players.get(*player).map(|p| p.group_name.clone()).filter(|n| !n.is_empty());
                let g = self.lib.groups.as_ref().and_then(|l| l.get(*group)).map(|g| g.name.clone()).unwrap_or_default();
                let from = from.map(|f| format!(" (úr hópnum „{f}“)")).unwrap_or_default();
                (
                    "Færa skjáinn?".to_string(),
                    format!("„{s}“ fer í skjáahópinn „{g}“{from} og spilar eftir það dagskrá þess hóps."),
                    "Já, færa".to_string(),
                )
            }
        };
        let mut decided: Option<bool> = None;
        modal(ctx, "lib-confirm", |ui| {
            ui.set_width(440.0);
            ui.label(RichText::new(&title).size(20.0).strong().color(c_text()));
            ui.add_space(6.0);
            ui.label(RichText::new(&text).color(c_muted()));
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                if ui.add_sized([150.0, 38.0], danger_btn(&ok)).clicked() {
                    decided = Some(true);
                }
                if ui.add_sized([110.0, 38.0], secondary_btn("Hætta við")).clicked() {
                    decided = Some(false);
                }
            });
        });
        match decided {
            None => self.lib.confirm = Some(c),
            Some(false) => {}
            Some(true) => match c {
                Confirm::DeleteContent(items, record) => {
                    // one after another; a copy of each is kept first so Ctrl+Z can put it back
                    let n = items.len();
                    let label = if n == 1 { items[0].name.clone() } else { format!("{n} skrár") };
                    let label2 = label.clone();
                    let token = self.session.lock().ok().and_then(|g| g.as_ref().map(|t| t.access.clone()));
                    self.lib_spawn(
                        ctx,
                        move |t| {
                            let mut restore = Vec::new();
                            let mut refs = Vec::new();
                            let mut failed = Vec::new();
                            for c in &items {
                                if record && !c.file_url.is_empty() {
                                    if let Ok(p) = library::cache_file(&c.file_url, &c.name, token.as_deref(), &|_, _| {}) {
                                        // the copy keeps the file's own name, so it goes back under it
                                        let dir = library::cache_dir().join("eytt").join(format!("{}", chrono::Local::now().timestamp_millis()));
                                        let keep = dir.join(&c.name);
                                        if std::fs::create_dir_all(&dir).is_ok() && std::fs::copy(&p, &keep).is_ok() {
                                            restore.push((keep, c.folder.clone()));
                                        }
                                    }
                                }
                                match library::delete_content(&t, &c.id) {
                                    Ok(()) => refs.push((c.folder.clone(), c.name.clone())),
                                    Err(e) => failed.push(format!("{}: {e}", c.name)),
                                }
                            }
                            LibMsg::Deleted { name: label, result: if failed.is_empty() { Ok(()) } else { Err(failed.join("; ")) }, restore, refs, record }
                        },
                        move |e| LibMsg::Deleted { name: label2, result: Err(e), restore: Vec::new(), refs: Vec::new(), record: false },
                    );
                }
                Confirm::MoveScreen { player, group } => self.move_screen(ctx, player, group),
                Confirm::PlayAlways { presentation, group, .. } => {
                    if let Some(p) = self.lib.presentations.as_ref().and_then(|l| l.get(presentation)).cloned() {
                        let entry = library::entry_json(&NewEntry {
                            presentation_id: p.id,
                            presentation_name: p.name,
                            recurring: true,
                            days: 127,
                            start_minutes: 0,
                            duration_minutes: 1440,
                            start_date: chrono::Local::now().date_naive(),
                            end_date: None,
                            interrupt: false,
                        });
                        self.lib.group = Some(group);
                        self.lib.dirty = false;
                        self.save_schedule(ctx, group, vec![entry]);
                    }
                }
            },
        }
    }
}

// ---------- new and deleted screen groups and presentations ----------

/// What "Nýr hópur" / "Ný kynning" makes.
#[derive(Clone)]
pub(super) enum NameKind {
    Group,
    /// A new presentation as a copy of this one (its id and name).
    Copy { from_id: String, from_name: String },
}

pub(super) struct NameDialog {
    kind: NameKind,
    name: String,
}

/// What "Eyða…" deletes, once the person says yes.
#[derive(Clone)]
pub(super) enum DeleteAsk {
    Group { id: String, name: String, screens: usize },
    Presentation { id: String, name: String },
}

impl App {
    /// "+ Nýr hópur".
    pub(super) fn ask_new_group(&mut self) {
        self.lib.name_dialog = Some(NameDialog { kind: NameKind::Group, name: String::new() });
    }

    /// "+ Ný kynning" / "Afrita sem nýja kynningu…": a copy of `from` under a new name.
    pub(super) fn ask_copy_presentation(&mut self, from: &Presentation) {
        self.lib.name_dialog = Some(NameDialog { kind: NameKind::Copy { from_id: from.id.clone(), from_name: from.name.clone() }, name: format!("{} – afrit", from.name) });
    }

    pub(super) fn ask_delete_group(&mut self, g: &Group, screens: usize) {
        self.lib.delete_ask = Some(DeleteAsk::Group { id: g.id.clone(), name: g.name.clone(), screens });
    }

    pub(super) fn ask_delete_presentation(&mut self, p: &Presentation) {
        self.lib.delete_ask = Some(DeleteAsk::Presentation { id: p.id.clone(), name: p.name.clone() });
    }

    /// Makes the group / the copy (in the account, or in the sample when trying it out).
    fn make_named(&mut self, ctx: &egui::Context, kind: NameKind, name: String) {
        let name = name.trim().to_string();
        if self.lib.sample {
            match kind {
                NameKind::Group => {
                    let id = format!("s{}", rand::random::<u32>());
                    if let Some(gs) = self.lib.groups.as_mut() {
                        gs.push(Group { id: id.clone(), name: name.clone(), devices: 0, entity: serde_json::json!({ "id": id, "name": name, "devicesCount": 0, "schedule": [] }) });
                    }
                    self.toast(format!("Hópurinn „{name}“ er kominn (sýnidæmi)."), ToastKind::Ok);
                }
                NameKind::Copy { from_id, .. } => {
                    if let Some(ps) = self.lib.presentations.as_mut() {
                        if let Some(mut p) = ps.iter().find(|p| p.id == from_id).cloned() {
                            p.id = format!("s{}", rand::random::<u32>());
                            p.name = name.clone();
                            ps.push(p);
                        }
                    }
                    self.toast(format!("Kynningin „{name}“ er komin (sýnidæmi)."), ToastKind::Ok);
                }
            }
            return;
        }
        match kind {
            NameKind::Group => {
                self.toast(format!("Bý til hópinn „{name}“…"), ToastKind::Info);
                let (ok, fail) = (format!("Hópurinn „{name}“ er kominn. Dragðu skjái á hann."), format!("Gat ekki búið til hópinn „{name}“"));
                let fail2 = fail.clone();
                self.lib_spawn(
                    ctx,
                    move |t| LibMsg::Changed { ok, fail, result: library::create_group(&t, &name).map(|_| ()), groups: true, presentations: false },
                    move |e| LibMsg::Changed { ok: String::new(), fail: fail2, result: Err(e), groups: false, presentations: false },
                );
            }
            NameKind::Copy { from_id, from_name } => {
                self.toast(format!("Bý til kynninguna „{name}“ úr „{from_name}“…"), ToastKind::Info);
                let (ok, fail) = (format!("Kynningin „{name}“ er komin. Opnaðu hana til að skipta um myndir."), format!("Gat ekki búið til kynninguna „{name}“"));
                let fail2 = fail.clone();
                self.lib_spawn(
                    ctx,
                    move |t| LibMsg::Changed { ok, fail, result: library::copy_presentation(&t, &from_id, &name), groups: false, presentations: true },
                    move |e| LibMsg::Changed { ok: String::new(), fail: fail2, result: Err(e), groups: false, presentations: false },
                );
            }
        }
    }

    /// Deletes the group / presentation (in the account, or in the sample).
    fn delete_asked(&mut self, ctx: &egui::Context, ask: DeleteAsk) {
        if self.lib.sample {
            match ask {
                DeleteAsk::Group { id, name, .. } => {
                    if let Some(gs) = self.lib.groups.as_mut() {
                        gs.retain(|g| g.id != id);
                    }
                    self.toast(format!("Hópnum „{name}“ var eytt (sýnidæmi)."), ToastKind::Ok);
                }
                DeleteAsk::Presentation { id, name } => {
                    if let Some(ps) = self.lib.presentations.as_mut() {
                        ps.retain(|p| p.id != id);
                    }
                    self.lib.pres_selected = None;
                    self.toast(format!("Kynningunni „{name}“ var eytt (sýnidæmi)."), ToastKind::Ok);
                }
            }
            return;
        }
        match ask {
            DeleteAsk::Group { id, name, .. } => {
                let (ok, fail) = (format!("Hópnum „{name}“ var eytt."), format!("Gat ekki eytt hópnum „{name}“"));
                let fail2 = fail.clone();
                self.lib_spawn(
                    ctx,
                    move |t| LibMsg::Changed { ok, fail, result: library::delete_group(&t, &id), groups: true, presentations: false },
                    move |e| LibMsg::Changed { ok: String::new(), fail: fail2, result: Err(e), groups: false, presentations: false },
                );
            }
            DeleteAsk::Presentation { id, name } => {
                self.lib.pres_selected = None;
                let (ok, fail) = (format!("Kynningunni „{name}“ var eytt. Skrárnar hennar eru áfram í efnissafninu."), format!("Gat ekki eytt kynningunni „{name}“"));
                let fail2 = fail.clone();
                self.lib_spawn(
                    ctx,
                    move |t| LibMsg::Changed { ok, fail, result: library::delete_presentation(&t, &id), groups: false, presentations: true },
                    move |e| LibMsg::Changed { ok: String::new(), fail: fail2, result: Err(e), groups: false, presentations: false },
                );
            }
        }
    }

    /// The name box and the "are you sure?" box.
    pub(super) fn manage_dialogs(&mut self, ctx: &egui::Context) {
        if let Some(d) = self.lib.name_dialog.as_mut() {
            let (title, hint, button) = match &d.kind {
                NameKind::Group => ("Nýr skjáhópur".to_string(), "Hópurinn fær enga skjái fyrst: dragðu skjái á hann á eftir.".to_string(), "Búa til hóp"),
                NameKind::Copy { from_name, .. } => ("Ný kynning".to_string(), format!("Afrit af „{from_name}“ með sömu myndum og tímum. Opnaðu hana svo og skiptu um myndir á tímalínunni."), "Búa til kynningu"),
            };
            let mut make = false;
            let mut close = false;
            modal(ctx, "bi-name", |ui| {
                ui.set_width(420.0);
                ui.label(RichText::new(&title).size(20.0).strong().color(c_text()));
                ui.add_space(4.0);
                ui.label(RichText::new(&hint).color(c_muted()));
                ui.add_space(10.0);
                let r = ui.add(egui::TextEdit::singleline(&mut d.name).hint_text("Nafn").desired_width(400.0));
                if !r.has_focus() && d.name.is_empty() {
                    r.request_focus();
                }
                if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    make = true;
                }
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if ui.add_enabled(!d.name.trim().is_empty(), primary_btn(button)).clicked() {
                        make = true;
                    }
                    if ui.add(secondary_btn("Hætta við")).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        close = true;
                    }
                });
            });
            if make && !d.name.trim().is_empty() {
                let (kind, name) = (d.kind.clone(), d.name.clone());
                self.lib.name_dialog = None;
                self.make_named(ctx, kind, name);
            } else if close {
                self.lib.name_dialog = None;
            }
        }
        if let Some(ask) = self.lib.delete_ask.clone() {
            let (title, text, blocked) = match &ask {
                DeleteAsk::Group { name, screens, .. } if *screens > 0 => (
                    format!("Eyða hópnum „{name}“?"),
                    format!("Í hópnum eru {screens} skjáir. Dragðu þá fyrst á annan hóp; BrightSign leyfir ekki að eyða hópi með skjám."),
                    true,
                ),
                DeleteAsk::Group { name, .. } => (format!("Eyða hópnum „{name}“?"), "Hópurinn og tímaáætlun hans hverfa úr BrightSign aðganginum.".to_string(), false),
                DeleteAsk::Presentation { name, .. } => (
                    format!("Eyða kynningunni „{name}“?"),
                    "Kynningin hverfur úr BrightSign aðganginum. Myndirnar og myndböndin hennar eru áfram í efnissafninu. Skjáhópar sem spila hana þurfa aðra kynningu.".to_string(),
                    false,
                ),
            };
            let mut yes = false;
            let mut close = false;
            modal(ctx, "bi-delete", |ui| {
                ui.set_width(420.0);
                ui.label(RichText::new(&title).size(20.0).strong().color(c_text()));
                ui.add_space(6.0);
                ui.label(RichText::new(&text).color(c_muted()));
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if !blocked && ui.add(danger_btn("Eyða")).clicked() {
                        yes = true;
                    }
                    if ui.add(secondary_btn(if blocked { "Í lagi" } else { "Hætta við" })).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        close = true;
                    }
                });
            });
            if yes {
                self.lib.delete_ask = None;
                self.delete_asked(ctx, ask);
            } else if close {
                self.lib.delete_ask = None;
            }
        }
    }
}

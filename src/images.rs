//! Pictures from BSN.cloud (thumbnails) loaded in the background, shrunk to the size they are
//! shown at, and kept as textures; and the preview window: files are saved in the local cache
//! first, then shown (pictures, videos with sound, whole presentations) in a separate window.

use super::*;
use std::collections::{HashMap, VecDeque};

const MAX_ACTIVE: usize = 6;
const MAX_BYTES: u64 = 80 * 1024 * 1024;

enum Slot {
    Waiting,
    Loading,
    Ready(egui::TextureHandle),
    Failed,
}

type Done = (String, u32, Result<egui::ColorImage, String>);

pub(super) struct ImageCache {
    slots: HashMap<(String, u32), Slot>,
    queue: VecDeque<(String, u32)>,
    active: usize,
    tx: Sender<Done>,
    rx: Receiver<Done>,
}

impl Default for ImageCache {
    fn default() -> Self {
        let (tx, rx) = channel();
        ImageCache { slots: HashMap::new(), queue: VecDeque::new(), active: 0, tx, rx }
    }
}

impl ImageCache {
    /// The picture at `url` no larger than `max` pixels on its longest side, once it has loaded.
    pub(super) fn get(&mut self, url: &str, max: u32) -> Option<egui::TextureHandle> {
        if url.is_empty() {
            return None;
        }
        let key = (url.to_string(), max);
        match self.slots.get(&key) {
            Some(Slot::Ready(t)) => Some(t.clone()),
            Some(_) => None,
            None => {
                self.slots.insert(key.clone(), Slot::Waiting);
                self.queue.push_back(key);
                None
            }
        }
    }

    /// Takes in finished pictures and starts waiting downloads; call once per frame.
    pub(super) fn pump(&mut self, ctx: &egui::Context, session: &bsn::Session) {
        while let Ok((url, max, result)) = self.rx.try_recv() {
            self.active = self.active.saturating_sub(1);
            let slot = match result {
                Ok(img) => Slot::Ready(ctx.load_texture(format!("img-{max}-{url}"), img, egui::TextureOptions::LINEAR)),
                Err(_) => Slot::Failed,
            };
            self.slots.insert((url, max), slot);
        }
        while self.active < MAX_ACTIVE {
            let Some(key) = self.queue.pop_front() else { break };
            self.slots.insert(key.clone(), Slot::Loading);
            self.active += 1;
            let tx = self.tx.clone();
            let c = ctx.clone();
            let token = session.lock().ok().and_then(|g| g.as_ref().map(|t| t.access.clone()));
            thread::spawn(move || {
                let (url, max) = key;
                // "file:<path>" is a picture on this computer (the Safn library).
                let bytes = match url.strip_prefix("file:") {
                    Some(path) => std::fs::read(path).map_err(|e| e.to_string()),
                    None => crate::library::fetch_bytes(&url, token.as_deref(), MAX_BYTES),
                };
                let result = bytes.and_then(|bytes| {
                    let img = image::load_from_memory(&bytes).map_err(|e| e.to_string())?;
                    let img = if img.width().max(img.height()) > max { img.thumbnail(max, max) } else { img };
                    let rgba = img.to_rgba8();
                    Ok(egui::ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw()))
                });
                let _ = tx.send((url, max, result));
                c.request_repaint();
            });
        }
        if self.active > 0 {
            ctx.request_repaint_after(Duration::from_millis(150));
        }
    }
}

/// Draws a texture inside `rect`, keeping its proportions (letterboxed).
pub(super) fn paint_fit(p: &egui::Painter, rect: egui::Rect, tex: &egui::TextureHandle) -> egui::Rect {
    let size = tex.size_vec2();
    let scale = (rect.width() / size.x).min(rect.height() / size.y);
    let r = egui::Rect::from_center_size(rect.center(), size * scale);
    p.image(tex.id(), r, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
    r
}

// ---------- preview window ----------

/// Where a preview item comes from.
pub(super) enum Source {
    /// A file in BSN.cloud storage (saved into the cache first).
    Url(String),
    /// Bytes already in memory (a screen's snapshot), with a file extension.
    Bytes(Vec<u8>, &'static str),
    /// A file on this computer (from the Safn library), copied into the cache.
    File(std::path::PathBuf),
}

pub(super) struct ViewItem {
    pub(super) name: String,
    pub(super) kind: String,
    pub(super) secs: Option<u32>,
    pub(super) source: Source,
}

/// A preview being prepared (files downloading into the cache).
pub(super) struct ViewerJob {
    pub(super) title: String,
    pub(super) text: String,
    pub(super) frac: f32,
}

impl App {
    /// Saves the items in the local cache, writes the page and opens the preview window.
    pub(super) fn open_viewer(&mut self, ctx: &egui::Context, title: impl Into<String>, items: Vec<ViewItem>) {
        let title = title.into();
        if items.is_empty() {
            self.toast(crate::i18n::t("Ekkert til að forskoða", "Nothing to preview"), ToastKind::Info);
            return;
        }
        let job = self.viewer_jobs.len();
        self.viewer_jobs.push(Some(ViewerJob { title: title.clone(), text: crate::i18n::t("Undirbý…", "Preparing…").into(), frac: 0.0 }));
        let token = self.session.lock().ok().and_then(|g| g.as_ref().map(|t| t.access.clone()));
        let tx = self.tx.clone();
        let c = ctx.clone();
        thread::spawn(move || {
            let n = items.len();
            let send = |text: String, frac: f32| {
                let _ = tx.send(Msg::Viewer { job, text, frac, done: None });
                c.request_repaint();
            };
            let result = (|| -> Result<(), String> {
                let dir = crate::library::cache_dir();
                std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                let mut page = Vec::new();
                for (k, it) in items.into_iter().enumerate() {
                    let file_name = match it.source {
                        Source::Url(url) => {
                            if url.is_empty() {
                                continue;
                            }
                            let name = it.name.clone();
                            let path = crate::library::cache_file(&url, &it.name, token.as_deref(), &|done, total| {
                                let f = total.map(|t| done as f32 / t.max(1) as f32).unwrap_or(0.0);
                                let mb = done as f32 / 1_048_576.0;
                                send({ let k1 = k + 1; crate::tf!("Sæki „{name}“ í skyndiminni ({k1}/{n}) – {mb:.1} MB", "Fetching “{name}” to the cache ({k1}/{n}) – {mb:.1} MB") }, (k as f32 + f) / n as f32);
                            })?;
                            path.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default()
                        }
                        Source::Bytes(bytes, ext) => {
                            let fname = crate::library::cache_name(&format!("mem-{}-{}", it.name, bytes.len()), &format!("{}.{ext}", it.name));
                            std::fs::write(dir.join(&fname), &bytes).map_err(|e| e.to_string())?;
                            fname
                        }
                        Source::File(path) => {
                            let len = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                            let fname = crate::library::cache_name(&format!("local-{}-{len}", path.display()), &it.name);
                            if std::fs::metadata(dir.join(&fname)).map(|m| m.len()).unwrap_or(0) != len {
                                send(crate::tf!("Afrita „{}“ ({}/{n})", "Copying “{}” ({}/{n})", it.name, k + 1), k as f32 / n as f32);
                                std::fs::copy(&path, dir.join(&fname)).map_err(|e| crate::tf!("Gat ekki lesið „{}“: {e}", "Couldn't read “{}”: {e}", it.name))?;
                            }
                            fname
                        }
                    };
                    page.push(crate::viewer::PageItem { name: it.name, file_name, kind: it.kind, secs: it.secs });
                }
                if page.is_empty() {
                    return Err(crate::i18n::t("Engar skrár fundust til að sýna.", "No files were found to show.").into());
                }
                let html = crate::viewer::page_html(&title_for_page(&page), &page);
                let page_path = dir.join(crate::library::cache_name(&format!("page-{}", page.iter().map(|p| p.file_name.as_str()).collect::<Vec<_>>().join("|")), "forskodun.html"));
                std::fs::write(&page_path, html).map_err(|e| e.to_string())?;
                let exe = crate::helper_exe();
                let mut cmd = std::process::Command::new(exe);
                cmd.arg("--viewer").arg(&page_path).arg(title_for_page(&page));
                #[cfg(windows)]
                {
                    use std::os::windows::process::CommandExt;
                    cmd.creation_flags(0x0800_0000);
                }
                cmd.spawn().map_err(|e| crate::tf!("Gat ekki opnað forskoðunargluggann: {e}", "Couldn't open the preview window: {e}"))?;
                Ok(())
            })();
            let _ = tx.send(Msg::Viewer { job, text: String::new(), frac: 1.0, done: Some(result) });
            c.request_repaint();
        });
        // The window title says what is shown.
        fn title_for_page(page: &[crate::viewer::PageItem]) -> String {
            if page.len() == 1 {
                page[0].name.clone()
            } else {
                crate::tf!("{} atriði", "{} items", page.len())
            }
        }
        let _ = title;
    }

    /// Opens one library file in the preview window.
    pub(super) fn preview_content(&mut self, ctx: &egui::Context, c: &crate::library::ContentItem) {
        let url = if !c.file_url.is_empty() { c.file_url.clone() } else { c.thumb_url.clone() };
        let item = ViewItem { name: c.name.clone(), kind: c.media.clone(), secs: None, source: Source::Url(url) };
        self.open_viewer(ctx, c.name.clone(), vec![item]);
    }

    /// The "preparing preview" notes in the bottom-left corner.
    pub(super) fn viewer_jobs_overlay(&mut self, ctx: &egui::Context) {
        if self.viewer_jobs.iter().all(|j| j.is_none()) {
            self.viewer_jobs.clear();
            return;
        }
        egui::Area::new(egui::Id::new("viewer-jobs"))
            .anchor(egui::Align2::LEFT_BOTTOM, [16.0, -16.0])
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                for j in self.viewer_jobs.iter().flatten() {
                    egui::Frame::new()
                        .fill(c_card())
                        .stroke(Stroke::new(1.0_f32, c_border()))
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(egui::Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.set_width(360.0);
                            ui.label(RichText::new(crate::tf!("Forskoðun: {}", "Preview: {}", j.title)).strong().color(c_text()));
                            ui.label(RichText::new(&j.text).size(12.5).color(c_muted()));
                            ui.add(egui::ProgressBar::new(j.frac).desired_height(6.0));
                        });
                    ui.add_space(6.0);
                }
            });
    }
}

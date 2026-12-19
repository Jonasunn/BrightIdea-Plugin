//! Content, presentations and schedules in the person's BSN.cloud network — the same
//! REST calls BA connected makes (see MECHANICS.md §8).

use crate::bsn::{self, Tokens};
use serde_json::{json, Value};
use sha1::{Digest, Sha1};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::time::Duration;

/// `bsnDefaultUrl + "/Upload" + bsnUploadApiEndpoint` from the original's configuration.
pub const UPLOAD_URL: &str = "https://api.bsn.cloud/Upload/2019/03/REST/";
/// BsnFileUploadItem.chunkSize = 1024 * 512.
pub const CHUNK_SIZE: u64 = 512 * 1024;
/// BsnFileUploadItem.maxChunkRetries.
pub const CHUNK_RETRIES: u32 = 3;

const START_UPLOAD: &str = "application/vnd.bsn.start.content.upload.arguments.201903+json";
const COMPLETE_UPLOAD: &str = "application/vnd.bsn.complete.content.upload.arguments.201903+json";
const UPLOAD_STATUS: &str = "application/vnd.bsn.content.upload.status.201903+json";
const NEGOTIATION_STATUS: &str = "application/vnd.bsn.content.upload.negotiation.status.201903+json";
const UPLOAD_ERROR: &str = "application/vnd.bsn.error+json";

fn s(v: &Value, k: &str) -> String {
    match v.get(k) {
        Some(Value::String(x)) => x.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        _ => String::new(),
    }
}

/// Every item of a paged BSN list (`?marker=..&pageSize=..` → items/isTruncated/nextMarker).
fn list_all(t: &Tokens, path: &str) -> Result<Vec<Value>, String> {
    let mut out = Vec::new();
    let mut marker = String::new();
    for _ in 0..200 {
        let q = if marker.is_empty() { format!("{path}?pageSize=100") } else { format!("{path}?marker={}&pageSize=100", bsn::encode(&marker)) };
        let v = bsn::api(t, "GET", &q, None)?;
        let items = v.get("items").and_then(|x| x.as_array()).cloned().or_else(|| v.as_array().cloned()).unwrap_or_default();
        out.extend(items);
        let truncated = v.get("isTruncated").and_then(|x| x.as_bool()).unwrap_or(false);
        marker = s(&v, "nextMarker");
        if !truncated || marker.is_empty() {
            break;
        }
    }
    Ok(out)
}

// ---------- content ----------

#[derive(Clone, Debug)]
#[allow(dead_code)]
pub struct ContentItem {
    pub id: String,
    pub name: String,
    pub size: u64,
    pub media: String,
    /// The folder it sits in, BSN style: "\" for the top, "\Myndir\" for a folder.
    pub folder: String,
    pub uploaded: String,
    pub hash: String,
    /// BSN marks folders with mediaType "Folder" (bsnIsFolderContentEntity).
    pub is_folder: bool,
    /// The file itself (`physicalPath`) and its thumbnail (`thumbPath`), as
    /// getBsAssetMediaFileItemFromBsn maps them to fileUrl / thumbUrl.
    pub file_url: String,
    pub thumb_url: String,
}

impl ContentItem {
    /// For a folder: the path of what is inside it.
    pub fn inner_path(&self) -> String {
        format!("{}{}\\", self.folder, self.name)
    }
}

/// Normalises a BSN virtual path to "\" or "\A\B\".
pub fn norm_path(p: &str) -> String {
    let parts: Vec<&str> = p.split(['\\', '/']).filter(|x| !x.is_empty()).collect();
    if parts.is_empty() {
        "\\".into()
    } else {
        format!("\\{}\\", parts.join("\\"))
    }
}

pub fn content(t: &Tokens) -> Result<Vec<ContentItem>, String> {
    Ok(list_all(t, "Content/")?
        .iter()
        .map(|c| {
            let is_folder = s(c, "mediaType") == "Folder";
            // Folders carry their name in `name` (getBsAssetFolderItemFromBsn), files in `fileName`.
            let mut name = if is_folder { s(c, "name") } else { s(c, "fileName") };
            if name.is_empty() {
                name = if is_folder { s(c, "fileName") } else { s(c, "name") };
            }
            ContentItem {
                id: s(c, "id"),
                name,
                size: c.get("fileSize").and_then(|x| x.as_u64()).unwrap_or(0),
                media: s(c, "mediaType"),
                folder: norm_path(&s(c, "virtualPath")),
                uploaded: { let u = s(c, "uploadDate"); if u.is_empty() { s(c, "creationDate") } else { u } },
                hash: s(c, "fileHash"),
                is_folder,
                file_url: s(c, "physicalPath"),
                thumb_url: s(c, "thumbPath"),
            }
        })
        .collect())
}

pub fn delete_content(t: &Tokens, id: &str) -> Result<(), String> {
    bsn::api(t, "DELETE", &format!("Content/{}/", bsn::encode(id)), None).map(|_| ())
}

/// The original's media type from the file name (bscGetFileMediaType → BsnUploadMediaType).
pub fn media_type(name: &str) -> &'static str {
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "jpg" | "jpeg" | "png" | "bmp" | "gif" | "webp" => "Image",
        "mp4" | "mov" | "ts" | "mpg" | "mpeg" | "mkv" | "m2ts" | "wmv" | "vob" | "m4v" | "webm" => "Video",
        "mp3" | "wav" | "aac" | "m4a" | "flac" | "ogg" => "Audio",
        "ttf" | "otf" => "Font",
        "css" => "Stylesheet",
        "txt" => "Text",
        _ => "Auto",
    }
}

fn sha1_hex(path: &Path) -> Result<String, String> {
    let mut f = std::fs::File::open(path).map_err(|e| crate::tf!("Gat ekki opnað skrána: {e}", "Couldn't open the file: {e}"))?;
    let mut h = Sha1::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

fn upload_agent() -> ureq::Agent {
    ureq::AgentBuilder::new().timeout(Duration::from_secs(120)).build()
}

fn upload_error(e: ureq::Error) -> String {
    match e {
        ureq::Error::Status(401, _) | ureq::Error::Status(403, _) => crate::i18n::t("BSN.cloud hafnaði upphleðslunni. Skráðu þig inn aftur.", "BSN.cloud refused the upload. Sign in again.").into(),
        ureq::Error::Status(code, r) => {
            let body = r.into_string().unwrap_or_default();
            let msg = serde_json::from_str::<Value>(&body).ok().and_then(|v| v.get("message").or_else(|| v.pointer("/error/message")).and_then(|m| m.as_str()).map(String::from));
            msg.unwrap_or_else(|| crate::tf!("BSN.cloud svaraði með villu ({code}).", "BSN.cloud answered with an error ({code})."))
        }
        other => bsn::transport_error(other),
    }
}

#[allow(dead_code)]
pub enum UploadResult {
    Uploaded(String),
    AlreadyThere,
    /// A file with the same name was replaced: the new copy now plays in `presentations`
    /// presentations (published again) and the old copy was removed. `temp_name` is set when
    /// BSN.cloud would not take a second file with the same name and a stand-in name was used.
    Replaced { presentations: usize, failed: Vec<String>, temp_name: Option<String> },
}

fn temp_name(name: &str) -> String {
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    match name.rsplit_once('.') {
        Some((stem, ext)) => format!("{stem}_{stamp}.{ext}"),
        None => format!("{name}_{stamp}"),
    }
}

/// Uploads a file that replaces `existing` (same name, same folder) everywhere it is used:
/// the new copy is uploaded, every presentation whose `files` list the old copy gets the new
/// one (replace_files → published again, so players pick it up at their next check-in), and
/// the old copy is removed from the library. Without `existing` this is a plain upload.
/// (The original asks for a new name instead; replacing in place is what the person asked for.)
pub fn upload_replacing(t: &Tokens, path: &Path, folder: &str, existing: Option<ContentItem>, progress: &dyn Fn(f32)) -> Result<UploadResult, String> {
    let Some(old) = existing else { return upload(t, path, folder, None, progress) };
    let (res, temp) = match upload(t, path, folder, None, progress) {
        Ok(r) => (r, None),
        Err(e) if e.contains(crate::i18n::t("Skráðu þig inn", "Sign in")) => return Err(e),
        Err(_) => {
            let temp = temp_name(&old.name);
            (upload(t, path, folder, Some(&temp), progress)?, Some(temp))
        }
    };
    let new_id = match res {
        UploadResult::Uploaded(id) => id,
        other => return Ok(other),
    };
    let wanted = temp.clone().unwrap_or_else(|| old.name.clone());
    let folder = norm_path(folder);
    let all = content(t)?;
    let new = all
        .iter()
        .find(|c| !new_id.is_empty() && c.id == new_id)
        .or_else(|| all.iter().find(|c| c.folder == folder && c.name == wanted && c.id != old.id))
        .cloned()
        .ok_or(crate::i18n::t("Nýja skráin fannst ekki í efnissafninu eftir upphleðslu.", "The new file wasn't found in the content library after the upload."))?;
    let mut count = 0;
    let mut failed = Vec::new();
    for p in presentations(t)? {
        let Ok(d) = presentation_detail(t, &p.id) else { continue };
        if let Some(f) = d.files.iter().find(|f| f.id == old.id).cloned() {
            match replace_files(t, &d, &[(f, new.clone())], &[], &[]) {
                Ok(()) => count += 1,
                Err(e) => failed.push(format!("{}: {e}", p.name)),
            }
        }
    }
    // The old copy goes only when every presentation moved to the new one.
    if failed.is_empty() {
        let _ = delete_content(t, &old.id);
    }
    Ok(UploadResult::Replaced { presentations: count, failed, temp_name: temp })
}

/// Uploads one file the way BsnFileUploadItem does:
/// POST Sessions/None/Uploads/ (start, with SHA-1) → POST .../Chunks/?offset=n (512 KiB each,
/// 3 retries) → PUT .../Uploads/<token>/ (complete). A file the server already has in the
/// same folder is not sent again ("matchingFiles"), and that upload is cancelled.
pub fn upload(t: &Tokens, path: &Path, folder: &str, as_name: Option<&str>, progress: &dyn Fn(f32)) -> Result<UploadResult, String> {
    let folder = norm_path(folder);
    let name = match as_name {
        Some(n) => n.to_string(),
        None => path.file_name().and_then(|n| n.to_str()).ok_or(crate::i18n::t("Ógilt skráarheiti", "Invalid file name"))?.to_string(),
    };
    let meta = std::fs::metadata(path).map_err(|e| crate::tf!("Gat ekki lesið skrána: {e}", "Couldn't read the file: {e}"))?;
    let size = meta.len();
    let modified: chrono::DateTime<chrono::Utc> = meta.modified().map(Into::into).unwrap_or_else(|_| chrono::Utc::now());
    progress(0.0);
    let hash = sha1_hex(path)?;
    let mut params = json!({
        "sessionToken": null,
        "uploadToken": null,
        "fileName": name,
        "virtualPath": folder,
        "mediaType": media_type(&name),
        "fileSize": size,
        "fileLastModifiedDate": modified.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        "shA1Hash": hash,
        "fileThumb": null,
    });
    let auth = format!("Bearer {}", t.access);
    let base = format!("{UPLOAD_URL}Sessions/None/Uploads/");
    let accept = format!("{UPLOAD_STATUS}, {NEGOTIATION_STATUS}, {UPLOAD_ERROR}");

    let start: Value = upload_agent()
        .post(&base)
        .set("Authorization", &auth)
        .set("Accept", &accept)
        .set("Content-Type", START_UPLOAD)
        .send_string(&params.to_string())
        .map_err(upload_error)?
        .into_string()
        .ok()
        .and_then(|b| serde_json::from_str(&b).ok())
        .ok_or(crate::i18n::t("Óvænt svar frá BSN.cloud.", "Unexpected answer from BSN.cloud."))?;
    let token = s(&start, "uploadToken");
    if token.is_empty() {
        return Err(crate::i18n::t("BSN.cloud byrjaði ekki upphleðsluna.", "BSN.cloud didn't start the upload.").into());
    }
    params["uploadToken"] = json!(token);
    let item_url = format!("{base}{}/", bsn::encode(&token));

    let matches = start
        .get("matchingFiles")
        .and_then(|m| m.as_array())
        .map(|a| a.iter().any(|f| norm_path(&s(f, "virtualPath")) == folder))
        .unwrap_or(false);
    if matches {
        let _ = upload_agent().delete(&item_url).set("Authorization", &auth).call();
        progress(1.0);
        return Ok(UploadResult::AlreadyThere);
    }

    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut offset = 0u64;
    let mut buf = vec![0u8; CHUNK_SIZE as usize];
    while offset < size {
        let len = CHUNK_SIZE.min(size - offset) as usize;
        file.seek(SeekFrom::Start(offset)).map_err(|e| e.to_string())?;
        file.read_exact(&mut buf[..len]).map_err(|e| e.to_string())?;
        let url = format!("{item_url}Chunks/?offset={offset}");
        let mut tries = 0;
        loop {
            let r = upload_agent()
                .post(&url)
                .set("Authorization", &auth)
                .set("Accept", UPLOAD_ERROR)
                .set("Content-Type", "application/octet-stream")
                .send_bytes(&buf[..len]);
            match r {
                Ok(_) => break,
                Err(e) if tries < CHUNK_RETRIES && !matches!(e, ureq::Error::Status(401, _) | ureq::Error::Status(403, _)) => {
                    tries += 1;
                    std::thread::sleep(Duration::from_secs(tries as u64));
                }
                Err(e) => {
                    let _ = upload_agent().delete(&item_url).set("Authorization", &auth).call();
                    return Err(upload_error(e));
                }
            }
        }
        offset += len as u64;
        progress((offset as f32 / size.max(1) as f32).min(0.99));
    }

    let done: Value = upload_agent()
        .put(&item_url)
        .set("Authorization", &auth)
        .set("Accept", &accept)
        .set("Content-Type", COMPLETE_UPLOAD)
        .send_string(&params.to_string())
        .map_err(upload_error)?
        .into_string()
        .ok()
        .and_then(|b| serde_json::from_str(&b).ok())
        .unwrap_or(Value::Null);
    progress(1.0);
    Ok(UploadResult::Uploaded(s(&done, "contentId")))
}

// ---------- presentations ----------

#[derive(Clone, Debug)]
pub struct Presentation {
    pub id: String,
    pub name: String,
    pub status: String,
    pub model: String,
    pub modified: String,
    /// The presentation's thumbnail (`thumbnailFile.path`), when BSN.cloud has one.
    pub thumb_url: String,
}

pub fn presentations(t: &Tokens) -> Result<Vec<Presentation>, String> {
    Ok(list_all(t, "Presentations/")?
        .iter()
        .map(|p| Presentation {
            id: s(p, "id"),
            name: s(p, "name"),
            status: s(p, "status"),
            model: s(p, "deviceModel"),
            modified: s(p, "lastModifiedDate"),
            thumb_url: p.get("thumbnailFile").map(|f| s(f, "path")).unwrap_or_default(),
        })
        .collect())
}

// ---------- one presentation: its files, and replacing them ----------

/// A file a presentation uses (entity `files[]`: {id, path, type, name, size, hash, mediaType}).
#[derive(Clone, Debug)]
#[allow(dead_code)]
pub struct PresFile {
    /// Download address of the file (`files[].path`).
    pub url: String,
    pub id: String,
    pub name: String,
    pub kind: String,
    pub media: String,
    pub size: u64,
    pub hash: String,
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
pub struct PresentationDetail {
    pub entity: Value,
    pub files: Vec<PresFile>,
    /// Names of the groups that play it (entity `groups[]`).
    pub groups: Vec<String>,
    /// How long each image shows, in seconds, by file name (from the autoplay file's
    /// "timeout" transitions); missing when the image has no timer.
    pub durations: std::collections::HashMap<String, u32>,
    /// The main zone's items in playback order, for the preview player.
    pub sequence: Vec<PlayItem>,
}

/// One step of a presentation as the player would show it.
#[derive(Clone, Debug)]
pub struct PlayItem {
    /// The media state's name in the autoplay file.
    pub state: String,
    pub file: String,
    /// "Image", "Video" or "Audio".
    pub kind: String,
    /// Seconds before it moves on (its timeout); None = until the media ends.
    pub secs: Option<u32>,
}

/// The playback order of the busiest zone in an autoplay file: start at the playlist's
/// `initialMediaStateName` and follow each state's first transition (`sourceMediaState` →
/// `targetMediaState`) until it loops back (autoxml.brs newPlaylist / newTransition).
pub fn play_sequence(autoplay: &Value) -> Vec<PlayItem> {
    fn playlists<'a>(v: &'a Value, out: &mut Vec<&'a serde_json::Map<String, Value>>) {
        match v {
            Value::Object(o) => {
                if o.contains_key("initialMediaStateName") {
                    out.push(o);
                }
                o.values().for_each(|c| playlists(c, out));
            }
            Value::Array(a) => a.iter().for_each(|c| playlists(c, out)),
            _ => {}
        }
    }
    fn states(v: &Value, out: &mut Vec<(String, PlayItem)>) {
        match v {
            Value::Object(o) => {
                let name = o.get("name").and_then(|n| n.as_str()).unwrap_or("");
                for (key, kind) in [("imageItem", "Image"), ("videoItem", "Video"), ("audioItem", "Audio")] {
                    if let Some(f) = o.get(key).and_then(|i| i.get("fileName")).and_then(|f| f.as_str()) {
                        if !name.is_empty() {
                            out.push((name.to_string(), PlayItem { state: name.to_string(), file: f.to_string(), kind: kind.into(), secs: None }));
                        }
                    }
                }
                o.values().for_each(|c| states(c, out));
            }
            Value::Array(a) => a.iter().for_each(|c| states(c, out)),
            _ => {}
        }
    }
    fn transitions(v: &Value, out: &mut Vec<(String, String, Option<u32>)>) {
        match v {
            Value::Object(o) => {
                if let Some(src) = o.get("sourceMediaState").and_then(|s| s.as_str()) {
                    let target = o.get("targetMediaState").and_then(|s| s.as_str()).unwrap_or("").to_string();
                    let ev = o.get("userEvent");
                    let secs = if ev.and_then(|u| u.get("name")).and_then(|n| n.as_str()) == Some("timeout") {
                        ev.and_then(|u| u.get("data")).and_then(interval_of)
                    } else {
                        None
                    };
                    out.push((src.to_string(), target, secs));
                }
                o.values().for_each(|c| transitions(c, out));
            }
            Value::Array(a) => a.iter().for_each(|c| transitions(c, out)),
            _ => {}
        }
    }
    let mut lists = Vec::new();
    playlists(autoplay, &mut lists);
    let mut best: Vec<PlayItem> = Vec::new();
    for pl in lists {
        let pl_value = Value::Object(pl.clone());
        let mut st = Vec::new();
        states(&pl_value, &mut st);
        if st.is_empty() {
            continue;
        }
        let mut tr = Vec::new();
        transitions(&pl_value, &mut tr);
        let start = pl.get("initialMediaStateName").and_then(|s| s.as_str()).filter(|s| !s.is_empty()).map(String::from).unwrap_or_else(|| st[0].0.clone());
        let mut seq = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut cur = start;
        while seen.insert(cur.clone()) && seq.len() < 500 {
            let Some((_, item)) = st.iter().find(|(n, _)| *n == cur) else { break };
            let mut item = item.clone();
            let next = tr.iter().find(|(s, _, _)| *s == cur);
            item.secs = next.and_then(|(_, _, secs)| *secs);
            seq.push(item);
            match next {
                Some((_, t, _)) if !t.is_empty() => cur = t.clone(),
                _ => break,
            }
        }
        // States the chain didn't reach (e.g. interactive branches) come after, in file order.
        for (n, item) in &st {
            if !seen.contains(n) {
                let mut item = item.clone();
                item.secs = tr.iter().find(|(s, _, _)| s == n).and_then(|(_, _, secs)| *secs);
                seq.push(item);
            }
        }
        if seq.len() > best.len() {
            best = seq;
        }
    }
    best
}

/// The local cache folder for previews (%LOCALAPPDATA%\BrightIdea\cache).
pub fn cache_dir() -> std::path::PathBuf {
    crate::data_dir(true).join("cache")
}

/// The files in the cache, and their size together. `with_undo`: also the copies of deleted
/// files kept for Afturkalla (the "eytt" folder).
pub fn cache_usage(with_undo: bool) -> (usize, u64) {
    let mut n = 0;
    let mut bytes = 0;
    walk_cache(&cache_dir(), with_undo, &mut |_, len| {
        n += 1;
        bytes += len;
    });
    (n, bytes)
}

/// Removes the cached files (they are fetched again when needed): the count and size removed,
/// and how many couldn't be removed (e.g. a video playing now). `with_undo` as in `cache_usage`.
pub fn clear_cache(with_undo: bool) -> (usize, u64, usize) {
    let (mut n, mut bytes, mut kept) = (0, 0, 0);
    walk_cache(&cache_dir(), with_undo, &mut |p, len| {
        if std::fs::remove_file(p).is_ok() {
            n += 1;
            bytes += len;
        } else {
            kept += 1;
        }
    });
    // folders left empty
    if with_undo {
        if let Ok(rd) = std::fs::read_dir(cache_dir().join("eytt")) {
            for e in rd.flatten() {
                let _ = std::fs::remove_dir(e.path());
            }
        }
        let _ = std::fs::remove_dir(cache_dir().join("eytt"));
    }
    (n, bytes, kept)
}

fn walk_cache(dir: &std::path::Path, with_undo: bool, f: &mut dyn FnMut(&std::path::Path, u64)) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        let Ok(m) = e.metadata() else { continue };
        if m.is_dir() {
            if with_undo || p.file_name().is_none_or(|n| n != "eytt") {
                walk_cache(&p, with_undo, f);
            }
        } else {
            f(&p, m.len());
        }
    }
}

/// The cache file name for a download: a short hash of its address plus the file's own name.
pub fn cache_name(url: &str, name: &str) -> String {
    let h: String = Sha1::digest(url.as_bytes()).iter().take(8).map(|b| format!("{b:02x}")).collect();
    let safe: String = name.chars().map(|c| if r#"\/:*?"<>|"#.contains(c) || c.is_control() { '_' } else { c }).collect();
    format!("{h}_{safe}")
}

/// Saves `url` into the cache (once; later calls reuse the file) and returns its path.
/// `progress` gets bytes done and the total when the server tells it.
pub fn cache_file(url: &str, name: &str, token: Option<&str>, progress: &dyn Fn(u64, Option<u64>)) -> Result<std::path::PathBuf, String> {
    let dir = cache_dir();
    std::fs::create_dir_all(&dir).map_err(|e| crate::tf!("Gat ekki búið til skyndiminni: {e}", "Couldn't make the cache: {e}"))?;
    let path = dir.join(cache_name(url, name));
    if std::fs::metadata(&path).map(|m| m.len() > 0).unwrap_or(false) {
        return Ok(path);
    }
    let agent = ureq::AgentBuilder::new().timeout_read(Duration::from_secs(120)).timeout_connect(Duration::from_secs(20)).build();
    let resp = match agent.get(url).call() {
        Ok(r) => r,
        Err(ureq::Error::Status(401, _)) | Err(ureq::Error::Status(403, _)) if token.is_some() => agent
            .get(url)
            .set("Authorization", &format!("Bearer {}", token.unwrap_or("")))
            .call()
            .map_err(bsn::transport_error)?,
        Err(e) => return Err(bsn::transport_error(e)),
    };
    let total = resp.header("Content-Length").and_then(|v| v.parse::<u64>().ok());
    let part = path.with_extension("part");
    let mut out = std::fs::File::create(&part).map_err(|e| e.to_string())?;
    let mut reader = resp.into_reader();
    let mut buf = vec![0u8; 256 * 1024];
    let mut done = 0u64;
    loop {
        let n = reader.read(&mut buf).map_err(|e| crate::tf!("Niðurhal rofnaði: {e}", "The download broke off: {e}"))?;
        if n == 0 {
            break;
        }
        std::io::Write::write_all(&mut out, &buf[..n]).map_err(|e| e.to_string())?;
        done += n as u64;
        progress(done, total);
    }
    drop(out);
    std::fs::rename(&part, &path).map_err(|e| e.to_string())?;
    Ok(path)
}

/// JSON pointers of every object in `v` that has key `key`.
fn pointers_with(v: &Value, key: &str, here: String, out: &mut Vec<String>) {
    match v {
        Value::Object(o) => {
            if o.contains_key(key) {
                out.push(here.clone());
            }
            for (k, c) in o {
                pointers_with(c, key, format!("{here}/{}", k.replace('~', "~0").replace('/', "~1")), out);
            }
        }
        Value::Array(a) => a.iter().enumerate().for_each(|(i, c)| pointers_with(c, key, format!("{here}/{i}"), out)),
        _ => {}
    }
}

/// The pointer of the first array under `v` whose items satisfy `pred`.
fn array_where(v: &Value, here: String, pred: &dyn Fn(&Value) -> bool) -> Option<String> {
    match v {
        Value::Array(a) if a.iter().any(pred) => Some(here),
        Value::Array(a) => a.iter().enumerate().find_map(|(i, c)| array_where(c, format!("{here}/{i}"), pred)),
        Value::Object(o) => o.iter().find_map(|(k, c)| array_where(c, format!("{here}/{}", k.replace('~', "~0").replace('/', "~1")), pred)),
        _ => None,
    }
}

/// Adds a picture at the end of the busiest zone's loop in an autoplay file: a copy of the
/// last image state showing `file`, a timeout transition of `secs` from it to where the last
/// state used to go, and the last state now going to it (the same shape as the generator's
/// states and transitions). Returns an error when the presentation has no image to copy.
pub fn add_image_state(autoplay: &mut Value, file: &str, secs: u32) -> Result<(), String> {
    let mut lists = Vec::new();
    pointers_with(autoplay, "initialMediaStateName", String::new(), &mut lists);
    let is_state = |x: &Value| x.get("name").is_some() && (x.get("imageItem").is_some() || x.get("videoItem").is_some());
    let is_trans = |x: &Value| x.get("sourceMediaState").is_some();
    // The playlist with the most image/video states.
    let best = lists
        .iter()
        .filter_map(|p| {
            let pl = autoplay.pointer(p)?;
            let sp = array_where(pl, p.clone(), &is_state)?;
            let n = autoplay.pointer(&sp)?.as_array()?.iter().filter(|x| is_state(x)).count();
            Some((p.clone(), sp, n))
        })
        .max_by_key(|(_, _, n)| *n)
        .ok_or(crate::i18n::t("Kynningin hefur engan spilunarlista með myndum.", "The presentation has no playlist with pictures."))?;
    let (pl_ptr, states_ptr, _) = best;
    let pl = autoplay.pointer(&pl_ptr).cloned().unwrap_or(Value::Null);
    let trans_ptr = array_where(&pl, pl_ptr.clone(), &is_trans).ok_or(crate::i18n::t("Kynningin hefur engar færslur milli mynda.", "The presentation has no transitions between pictures."))?;
    let order: Vec<String> = play_sequence(&pl).iter().map(|i| i.file.clone()).collect();
    let states = autoplay.pointer(&states_ptr).and_then(|a| a.as_array()).cloned().unwrap_or_default();
    let trans = autoplay.pointer(&trans_ptr).and_then(|a| a.as_array()).cloned().unwrap_or_default();
    let name_of = |x: &Value| x.get("name").and_then(|n| n.as_str()).unwrap_or("").to_string();
    // The chain from the start; the last state is where the loop closes.
    let start = pl.get("initialMediaStateName").and_then(|s| s.as_str()).filter(|s| !s.is_empty()).map(String::from).or_else(|| states.iter().find(|x| is_state(x)).map(name_of)).unwrap_or_default();
    let mut chain = vec![start.clone()];
    let mut cur = start.clone();
    while let Some(next) = trans.iter().find(|t| t.get("sourceMediaState").and_then(|s| s.as_str()) == Some(cur.as_str())).and_then(|t| t.get("targetMediaState")).and_then(|s| s.as_str()) {
        if next.is_empty() || chain.iter().any(|c| c == next) || chain.len() > 500 {
            break;
        }
        chain.push(next.to_string());
        cur = next.to_string();
    }
    let last = chain.last().cloned().unwrap_or_default();
    let template_state = chain
        .iter()
        .rev()
        .find_map(|n| states.iter().find(|x| name_of(x) == *n && x.get("imageItem").is_some()))
        .or_else(|| states.iter().find(|x| x.get("imageItem").is_some()))
        .cloned()
        .ok_or(crate::i18n::t("Kynningin hefur enga mynd til að byggja nýja mynd á.", "The presentation has no picture to base a new picture on."))?;
    let template_trans = trans
        .iter()
        .find(|t| t.get("sourceMediaState").and_then(|s| s.as_str()) == Some(name_of(&template_state).as_str()) && t.pointer("/userEvent/name").and_then(|n| n.as_str()) == Some("timeout"))
        .or_else(|| trans.iter().find(|t| t.pointer("/userEvent/name").and_then(|n| n.as_str()) == Some("timeout")))
        .cloned()
        .ok_or(crate::i18n::t("Kynningin hefur engan sýningartíma til að byggja á.", "The presentation has no display time to base it on."))?;
    let mut new_name = format!("{}_skj", file);
    let mut k = 1;
    while states.iter().any(|x| name_of(x) == new_name) {
        k += 1;
        new_name = format!("{file}_skj{k}");
    }
    let mut state = template_state;
    state["name"] = Value::from(new_name.clone());
    state["imageItem"]["fileName"] = Value::from(file);
    // Where the last state went (usually back to the start) is where the new one goes.
    let last_idx = trans.iter().position(|t| t.get("sourceMediaState").and_then(|s| s.as_str()) == Some(last.as_str()));
    let back_to = last_idx.and_then(|i| trans[i].get("targetMediaState")).and_then(|s| s.as_str()).map(String::from).unwrap_or(start);
    let mut t = template_trans;
    t["sourceMediaState"] = Value::from(new_name.clone());
    t["targetMediaState"] = Value::from(back_to);
    t["userEvent"]["data"] = json!({ "interval": secs });
    if let Some(i) = last_idx {
        if let Some(lt) = autoplay.pointer_mut(&format!("{trans_ptr}/{i}")) {
            lt["targetMediaState"] = Value::from(new_name.clone());
        }
    }
    autoplay.pointer_mut(&states_ptr).and_then(|a| a.as_array_mut()).ok_or(crate::i18n::t("Gat ekki bætt við mynd.", "Couldn't add the picture."))?.push(state);
    autoplay.pointer_mut(&trans_ptr).and_then(|a| a.as_array_mut()).ok_or(crate::i18n::t("Gat ekki bætt við mynd.", "Couldn't add the picture."))?.push(t);
    let _ = order;
    Ok(())
}

// ---------- the timeline: order, display times, new and removed items ----------

/// One item on a presentation's timeline, in playback order.
#[derive(Clone, Debug)]
pub struct SlideSpec {
    /// The media state it already has in the autoplay file; None for a new item.
    pub state: Option<String>,
    /// The file it shows.
    pub file: ContentItem,
    /// Seconds it shows (pictures); None plays a video or sound to its end.
    pub secs: Option<u32>,
}

/// The busiest playlist of an autoplay file: pointers to it, to its media states and to its
/// transitions.
fn main_playlist(autoplay: &Value) -> Result<(String, String, String), String> {
    let mut lists = Vec::new();
    pointers_with(autoplay, "initialMediaStateName", String::new(), &mut lists);
    let is_state = |x: &Value| x.get("name").is_some() && (x.get("imageItem").is_some() || x.get("videoItem").is_some() || x.get("audioItem").is_some());
    let is_trans = |x: &Value| x.get("sourceMediaState").is_some();
    let (pl_ptr, states_ptr, _) = lists
        .iter()
        .filter_map(|p| {
            let pl = autoplay.pointer(p)?;
            let sp = array_where(pl, p.clone(), &is_state)?;
            let n = autoplay.pointer(&sp)?.as_array()?.iter().filter(|x| is_state(x)).count();
            Some((p.clone(), sp, n))
        })
        .max_by_key(|(_, _, n)| *n)
        .ok_or(crate::i18n::t("Kynningin hefur engan spilunarlista með myndum eða myndböndum.", "The presentation has no playlist with pictures or videos."))?;
    let pl = autoplay.pointer(&pl_ptr).cloned().unwrap_or(Value::Null);
    let trans_ptr = array_where(&pl, pl_ptr.clone(), &is_trans).ok_or(crate::i18n::t("Kynningin hefur engar færslur á milli atriða.", "The presentation has no transitions between items."))?;
    Ok((pl_ptr, states_ptr, trans_ptr))
}

fn item_key(kind: &str) -> &'static str {
    match kind {
        "Video" => "videoItem",
        "Audio" => "audioItem",
        _ => "imageItem",
    }
}

fn state_file(state: &Value) -> Option<(String, &'static str)> {
    for (key, kind) in [("imageItem", "Image"), ("videoItem", "Video"), ("audioItem", "Audio")] {
        if let Some(f) = state.get(key).and_then(|i| i.get("fileName")).and_then(|f| f.as_str()) {
            return Some((f.to_string(), kind));
        }
    }
    None
}

/// Rewrites the main loop of an autoplay file to play `slides` in that order: each state goes
/// on to the next (the last back to the first), pictures get their display time, states no
/// longer on the timeline are taken out (with their transitions), new items are made as
/// copies of an existing state and transition of the same kind (as the generator writes them),
/// and an item whose file changed shows the new file. Updates the presentation's `files` list
/// and, where a file was replaced everywhere, the project file. Returns what changed, in words.
pub fn apply_timeline(autoplay: &mut Value, project: &mut Value, files: &mut Vec<Value>, known: &[PresFile], slides: &[SlideSpec]) -> Result<Vec<String>, String> {
    if slides.is_empty() {
        return Err(crate::i18n::t("Kynningin verður að hafa að minnsta kosti eitt atriði á tímalínunni.", "The presentation must have at least one item on the timeline.").into());
    }
    let (pl_ptr, states_ptr, trans_ptr) = main_playlist(autoplay)?;
    let mut states = autoplay.pointer(&states_ptr).and_then(|a| a.as_array()).cloned().unwrap_or_default();
    let mut trans = autoplay.pointer(&trans_ptr).and_then(|a| a.as_array()).cloned().unwrap_or_default();
    let name_of = |x: &Value| x.get("name").and_then(|n| n.as_str()).unwrap_or("").to_string();
    let src_of = |x: &Value| x.get("sourceMediaState").and_then(|n| n.as_str()).unwrap_or("").to_string();
    let event_of = |x: &Value| x.pointer("/userEvent/name").and_then(|n| n.as_str()).unwrap_or("").to_string();
    let mut notes = Vec::new();
    let mut replaced: Vec<(PresFile, ContentItem)> = Vec::new();

    // 1. The state of each item (existing, changed, or new).
    let mut order: Vec<String> = Vec::new();
    let mut new_states: Vec<(String, &SlideSpec)> = Vec::new();
    for s in slides {
        let kind = if s.file.media.is_empty() { media_type(&s.file.name).to_string() } else { s.file.media.clone() };
        match s.state.as_ref().and_then(|n| states.iter().position(|x| name_of(x) == *n)) {
            Some(i) => {
                let (old_file, old_kind) = state_file(&states[i]).ok_or(crate::i18n::t("Óvænt atriði í spilunarskránni.", "Unexpected item in the playlist."))?;
                if old_file != s.file.name {
                    if old_kind != kind {
                        return Err(crate::tf!("„{old_file}“ er {old_kind} en „{}“ er {kind}; settu skrá af sömu tegund í staðinn.", "“{old_file}” is {old_kind} but “{}” is {kind}; put in a file of the same kind.", s.file.name));
                    }
                    let old = known.iter().find(|f| f.name == old_file).cloned().unwrap_or(PresFile {
                        url: String::new(),
                        id: String::new(),
                        name: old_file.clone(),
                        kind: "Media".into(),
                        media: old_kind.into(),
                        size: 0,
                        hash: String::new(),
                    });
                    swap_file(&mut states[i], &old, &s.file);
                    notes.push(format!("{old_file} → {}", s.file.name));
                    replaced.push((old, s.file.clone()));
                }
                order.push(name_of(&states[i]));
            }
            None => {
                let key = item_key(&kind);
                let template = order
                    .iter()
                    .rev()
                    .filter_map(|n| states.iter().find(|x| name_of(x) == *n))
                    .find(|x| x.get(key).is_some())
                    .or_else(|| states.iter().find(|x| x.get(key).is_some()))
                    .cloned()
                    .ok_or_else(|| crate::tf!("Kynningin hefur ekkert atriði af tegundinni {kind} til að byggja „{}“ á.", "The presentation has no item of the kind {kind} to base “{}” on.", s.file.name))?;
                let mut name = format!("{}_skj", s.file.name);
                let mut k = 1;
                while states.iter().any(|x| name_of(x) == name) || new_states.iter().any(|(n, _)| *n == name) {
                    k += 1;
                    name = format!("{}_skj{k}", s.file.name);
                }
                let mut st = template;
                st["name"] = Value::from(name.clone());
                if let Some(old) = state_file(&st).map(|(f, _)| f) {
                    let old = PresFile { url: String::new(), id: String::new(), name: old, kind: "Media".into(), media: kind.clone(), size: 0, hash: String::new() };
                    swap_file(&mut st, &old, &s.file);
                }
                st[key]["fileName"] = Value::from(s.file.name.clone());
                states.push(st);
                notes.push(format!("+ {}", s.file.name));
                new_states.push((name.clone(), s));
                order.push(name);
            }
        }
    }
    // 2. States no longer on the timeline go, with the transitions out of them.
    let removed: Vec<String> = states.iter().filter(|x| state_file(x).is_some()).map(name_of).filter(|n| !order.contains(n)).collect();
    for n in &removed {
        if let Some((f, _)) = states.iter().find(|x| name_of(x) == *n).and_then(state_file) {
            notes.push(format!("− {f}"));
        }
    }
    states.retain(|x| !removed.contains(&name_of(x)));
    trans.retain(|t| !removed.contains(&src_of(t)));
    // Anything else that led to a removed state now leads to the first item.
    for t in trans.iter_mut() {
        if t.get("targetMediaState").and_then(|x| x.as_str()).is_some_and(|x| removed.iter().any(|r| r == x)) {
            t["targetMediaState"] = Value::from(order[0].clone());
        }
    }
    // 3. Each item goes on to the next; pictures get their time.
    let chain_kind = |t: &Value| matches!(event_of(t).as_str(), "timeout" | "mediaEnd" | "videoEnd" | "audioEnd");
    for (i, name) in order.iter().enumerate() {
        let next = order[(i + 1) % order.len()].clone();
        let spec = &slides[i];
        let existing = trans.iter().position(|t| src_of(t) == *name && chain_kind(t)).or_else(|| trans.iter().position(|t| src_of(t) == *name));
        match existing {
            Some(ti) => {
                trans[ti]["targetMediaState"] = Value::from(next);
                if let (Some(secs), "timeout") = (spec.secs, event_of(&trans[ti]).as_str()) {
                    let old = trans[ti].pointer("/userEvent/data").and_then(interval_of);
                    if old != Some(secs) && spec.state.is_some() {
                        notes.push(crate::tf!("{}: {secs} sek", "{}: {secs} s", spec.file.name));
                    }
                    trans[ti]["userEvent"]["data"] = json!({ "interval": secs });
                }
            }
            None => {
                // A new item: a copy of a transition of the same kind (timeout for pictures).
                let want_timeout = spec.secs.is_some();
                let template = trans
                    .iter()
                    .find(|t| if want_timeout { event_of(t) == "timeout" } else { event_of(t) != "timeout" && chain_kind(t) })
                    .or_else(|| trans.iter().find(|t| chain_kind(t)))
                    .cloned()
                    .ok_or(crate::i18n::t("Kynningin hefur enga færslu milli atriða til að byggja á.", "The presentation has no transition between items to base it on."))?;
                let mut t = template;
                t["sourceMediaState"] = Value::from(name.clone());
                t["targetMediaState"] = Value::from(next);
                if let Some(secs) = spec.secs {
                    if event_of(&t) == "timeout" {
                        t["userEvent"]["data"] = json!({ "interval": secs });
                    }
                }
                trans.push(t);
            }
        }
    }
    *autoplay.pointer_mut(&states_ptr).ok_or(crate::i18n::t("Gat ekki breytt spilunarskránni.", "Couldn't change the playlist."))? = Value::Array(states);
    *autoplay.pointer_mut(&trans_ptr).ok_or(crate::i18n::t("Gat ekki breytt spilunarskránni.", "Couldn't change the playlist."))? = Value::Array(trans);
    if let Some(pl) = autoplay.pointer_mut(&pl_ptr) {
        pl["initialMediaStateName"] = Value::from(order[0].clone());
    }
    let _ = new_states;

    // 4. The presentation's files: new ones in, media no longer used out.
    let text = autoplay.to_string();
    for sl in slides {
        let c = &sl.file;
        let known_file = files.iter().any(|f| (!c.id.is_empty() && same_id(f.get("id").unwrap_or(&Value::Null), &c.id)) || s(f, "name") == c.name);
        if !known_file {
            files.push(json!({
                "id": c.id.parse::<i64>().map(Value::from).unwrap_or(Value::from(c.id.clone())),
                "path": null, "type": "Media", "name": c.name, "size": c.size,
                "hash": if c.hash.is_empty() { Value::Null } else { Value::from(c.hash.clone()) },
                "creationDate": null, "lastModifiedDate": null, "mediaType": c.media,
            }));
        }
    }
    files.retain(|f| {
        let media = s(f, "type") == "Media" || s(f, "type").is_empty();
        !media || text.contains(&format!("\"{}\"", s(f, "name")))
    });
    // 5. The project file follows a file that was replaced everywhere.
    for (old, new) in &replaced {
        if !text.contains(&format!("\"{}\"", old.name)) {
            swap_file(project, old, new);
        }
    }
    Ok(notes)
}

/// A presentation's documents as published (for publishing it again as it was).
#[derive(Clone, Debug)]
pub struct Docs {
    pub project: Value,
    pub autoplay: Value,
    pub files: Vec<Value>,
}

/// Publishes a presentation again with its timeline as `slides` (apply_timeline). Returns the
/// documents before and after, so the change can be undone.
pub fn save_timeline(t: &Tokens, detail: &PresentationDetail, slides: &[SlideSpec]) -> Result<(Docs, Docs), String> {
    let e = &detail.entity;
    let project0 = stored_json(e.get("projectFile"), crate::i18n::t("verkefnisskrá (bpfx)", "project file (bpfx)"))?;
    let autoplay0 = stored_json(e.get("autoplayFile"), crate::i18n::t("spilunarskrá (autoplay)", "playlist (autoplay)"))?;
    let files0 = e.get("files").and_then(|f| f.as_array()).cloned().unwrap_or_default();
    let (mut project, mut autoplay, mut files) = (project0.clone(), autoplay0.clone(), files0.clone());
    apply_timeline(&mut autoplay, &mut project, &mut files, &detail.files, slides)?;
    publish(t, e, project.clone(), autoplay.clone(), files.clone(), None)?;
    Ok((Docs { project: project0, autoplay: autoplay0, files: files0 }, Docs { project, autoplay, files }))
}

/// Publishes a presentation with these documents (undoing or redoing a timeline save).
pub fn publish_docs(t: &Tokens, entity: &Value, project: Value, autoplay: Value, files: Vec<Value>) -> Result<(), String> {
    publish(t, entity, project, autoplay, files, None)
}

/// Downloads a file (thumbnail, image, video) from BSN.cloud storage; tries without a token
/// first (as getStoredJsonFile does) and with the Bearer token when storage asks for one.
pub fn fetch_bytes(url: &str, token: Option<&str>, limit: u64) -> Result<Vec<u8>, String> {
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(60)).build();
    let resp = match agent.get(url).call() {
        Ok(r) => r,
        Err(ureq::Error::Status(401, _)) | Err(ureq::Error::Status(403, _)) if token.is_some() => agent
            .get(url)
            .set("Authorization", &format!("Bearer {}", token.unwrap_or("")))
            .call()
            .map_err(bsn::transport_error)?,
        Err(e) => return Err(bsn::transport_error(e)),
    };
    let mut buf = Vec::new();
    resp.into_reader().take(limit).read_to_end(&mut buf).map_err(|e| e.to_string())?;
    Ok(buf)
}

/// Image states in an autoplay document: state name → image file name.
/// States look like `{ name, imageItem: { fileName, ... } }` (autoxml.brs newState / newImagePlaylistItem).
fn image_states(v: &Value, out: &mut Vec<(String, String)>) {
    match v {
        Value::Object(o) => {
            if let Some(file) = o.get("imageItem").and_then(|i| i.get("fileName")).and_then(|f| f.as_str()) {
                let state = o.get("name").or_else(|| o.get("uniqueIdentifier")).and_then(|n| n.as_str()).unwrap_or("");
                if !state.is_empty() {
                    out.push((state.to_string(), file.to_string()));
                }
            }
            for c in o.values() {
                image_states(c, out);
            }
        }
        Value::Array(a) => a.iter().for_each(|c| image_states(c, out)),
        _ => {}
    }
}

/// Visits every transition `{ sourceMediaState, userEvent: { name: "timeout", data: { interval } } }`
/// (autoxml.brs newTransition: timeout → interval seconds).
fn timeout_transitions(v: &mut Value, f: &mut dyn FnMut(&str, &mut Value)) {
    match v {
        Value::Object(o) => {
            let is_timeout = o.get("userEvent").and_then(|u| u.get("name")).and_then(|n| n.as_str()) == Some("timeout");
            if is_timeout {
                if let Some(src) = o.get("sourceMediaState").and_then(|s| s.as_str()).map(String::from) {
                    if let Some(data) = o.get_mut("userEvent").and_then(|u| u.get_mut("data")) {
                        f(&src, data);
                    }
                }
            }
            for c in o.values_mut() {
                timeout_transitions(c, f);
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|c| timeout_transitions(c, f)),
        _ => {}
    }
}

fn interval_of(data: &Value) -> Option<u32> {
    match data.get("interval") {
        Some(Value::Number(n)) => n.as_f64().map(|x| x.round() as u32),
        Some(Value::String(s)) => s.trim().parse::<f64>().ok().map(|x| x.round() as u32),
        _ => None,
    }
}

pub fn image_durations(autoplay: &Value) -> std::collections::HashMap<String, u32> {
    let mut states = Vec::new();
    image_states(autoplay, &mut states);
    let mut out = std::collections::HashMap::new();
    let mut doc = autoplay.clone();
    timeout_transitions(&mut doc, &mut |src, data| {
        if let (Some((_, file)), Some(secs)) = (states.iter().find(|(s, _)| s == src), interval_of(data)) {
            out.entry(file.clone()).or_insert(secs);
        }
    });
    out
}

/// Sets how long an image shows: every timeout transition leaving a state that shows `file`
/// gets `interval = secs` in the autoplay file; in the project file the timer events of the
/// media states with those names get the same interval. Returns places changed in autoplay.
pub fn set_image_duration(autoplay: &mut Value, project: &mut Value, file: &str, secs: u32) -> usize {
    let mut states = Vec::new();
    image_states(autoplay, &mut states);
    let names: Vec<String> = states.into_iter().filter(|(_, f)| f == file).map(|(s, _)| s).collect();
    let mut n = 0;
    timeout_transitions(autoplay, &mut |src, data| {
        if names.iter().any(|s| s == src) {
            if let Some(o) = data.as_object_mut() {
                o.insert("interval".into(), Value::from(secs));
                n += 1;
            }
        }
    });
    // Project (bsdm): media states named like the autoplay states → their ids → timer events.
    let mut ids = Vec::new();
    collect_state_ids(project, &names, &mut ids);
    set_timer_intervals(project, &ids, secs);
    n
}

fn collect_state_ids(v: &Value, names: &[String], ids: &mut Vec<String>) {
    match v {
        Value::Object(o) => {
            if let (Some(Value::String(name)), Some(id)) = (o.get("name"), o.get("id")) {
                if names.contains(name) {
                    ids.push(match id { Value::String(s) => s.clone(), other => other.to_string() });
                }
            }
            o.values().for_each(|c| collect_state_ids(c, names, ids));
        }
        Value::Array(a) => a.iter().for_each(|c| collect_state_ids(c, names, ids)),
        _ => {}
    }
}

fn set_timer_intervals(v: &mut Value, ids: &[String], secs: u32) {
    match v {
        Value::Object(o) => {
            let owner = o.get("mediaStateId").map(|x| match x { Value::String(s) => s.clone(), other => other.to_string() });
            if owner.is_some_and(|id| ids.contains(&id)) {
                if let Some(d) = o.get_mut("data").and_then(|d| d.as_object_mut()) {
                    if d.contains_key("interval") {
                        d.insert("interval".into(), Value::from(secs));
                    }
                }
            }
            o.values_mut().for_each(|c| set_timer_intervals(c, ids, secs));
        }
        Value::Array(a) => a.iter_mut().for_each(|c| set_timer_intervals(c, ids, secs)),
        _ => {}
    }
}

pub fn presentation_detail(t: &Tokens, id: &str) -> Result<PresentationDetail, String> {
    let entity = bsn::api(t, "GET", &format!("Presentations/{}/", bsn::encode(id)), None)?;
    let files = entity
        .get("files")
        .and_then(|f| f.as_array())
        .map(|a| {
            a.iter()
                .map(|f| PresFile {
                    id: s(f, "id"),
                    name: s(f, "name"),
                    kind: s(f, "type"),
                    media: { let m = s(f, "mediaType"); if m.is_empty() { media_type(&s(f, "name")).to_string() } else { m } },
                    size: f.get("size").and_then(|x| x.as_u64()).unwrap_or(0),
                    hash: s(f, "hash"),
                    url: s(f, "path"),
                })
                .collect()
        })
        .unwrap_or_default();
    let groups = entity
        .get("groups")
        .and_then(|g| g.as_array())
        .map(|a| a.iter().map(|g| { let n = s(g, "name"); if n.is_empty() { s(g, "id") } else { n } }).collect())
        .unwrap_or_default();
    // The autoplay file tells how long each image shows; a presentation without one still opens.
    let autoplay = stored_json(entity.get("autoplayFile"), crate::i18n::t("spilunarskrá", "playlist")).ok();
    let durations = autoplay.as_ref().map(image_durations).unwrap_or_default();
    let sequence = autoplay.as_ref().map(play_sequence).unwrap_or_default();
    Ok(PresentationDetail { entity, files, groups, durations, sequence })
}

/// A stored presentation file (project or autoplay) read from its `path`, as getStoredJsonFile does.
fn stored_json(file: Option<&Value>, what: &str) -> Result<Value, String> {
    let path = file.map(|f| s(f, "path")).filter(|p| !p.is_empty()).ok_or_else(|| crate::tf!("Kynningin hefur enga {what} í BSN.cloud.", "The presentation has no {what} in BSN.cloud."))?;
    let text = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(60))
        .build()
        .get(&path)
        .call()
        .map_err(|e| crate::tf!("Gat ekki sótt {what}: {}", "Couldn't get the {what}: {}", bsn::transport_error(e)))?
        .into_string()
        .map_err(|e| e.to_string())?;
    serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|_| crate::tf!("{what} er á eldra sniði sem BrightIdea getur ekki breytt. Opnaðu kynninguna einu sinni í BA connected og vistaðu hana.", "The {what} is in an older format that BrightIdea can't change. Open the presentation once in BA connected and save it."))
}

fn hash_core(h: &str) -> String {
    let l = h.trim().to_ascii_lowercase();
    l.rsplit(':').next().unwrap_or(&l).to_string()
}

fn same_id(v: &Value, id: &str) -> bool {
    match v {
        Value::Number(n) => n.to_string() == id,
        Value::String(x) => x == id,
        _ => false,
    }
}

fn id_like(old: &Value, new_id: &str) -> Value {
    match old {
        Value::Number(_) => new_id.parse::<i64>().map(Value::from).unwrap_or_else(|_| Value::from(new_id)),
        _ => Value::from(new_id),
    }
}

/// Swaps one file for another everywhere a presentation document refers to it: objects that
/// name the old file (name/fileName) get the new name, network id, hash and size; plain
/// strings equal to the old name or hash are swapped too. Returns how many places changed.
pub fn swap_file(v: &mut Value, old: &PresFile, new: &ContentItem) -> usize {
    let mut n = 0;
    match v {
        Value::Object(o) => {
            let names_old = ["name", "fileName"].iter().any(|k| o.get(*k).and_then(|x| x.as_str()) == Some(old.name.as_str()));
            let id_keys = ["networkId", "contentId"];
            let id_conflict = id_keys.iter().any(|k| o.get(*k).map(|x| !same_id(x, &old.id) && !x.is_null()).unwrap_or(false));
            if names_old && !id_conflict {
                for k in ["name", "fileName"] {
                    if o.get(k).and_then(|x| x.as_str()) == Some(old.name.as_str()) {
                        o.insert(k.into(), Value::from(new.name.clone()));
                    }
                }
                for k in ["networkId", "contentId"] {
                    if let Some(x) = o.get(k).cloned() {
                        o.insert(k.into(), id_like(&x, &new.id));
                    }
                }
                if let Some(x) = o.get("id").cloned() {
                    if same_id(&x, &old.id) {
                        o.insert("id".into(), id_like(&x, &new.id));
                    }
                }
                for k in ["fileHash", "hash"] {
                    if let Some(h) = o.get(k).and_then(|x| x.as_str()).map(String::from) {
                        if !new.hash.is_empty() && (old.hash.is_empty() || hash_core(&h) == hash_core(&old.hash)) {
                            o.insert(k.into(), Value::from(new.hash.clone()));
                        }
                    }
                }
                for k in ["fileSize", "size"] {
                    if o.get(k).map(|x| x.is_number()).unwrap_or(false) {
                        o.insert(k.into(), Value::from(new.size));
                    }
                }
                if let Some(p) = o.get("virtualPath").and_then(|x| x.as_str()) {
                    if p.starts_with('\\') {
                        o.insert("virtualPath".into(), Value::from(new.folder.clone()));
                    }
                }
                if let Some(l) = o.get("locator").and_then(|x| x.as_str()).map(String::from) {
                    if !old.id.is_empty() && l.contains(&old.id) {
                        o.insert("locator".into(), Value::from(l.replace(&old.id, &new.id)));
                    }
                }
                n += 1;
            }
            // Name and hash fields of an object are decided above (an object that names the same
            // file but has another network id is a different file and stays as it is).
            for (k, child) in o.iter_mut() {
                if child.is_string() && ["name", "fileName", "fileHash", "hash"].contains(&k.as_str()) {
                    continue;
                }
                n += swap_file(child, old, new);
            }
        }
        Value::Array(a) => {
            for child in a.iter_mut() {
                n += swap_file(child, old, new);
            }
        }
        Value::String(x) => {
            if *x == old.name {
                *x = new.name.clone();
                n += 1;
            } else if !old.hash.is_empty() && !new.hash.is_empty() && hash_core(x) == hash_core(&old.hash) && x.len() >= 32 {
                *x = new.hash.clone();
                n += 1;
            }
        }
        _ => {}
    }
    n
}

fn stored_ref(v: Option<&Value>) -> Value {
    match v.map(|f| s(f, "id")).filter(|id| !id.is_empty()) {
        Some(id) => json!({ "type": "Stored", "id": id.parse::<i64>().map(Value::from).unwrap_or(Value::from(id)) }),
        None => Value::Null,
    }
}

/// Replaces files in a published presentation and publishes it again, the way the original's
/// publishPresentation does: PUT Presentations/<id>/ with the project file and autoplay file
/// sent as new files (type "New", transferEncoding "none"), the other files kept by id
/// (type "Stored"), status "Published" and the updated `files` list.
pub fn replace_files(t: &Tokens, detail: &PresentationDetail, swaps: &[(PresFile, ContentItem)], durations: &[(String, u32)], adds: &[(ContentItem, u32)]) -> Result<(), String> {
    let e = &detail.entity;
    let mut project = stored_json(e.get("projectFile"), crate::i18n::t("verkefnisskrá (bpfx)", "project file (bpfx)"))?;
    let mut autoplay = stored_json(e.get("autoplayFile"), crate::i18n::t("spilunarskrá (autoplay)", "playlist (autoplay)"))?;
    // Display times first, while the files still have their old names.
    for (file, secs) in durations {
        if set_image_duration(&mut autoplay, &mut project, file, *secs) == 0 {
            return Err(crate::tf!("Fann engan sýningartíma fyrir „{file}“ í spilunarskránni; engu var breytt.", "Found no display time for “{file}” in the playlist; nothing was changed."));
        }
    }
    for (old, new) in swaps {
        if old.media != new.media && !(old.media.is_empty() || new.media.is_empty()) {
            return Err(crate::tf!("„{}“ er {} en „{}“ er {}; veldu skrá af sömu tegund.", "“{}” is {} but “{}” is {}; choose a file of the same kind.", old.name, old.media, new.name, new.media));
        }
        let a = swap_file(&mut autoplay, old, new);
        let p = swap_file(&mut project, old, new);
        if a == 0 {
            return Err(crate::tf!("Fann „{}“ ekki í spilunarskrá kynningarinnar; engu var breytt.", "Couldn't find “{}” in the presentation's playlist; nothing was changed.", old.name));
        }
        let _ = p;
    }
    // New pictures go at the end of the loop (autoplay only; the project file keeps its states).
    for (c, secs) in adds {
        if c.media != "Image" {
            return Err(crate::tf!("Aðeins er hægt að bæta myndum við hér; „{}“ er {}.", "Only pictures can be added here; “{}” is {}.", c.name, c.media));
        }
        add_image_state(&mut autoplay, &c.name, *secs)?;
    }
    let mut files = e.get("files").and_then(|f| f.as_array()).cloned().unwrap_or_default();
    for (c, _) in adds {
        let known = files.iter().any(|f| same_id(f.get("id").unwrap_or(&Value::Null), &c.id));
        if !known {
            // The shape of getPresentationFileFromAssetItem.
            files.push(json!({
                "id": c.id.parse::<i64>().map(Value::from).unwrap_or(Value::from(c.id.clone())),
                "path": null, "type": "Media", "name": c.name, "size": c.size,
                "hash": if c.hash.is_empty() { Value::Null } else { Value::from(c.hash.clone()) },
                "creationDate": null, "lastModifiedDate": null, "mediaType": c.media,
            }));
        }
    }
    for f in files.iter_mut() {
        if let Some((_, new)) = swaps.iter().find(|(old, _)| same_id(f.get("id").unwrap_or(&Value::Null), &old.id)) {
            let old_id = f.get("id").cloned().unwrap_or(Value::Null);
            f["id"] = id_like(&old_id, &new.id);
            f["name"] = Value::from(new.name.clone());
            f["size"] = Value::from(new.size);
            f["hash"] = if new.hash.is_empty() { Value::Null } else { Value::from(new.hash.clone()) };
            f["path"] = Value::Null;
            f["creationDate"] = Value::Null;
            f["lastModifiedDate"] = Value::Null;
            if !new.media.is_empty() {
                f["mediaType"] = Value::from(new.media.clone());
            }
        }
    }
    publish(t, e, project, autoplay, files, None)
}

/// Publishes a presentation again with a changed project and autoplay file (both sent as new
/// files), its `files` list and, when given, a new `autorunPlugins` list.
fn publish(t: &Tokens, e: &Value, project: Value, autoplay: Value, files: Vec<Value>, autorun_plugins: Option<Value>) -> Result<(), String> {
    publish_as(t, e, project, autoplay, files, autorun_plugins, false)
}

/// `publish`, or (`new`) the same sent as a new presentation (POST, no id).
fn publish_as(t: &Tokens, e: &Value, project: Value, autoplay: Value, files: Vec<Value>, autorun_plugins: Option<Value>, new: bool) -> Result<(), String> {
    let name = s(e, "name");
    let id = s(e, "id");
    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let new_file = |n: String, body: Value| json!({ "type": "New", "name": n, "body": body, "transferEncoding": "none", "size": 0, "lastModifiedDate": now, "creationDate": null });
    let mut item = json!({
        "id": e.get("id").cloned().unwrap_or(Value::Null),
        "type": if s(e, "type").is_empty() { "Complete".to_string() } else { s(e, "type") },
        "status": "Published",
        "name": name,
        "lastModifiedDate": now,
        "autorun": e.get("autorun").cloned().unwrap_or(Value::Null),
        "deviceModel": e.get("deviceModel").cloned().unwrap_or(Value::Null),
        "screenSettings": e.get("screenSettings").cloned().unwrap_or(Value::Null),
        "projectFile": new_file(format!("{name}.bpfx"), project),
        "autoplayFile": new_file(format!("autoplay-{name}.json"), autoplay),
        "files": files,
    });
    if let Some(l) = e.get("language").filter(|x| !x.is_null()) {
        item["language"] = l.clone();
    }
    for k in ["thumbnailFile", "resourcesFile", "userDefinedEventsFile"] {
        let r = stored_ref(e.get(k));
        if !r.is_null() {
            item[k] = r;
        }
    }
    for k in ["autorunPlugins", "deviceWebPage"] {
        if let Some(x) = e.get(k).filter(|x| !x.is_null()) {
            item[k] = x.clone();
        }
    }
    if let Some(p) = autorun_plugins {
        item["autorunPlugins"] = p;
    }
    if new {
        item["id"] = Value::Null;
        return bsn::api(t, "POST", "Presentations/", Some(item)).map(|_| ());
    }
    bsn::api(t, "PUT", &format!("Presentations/{}/", bsn::encode(&id)), Some(item)).map(|_| ())
}

// ---------- keeping a screen turned 180° ----------

/// The video-mode plugin Skjástjórn adds to a presentation so a screen stays turned 180°
/// after the player restarts. The autorun (autoxml.brs newSign) sets every screen's
/// `transform` from the presentation's monitorOrientation (only normal / 90 / 270) each time
/// it starts, then hands the screen list to each `meta.videoModePlugins` function
/// (parseVideoModePlugin) — this one puts "180" back on a player whose registry section
/// "skjastjorn" says so, or whose screen was already turned 180°. Our own code.
pub const ROTATE_PLUGIN_FILE: &str = "skjastjorn_snuningur.brs";
pub const ROTATE_PLUGIN_NAME: &str = "skjastjorn_snuningur";
pub const ROTATE_FUNCTION: &str = "skjastjornSnuningur";
pub const ROTATE_REGISTRY_SECTION: &str = "skjastjorn";
pub const ROTATE_REGISTRY_KEY: &str = "transform";

const ROTATE_PLUGIN_SOURCE: &str = r#"' Skjastjorn: keeps this screen turned 180 degrees after the player restarts.
' Video mode plugin: gets the screen list the presentation set up and returns it with
' transform "180" when this player should be turned (registry skjastjorn/transform = "180",
' or, without that setting, when the screen was turned 180 before the presentation started).

Function skjastjornSnuningur(videoModeInputs as object, bsp as object) as dynamic
  if type(videoModeInputs) <> "roAssociativeArray" then return ""
  screenModes = videoModeInputs.screenModes
  if type(screenModes) <> "roArray" then return ""

  wanted$ = ""
  reg = CreateObject("roRegistrySection", "skjastjorn")
  if type(reg) = "roRegistrySection" then
    if reg.Exists("transform") then wanted$ = reg.Read("transform")
  end if

  if wanted$ = "" then
    vm = CreateObject("roVideoMode")
    if type(vm) = "roVideoMode" then
      current = vm.GetScreenModes()
      if type(current) = "roArray" then
        for each c in current
          if type(c) = "roAssociativeArray" then
            if type(c.transform) = "roString" or type(c.transform) = "String" then
              if c.transform = "180" then wanted$ = "180"
            end if
          end if
        next
      end if
    end if
  end if

  if wanted$ <> "180" then return ""

  for each screenMode in screenModes
    if type(screenMode) = "roAssociativeArray" then screenMode.transform = "180"
  next
  return screenModes
End Function
"#;

/// Whether a presentation already carries the rotation plugin.
fn has_rotation_plugin(entity: &Value, autoplay: &Value) -> bool {
    let in_files = entity.get("autorunPlugins").and_then(|p| p.as_array()).is_some_and(|a| a.iter().any(|f| s(f, "name") == ROTATE_PLUGIN_FILE));
    let in_meta = autoplay.pointer("/meta/videoModePlugins").and_then(|p| p.as_array()).is_some_and(|a| a.iter().any(|p| s(p, "functionName") == ROTATE_FUNCTION));
    in_files && in_meta
}

/// The plugin file in the content library (uploaded the first time it's needed).
fn rotation_plugin_content(t: &Tokens) -> Result<ContentItem, String> {
    let find = |t: &Tokens| content(t).map(|all| all.into_iter().find(|c| !c.is_folder && c.name == ROTATE_PLUGIN_FILE));
    if let Some(c) = find(t)? {
        return Ok(c);
    }
    let dir = std::env::temp_dir().join("skjastjorn-plugin");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(ROTATE_PLUGIN_FILE);
    std::fs::write(&path, ROTATE_PLUGIN_SOURCE).map_err(|e| e.to_string())?;
    upload(t, &path, "\\", None, &|_| {})?;
    find(t)?.ok_or_else(|| crate::i18n::t("Snúningsviðbótin fannst ekki í efnissafninu eftir upphleðslu.", "The turning plugin wasn't found in the content library after the upload.").to_string())
}

/// Makes sure the presentation keeps a turned screen turned: adds the video-mode plugin to its
/// `autorunPlugins` and its autoplay file's `meta.videoModePlugins`, and publishes it again.
/// Returns false when it already had it. The project file (bpfx) is sent back unchanged.
pub fn ensure_rotation_plugin(t: &Tokens, presentation_id: &str) -> Result<bool, String> {
    let entity = bsn::api(t, "GET", &format!("Presentations/{}/", bsn::encode(presentation_id)), None)?;
    let project = stored_json(entity.get("projectFile"), crate::i18n::t("verkefnisskrá (bpfx)", "project file (bpfx)"))?;
    let mut autoplay = stored_json(entity.get("autoplayFile"), crate::i18n::t("spilunarskrá (autoplay)", "playlist (autoplay)"))?;
    if has_rotation_plugin(&entity, &autoplay) {
        return Ok(false);
    }
    let plugin = rotation_plugin_content(t)?;
    // The autoplay file: meta.videoModePlugins [{ name, functionName }] (jsonParseVideoModePlugin).
    let meta = autoplay.get_mut("meta").and_then(|m| m.as_object_mut()).ok_or(crate::i18n::t("Spilunarskrá kynningarinnar er á óvæntu sniði.", "The presentation's playlist is in an unexpected format."))?;
    let list = meta.entry("videoModePlugins").or_insert_with(|| json!([]));
    if !list.is_array() {
        *list = json!([]);
    }
    let list = list.as_array_mut().expect("array");
    if !list.iter().any(|p| s(p, "functionName") == ROTATE_FUNCTION) {
        list.push(json!({ "name": ROTATE_PLUGIN_NAME, "functionName": ROTATE_FUNCTION }));
    }
    // The presentation's autorunPlugins (getPresentationFileFromAssetItem; BrightScript → "Stored").
    let mut plugins = entity.get("autorunPlugins").and_then(|p| p.as_array()).cloned().unwrap_or_default();
    if !plugins.iter().any(|f| s(f, "name") == ROTATE_PLUGIN_FILE) {
        plugins.push(json!({
            "id": plugin.id.parse::<i64>().map(Value::from).unwrap_or(Value::from(plugin.id.clone())),
            "path": null, "type": "Stored", "name": plugin.name, "size": plugin.size,
            "hash": if plugin.hash.is_empty() { Value::Null } else { Value::from(plugin.hash.clone()) },
            "creationDate": null, "lastModifiedDate": null,
        }));
    }
    let files = entity.get("files").and_then(|f| f.as_array()).cloned().unwrap_or_default();
    publish(t, &entity, project, autoplay, files, Some(Value::Array(plugins)))?;
    Ok(true)
}

// ---------- groups and schedules ----------

#[derive(Clone, Debug)]
pub struct Group {
    pub id: String,
    pub name: String,
    pub devices: u64,
    /// The group as BSN.cloud sent it; saved back whole with a new `schedule`
    /// (BsPlayerGroupObject.update → updateRegularGroup → PUT Groups/Regular/<id>/).
    pub entity: Value,
}

impl Group {
    pub fn schedule(&self) -> Vec<Value> {
        self.entity.get("schedule").and_then(|s| s.as_array()).cloned().unwrap_or_default()
    }
}

fn group_from(v: Value) -> Group {
    Group { id: s(&v, "id"), name: s(&v, "name"), devices: v.get("devicesCount").and_then(|x| x.as_u64()).unwrap_or(0), entity: v }
}

pub fn groups(t: &Tokens) -> Result<Vec<Group>, String> {
    let list = list_all(t, "Groups/Regular/")?;
    // List items may not carry the schedule; read each group whole.
    list.into_iter()
        .map(|g| {
            if g.get("schedule").is_some() {
                Ok(group_from(g))
            } else {
                bsn::api(t, "GET", &format!("Groups/Regular/{}/", bsn::encode(&s(&g, "id"))), None).map(group_from)
            }
        })
        .collect()
}

/// Saves a new schedule for a group: reads the group fresh, swaps `schedule`, PUTs it back.
pub fn save_schedule(t: &Tokens, group_id: &str, schedule: Vec<Value>) -> Result<Group, String> {
    let path = format!("Groups/Regular/{}/", bsn::encode(group_id));
    let mut entity = bsn::api(t, "GET", &path, None)?;
    entity["schedule"] = Value::Array(schedule);
    bsn::api(t, "PUT", &path, Some(entity))?;
    bsn::api(t, "GET", &path, None).map(group_from)
}

pub const DAY_NAMES: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

/// The original's daysOfWeek text for a bitmask (bit 0 = Sunday): 127 EveryDay, 62 EveryWeekday,
/// 65 EveryWeekend, 0 None, otherwise "Monday, Tuesday".
pub fn days_text(mask: u8) -> String {
    match mask {
        127 => "EveryDay".into(),
        62 => "EveryWeekday".into(),
        65 => "EveryWeekend".into(),
        0 => "None".into(),
        m => (0..7).filter(|i| m & (1 << i) != 0).map(|i| DAY_NAMES[i]).collect::<Vec<_>>().join(", "),
    }
}

/// The reverse, as getPresentationScheduleItemFromBsnScheduleItem reads it.
pub fn days_mask(text: &str) -> u8 {
    let parts: Vec<&str> = text.split(',').map(|p| p.trim()).collect();
    if parts.first() == Some(&"None") {
        return 0;
    }
    if parts.contains(&"EveryDay") {
        return 127;
    }
    if parts.contains(&"EveryWeekday") {
        return 62;
    }
    if parts.contains(&"EveryWeekend") {
        return 65;
    }
    parts.iter().filter_map(|p| DAY_NAMES.iter().position(|d| d == p)).fold(0, |m, i| m | (1 << i))
}

/// "1.00:00:00" is a whole day; otherwise "HH:MM:SS" (the original's duration format).
pub fn duration_text(minutes: u32) -> String {
    if minutes >= 1440 {
        "1.00:00:00".into()
    } else {
        format!("{:02}:{:02}:00", minutes / 60, minutes % 60)
    }
}

pub fn duration_minutes(text: &str) -> u32 {
    let parts: Vec<&str> = text.split(':').collect();
    let first = parts.first().copied().unwrap_or("0");
    let hours = if first == "1.00" { return 1440 } else { first.parse::<u32>().unwrap_or(0) };
    hours * 60 + parts.get(1).and_then(|m| m.parse::<u32>().ok()).unwrap_or(0)
}

/// One schedule entry in the BSN format (getBsnScheduleItemFromPresentationScheduleItem).
pub struct NewEntry {
    pub presentation_id: String,
    pub presentation_name: String,
    pub recurring: bool,
    pub days: u8,
    pub start_minutes: u32,
    pub duration_minutes: u32,
    /// The day it starts (or the single day), in local time.
    pub start_date: chrono::NaiveDate,
    /// The last day, or None for "goes forever".
    pub end_date: Option<chrono::NaiveDate>,
    pub interrupt: bool,
}

/// A local date and time as the original sends JavaScript dates: ISO 8601 in UTC.
fn local_iso(date: chrono::NaiveDate, minutes: u32, seconds: u32) -> String {
    use chrono::TimeZone;
    let t = chrono::NaiveTime::from_hms_opt(minutes / 60 % 24, minutes % 60, seconds).unwrap_or_default();
    let local = chrono::Local
        .from_local_datetime(&date.and_time(t))
        .earliest()
        .unwrap_or_else(|| chrono::Local.from_utc_datetime(&date.and_time(t)));
    local.with_timezone(&chrono::Utc).to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

pub fn entry_json(e: &NewEntry) -> Value {
    let start_time = format!("{:02}:{:02}:00", e.start_minutes / 60, e.start_minutes % 60);
    let event = local_iso(e.start_date, e.start_minutes, 0);
    let rec_start = local_iso(e.start_date, 0, 0);
    let rec_end = e.end_date.map(|d| local_iso(d, 23 * 60 + 59, 59));
    json!({
        "id": null,
        "presentationId": e.presentation_id.parse::<i64>().map(Value::from).unwrap_or(Value::from(e.presentation_id.clone())),
        "presentationName": e.presentation_name,
        "isRecurrent": e.recurring,
        "interruptScheduling": e.interrupt,
        "eventDate": if e.recurring { Value::Null } else { Value::from(event) },
        "startTime": start_time,
        "duration": duration_text(e.duration_minutes),
        "recurrenceStartDate": if e.recurring { Value::from(rec_start) } else { Value::Null },
        "recurrenceEndDate": match (rec_end, e.recurring) { (Some(d), true) => Value::from(d), _ => Value::Null },
        "daysOfWeek": days_text(if e.recurring { e.days } else { 0 }),
        "creationDate": null,
        "lastModifiedDate": null,
        "expirationDate": null,
    })
}

/// The local date an entry's ISO date field falls on.
fn entry_local_date(e: &Value, key: &str) -> Option<chrono::NaiveDate> {
    let s = e.get(key).and_then(|x| x.as_str())?;
    chrono::DateTime::parse_from_rfc3339(s)
        .map(|d| d.with_timezone(&chrono::Local).date_naive())
        .ok()
        .or_else(|| chrono::NaiveDate::parse_from_str(&s[..s.len().min(10)], "%Y-%m-%d").ok())
}

/// Moves an entry to start at `start` (minutes after midnight) and last `dur` minutes; a
/// one-off entry keeps its day.
pub fn retime_entry(e: &mut Value, start: u32, dur: u32) {
    let start = start.min(24 * 60 - 1);
    let dur = dur.clamp(1, 24 * 60);
    e["startTime"] = Value::from(format!("{:02}:{:02}:00", start / 60, start % 60));
    e["duration"] = Value::from(duration_text(dur));
    if !e.get("isRecurrent").and_then(|x| x.as_bool()).unwrap_or(false) {
        let day = entry_local_date(e, "eventDate").unwrap_or_else(|| chrono::Local::now().date_naive());
        e["eventDate"] = Value::from(local_iso(day, start, 0));
    }
}

/// Makes an entry play on these weekdays (bit 0 = Sunday), every week from its start day.
pub fn set_entry_days(e: &mut Value, mask: u8) {
    let was_recurring = e.get("isRecurrent").and_then(|x| x.as_bool()).unwrap_or(false);
    if !was_recurring {
        let day = entry_local_date(e, "eventDate").unwrap_or_else(|| chrono::Local::now().date_naive());
        e["recurrenceStartDate"] = Value::from(local_iso(day, 0, 0));
        e["recurrenceEndDate"] = Value::Null;
        e["eventDate"] = Value::Null;
    }
    e["isRecurrent"] = Value::from(true);
    e["daysOfWeek"] = Value::from(days_text(mask));
}

/// Puts another presentation in an entry.
pub fn set_entry_presentation(e: &mut Value, id: &str, name: &str) {
    e["presentationId"] = id.parse::<i64>().map(Value::from).unwrap_or(Value::from(id));
    e["presentationName"] = Value::from(name);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_walk_leaves_undo_copies_unless_asked() {
        let d = std::env::temp_dir().join(format!("bi-cache-{}", std::process::id()));
        std::fs::create_dir_all(d.join("eytt").join("1")).unwrap();
        std::fs::write(d.join("a.mp4"), b"12345").unwrap();
        std::fs::write(d.join("eytt").join("1").join("b.jpg"), b"123").unwrap();
        let count = |with_undo: bool| {
            let (mut n, mut b) = (0, 0);
            walk_cache(&d, with_undo, &mut |_, len| {
                n += 1;
                b += len;
            });
            (n, b)
        };
        assert_eq!(count(false), (1, 5));
        assert_eq!(count(true), (2, 8));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn entries_change_time_days_and_presentation() {
        let mut e = entry_json(&NewEntry {
            presentation_id: "5".into(),
            presentation_name: "Matseðill".into(),
            recurring: true,
            days: 127,
            start_minutes: 0,
            duration_minutes: 1440,
            start_date: chrono::NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(),
            end_date: None,
            interrupt: false,
        });
        retime_entry(&mut e, 18 * 60, 6 * 60);
        assert_eq!(e["startTime"], "18:00:00");
        assert_eq!(e["duration"], "06:00:00");
        set_entry_days(&mut e, 62);
        assert_eq!(e["daysOfWeek"], "EveryWeekday");
        set_entry_presentation(&mut e, "7", "Kvöld");
        assert_eq!(e["presentationId"], 7);
        assert_eq!(e["presentationName"], "Kvöld");
        retime_entry(&mut e, 0, 5000);
        assert_eq!(e["duration"], "1.00:00:00");
    }

    #[test]
    fn days_round_trip() {
        for m in [0u8, 127, 62, 65, 0b0000_0110, 0b0100_0001] {
            assert_eq!(days_mask(&days_text(m)), m);
        }
        assert_eq!(days_text(0b0000_0110), "Monday, Tuesday");
    }

    #[test]
    fn durations() {
        assert_eq!(duration_text(1440), "1.00:00:00");
        assert_eq!(duration_text(90), "01:30:00");
        assert_eq!(duration_minutes("1.00:00:00"), 1440);
        assert_eq!(duration_minutes("01:30:00"), 90);
    }

    #[test]
    fn swaps_a_file_in_documents() {
        let old = PresFile { url: String::new(), id: "11".into(), name: "a.jpg".into(), kind: "Media".into(), media: "Image".into(), size: 5, hash: "SHA1:aaaa".into() };
        let new = ContentItem {
            id: "22".into(),
            name: "b.jpg".into(),
            size: 9,
            media: "Image".into(),
            folder: "\\Myndir\\".into(),
            uploaded: String::new(),
            hash: "SHA1:bbbb".into(),
            is_folder: false,
            file_url: String::new(),
            thumb_url: String::new(),
        };
        let mut doc = json!({
            "assets": [{ "name": "a.jpg", "networkId": 11, "fileHash": "SHA1:aaaa", "fileSize": 5, "locator": "bsn-11" },
                       { "name": "a.jpg", "networkId": 99 }],
            "zones": [{ "imageItem": { "fileName": "a.jpg", "slideDelayInterval": 6 } }, "a.jpg"]
        });
        let n = swap_file(&mut doc, &old, &new);
        assert_eq!(n, 3);
        assert_eq!(doc["assets"][0]["networkId"], 22);
        assert_eq!(doc["assets"][0]["fileHash"], "SHA1:bbbb");
        assert_eq!(doc["assets"][0]["locator"], "bsn-22");
        assert_eq!(doc["assets"][1]["name"], "a.jpg", "another file with the same name is left alone");
        assert_eq!(doc["zones"][0]["imageItem"]["fileName"], "b.jpg");
        assert_eq!(doc["zones"][1], "b.jpg");
    }

    #[test]
    fn image_display_times() {
        let mut autoplay = json!({ "zones": [{ "playlist": {
            "states": [{ "name": "s1", "imageItem": { "fileName": "a.jpg" } }, { "name": "s2", "imageItem": { "fileName": "b.jpg" } }],
            "transitions": [
                { "sourceMediaState": "s1", "userEvent": { "name": "timeout", "data": { "interval": 8 } }, "targetMediaState": "s2" },
                { "sourceMediaState": "s2", "userEvent": { "name": "timeout", "data": { "interval": 5 } }, "targetMediaState": "s1" }
            ]}}]});
        let mut project = json!({ "mediaStates": { "m1": { "id": "m1", "name": "s1" } }, "events": { "e1": { "id": "e1", "mediaStateId": "m1", "type": "Timer", "data": { "interval": 8 } } } });
        let d = image_durations(&autoplay);
        assert_eq!(d["a.jpg"], 8);
        assert_eq!(d["b.jpg"], 5);
        assert_eq!(set_image_duration(&mut autoplay, &mut project, "a.jpg", 12), 1);
        assert_eq!(image_durations(&autoplay)["a.jpg"], 12);
        assert_eq!(project["events"]["e1"]["data"]["interval"], 12);
        assert_eq!(image_durations(&autoplay)["b.jpg"], 5);
    }

    #[test]
    fn adds_a_picture_at_the_end() {
        let mut autoplay = json!({ "zones": [{ "playlist": {
            "initialMediaStateName": "s1",
            "states": [{ "name": "s1", "imageItem": { "fileName": "a.jpg", "transitionEffect": {} } },
                       { "name": "s2", "imageItem": { "fileName": "b.jpg", "transitionEffect": {} } }],
            "transitions": [
                { "sourceMediaState": "s1", "userEvent": { "name": "timeout", "data": { "interval": 8 } }, "targetMediaState": "s2", "commands": [] },
                { "sourceMediaState": "s2", "userEvent": { "name": "timeout", "data": { "interval": 5 } }, "targetMediaState": "s1", "commands": [] }
            ]}}]});
        add_image_state(&mut autoplay, "c.jpg", 7).unwrap();
        let seq = play_sequence(&autoplay);
        let names: Vec<&str> = seq.iter().map(|i| i.file.as_str()).collect();
        assert_eq!(names, ["a.jpg", "b.jpg", "c.jpg"]);
        assert_eq!(seq[2].secs, Some(7));
        assert_eq!(seq[1].secs, Some(5), "b keeps its own time");
    }

    #[test]
    fn timeline_reorders_removes_adds_and_times() {
        let mut autoplay = json!({ "zones": [{ "playlist": {
            "initialMediaStateName": "s1",
            "states": [{ "name": "s1", "imageItem": { "fileName": "a.jpg" } },
                       { "name": "s2", "imageItem": { "fileName": "b.jpg" } },
                       { "name": "s3", "videoItem": { "fileName": "c.mp4" } }],
            "transitions": [
                { "sourceMediaState": "s1", "userEvent": { "name": "timeout", "data": { "interval": 8 } }, "targetMediaState": "s2" },
                { "sourceMediaState": "s2", "userEvent": { "name": "timeout", "data": { "interval": 5 } }, "targetMediaState": "s3" },
                { "sourceMediaState": "s3", "userEvent": { "name": "mediaEnd" }, "targetMediaState": "s1" }
            ]}}]});
        let mut project = json!({});
        let item = |id: &str, name: &str, media: &str| ContentItem {
            id: id.into(), name: name.into(), size: 10, media: media.into(), folder: "\\".into(), uploaded: String::new(),
            hash: String::new(), is_folder: false, file_url: String::new(), thumb_url: String::new(),
        };
        let mut files = vec![
            json!({ "id": 1, "type": "Media", "name": "a.jpg" }),
            json!({ "id": 2, "type": "Media", "name": "b.jpg" }),
            json!({ "id": 3, "type": "Media", "name": "c.mp4" }),
            json!({ "id": 9, "type": "Stored", "name": "autoplugins.brs" }),
        ];
        // c.mp4 first, then a.jpg for 12 s, then a new d.jpg for 4 s; b.jpg is taken out.
        let slides = vec![
            SlideSpec { state: Some("s3".into()), file: item("3", "c.mp4", "Video"), secs: None },
            SlideSpec { state: Some("s1".into()), file: item("1", "a.jpg", "Image"), secs: Some(12) },
            SlideSpec { state: None, file: item("4", "d.jpg", "Image"), secs: Some(4) },
        ];
        let notes = apply_timeline(&mut autoplay, &mut project, &mut files, &[], &slides).unwrap();
        let seq = play_sequence(&autoplay);
        let names: Vec<&str> = seq.iter().map(|i| i.file.as_str()).collect();
        assert_eq!(names, ["c.mp4", "a.jpg", "d.jpg"]);
        assert_eq!(seq[1].secs, Some(12));
        assert_eq!(seq[2].secs, Some(4));
        assert!(notes.iter().any(|n| n == "− b.jpg"));
        let fnames: Vec<String> = files.iter().map(|f| s(f, "name")).collect();
        assert!(fnames.contains(&"d.jpg".to_string()) && !fnames.contains(&"b.jpg".to_string()) && fnames.contains(&"autoplugins.brs".to_string()));
        // Swapping the file of an item keeps its place and time.
        let slides = vec![SlideSpec { state: Some("s1".into()), file: item("5", "e.jpg", "Image"), secs: Some(12) }, slides[0].clone()];
        apply_timeline(&mut autoplay, &mut project, &mut files, &[], &slides).unwrap();
        let names: Vec<String> = play_sequence(&autoplay).iter().map(|i| i.file.clone()).collect();
        assert_eq!(names, ["e.jpg", "c.mp4"]);
        // A picture can't take a video's place.
        let bad = vec![SlideSpec { state: Some("s3".into()), file: item("6", "f.jpg", "Image"), secs: Some(3) }];
        assert!(apply_timeline(&mut autoplay, &mut project, &mut files, &[], &bad).is_err());
    }

    #[test]
    fn playback_order() {
        let autoplay = json!({ "zones": [{ "playlist": {
            "initialMediaStateName": "s2",
            "states": [{ "name": "s1", "imageItem": { "fileName": "a.jpg" } },
                       { "name": "s2", "imageItem": { "fileName": "b.jpg" } },
                       { "name": "s3", "videoItem": { "fileName": "c.mp4" } }],
            "transitions": [
                { "sourceMediaState": "s2", "userEvent": { "name": "timeout", "data": { "interval": 4 } }, "targetMediaState": "s3" },
                { "sourceMediaState": "s3", "userEvent": { "name": "mediaEnd" }, "targetMediaState": "s1" },
                { "sourceMediaState": "s1", "userEvent": { "name": "timeout", "data": { "interval": 6 } }, "targetMediaState": "s2" }
            ]}}]});
        let seq = play_sequence(&autoplay);
        let names: Vec<&str> = seq.iter().map(|i| i.file.as_str()).collect();
        assert_eq!(names, ["b.jpg", "c.mp4", "a.jpg"]);
        assert_eq!(seq[0].secs, Some(4));
        assert_eq!(seq[1].secs, None);
        assert_eq!(seq[1].kind, "Video");
    }

    #[test]
    fn paths() {
        assert_eq!(norm_path(""), "\\");
        assert_eq!(norm_path("\\Myndir"), "\\Myndir\\");
        assert_eq!(norm_path("/A/B/"), "\\A\\B\\");
    }

    #[test]
    fn rotation_plugin_is_recognised() {
        let entity = json!({ "autorunPlugins": [{ "name": ROTATE_PLUGIN_FILE }] });
        let without = json!({ "meta": { "videoModePlugins": [] } });
        let with = json!({ "meta": { "videoModePlugins": [{ "name": ROTATE_PLUGIN_NAME, "functionName": ROTATE_FUNCTION }] } });
        assert!(!has_rotation_plugin(&entity, &without));
        assert!(has_rotation_plugin(&entity, &with));
        assert!(!has_rotation_plugin(&json!({}), &with));
        // The plugin defines the function the autoplay file names, and returns the list.
        assert!(ROTATE_PLUGIN_SOURCE.contains(&format!("Function {ROTATE_FUNCTION}(videoModeInputs as object, bsp as object)")));
        assert!(ROTATE_PLUGIN_SOURCE.contains("End Function"));
        assert!(ROTATE_PLUGIN_SOURCE.contains("CreateObject(\"roRegistrySection\", \"skjastjorn\")"));
    }

    #[test]
    fn media_types() {
        assert_eq!(media_type("a.JPG"), "Image");
        assert_eq!(media_type("b.mp4"), "Video");
        assert_eq!(media_type("c.xyz"), "Auto");
    }
}

// ---------- new and deleted screen groups and presentations ----------

/// Creates a screen group (POST Groups/Regular/). First with only its name; if BSN.cloud wants
/// more, with the shape of an existing group (its settings, no screens and an empty schedule).
pub fn create_group(t: &Tokens, name: &str) -> Result<Group, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(crate::i18n::t("Hópurinn þarf nafn.", "The group needs a name.").into());
    }
    let first = bsn::api(t, "POST", "Groups/Regular/", Some(json!({ "name": name, "description": "" })));
    let made = match first {
        Ok(v) => v,
        Err(e) => {
            // a template: an existing group without what makes it that group
            let list = list_all(t, "Groups/Regular/").map_err(|_| e.clone())?;
            let Some(id) = list.first().map(|g| s(g, "id")) else { return Err(e) };
            let mut body = bsn::api(t, "GET", &format!("Groups/Regular/{}/", bsn::encode(&id)), None).map_err(|_| e.clone())?;
            if let Some(o) = body.as_object_mut() {
                for k in ["id", "creationDate", "lastModifiedDate", "devicesCount", "lastModifiedBy", "creator"] {
                    o.remove(k);
                }
                o.insert("name".into(), Value::from(name));
                o.insert("description".into(), Value::from(""));
                o.insert("schedule".into(), Value::Array(Vec::new()));
            }
            bsn::api(t, "POST", "Groups/Regular/", Some(body))?
        }
    };
    // the answer is the new group (or empty): read it whole by its name when needed
    if !s(&made, "id").is_empty() {
        return Ok(group_from(made));
    }
    groups(t)?.into_iter().find(|g| g.name == name).ok_or_else(|| crate::i18n::t("BSN.cloud bjó hópinn til en hann fannst ekki á eftir.", "BSN.cloud made the group but it couldn't be found afterwards.").to_string())
}

/// Deletes a screen group (DELETE Groups/Regular/<id>/). BSN.cloud refuses a group that still
/// has screens: they are moved to another group first.
pub fn delete_group(t: &Tokens, id: &str) -> Result<(), String> {
    bsn::api(t, "DELETE", &format!("Groups/Regular/{}/", bsn::encode(id)), None).map(|_| ())
}

/// Deletes a presentation (DELETE Presentations/<id>/). Its files stay in the content library.
pub fn delete_presentation(t: &Tokens, id: &str) -> Result<(), String> {
    bsn::api(t, "DELETE", &format!("Presentations/{}/", bsn::encode(id)), None).map(|_| ())
}

/// A new presentation as a copy of an existing one with another name: the same files, project and
/// autoplay file (POST Presentations/ the way publishing sends a presentation, without an id).
pub fn copy_presentation(t: &Tokens, from_id: &str, new_name: &str) -> Result<(), String> {
    let new_name = new_name.trim();
    if new_name.is_empty() {
        return Err(crate::i18n::t("Kynningin þarf nafn.", "The presentation needs a name.").into());
    }
    let e = bsn::api(t, "GET", &format!("Presentations/{}/", bsn::encode(from_id)), None)?;
    let project = stored_json(e.get("projectFile"), crate::i18n::t("verkefnisskrá (bpfx)", "project file (bpfx)"))?;
    let autoplay = stored_json(e.get("autoplayFile"), crate::i18n::t("spilunarskrá (autoplay)", "playlist (autoplay)"))?;
    let files = e.get("files").and_then(|f| f.as_array()).cloned().unwrap_or_default();
    let mut copy = e.clone();
    if let Some(o) = copy.as_object_mut() {
        o.insert("id".into(), Value::Null);
        o.insert("name".into(), Value::from(new_name));
    }
    publish_as(t, &copy, project, autoplay, files, None, true)
}

// ---------- renaming ----------

/// Renames a screen group (GET, new name, PUT Groups/Regular/<id>/).
pub fn rename_group(t: &Tokens, id: &str, new_name: &str) -> Result<(), String> {
    let new_name = new_name.trim();
    if new_name.is_empty() {
        return Err(crate::i18n::t("Hópurinn þarf nafn.", "The group needs a name.").into());
    }
    let path = format!("Groups/Regular/{}/", bsn::encode(id));
    let mut entity = bsn::api(t, "GET", &path, None)?;
    entity["name"] = Value::from(new_name);
    bsn::api(t, "PUT", &path, Some(entity)).map(|_| ())
}

/// Renames a presentation: published again under the new name (the same files, project and
/// autoplay file), and the screen groups' schedules that play it show the new name too (they
/// point at it by id, so nothing stops playing).
pub fn rename_presentation(t: &Tokens, id: &str, new_name: &str) -> Result<(), String> {
    let new_name = new_name.trim();
    if new_name.is_empty() {
        return Err(crate::i18n::t("Kynningin þarf nafn.", "The presentation needs a name.").into());
    }
    let mut e = bsn::api(t, "GET", &format!("Presentations/{}/", bsn::encode(id)), None)?;
    let project = stored_json(e.get("projectFile"), crate::i18n::t("verkefnisskrá (bpfx)", "project file (bpfx)"))?;
    let autoplay = stored_json(e.get("autoplayFile"), crate::i18n::t("spilunarskrá (autoplay)", "playlist (autoplay)"))?;
    let files = e.get("files").and_then(|f| f.as_array()).cloned().unwrap_or_default();
    e["name"] = Value::from(new_name);
    publish_as(t, &e, project, autoplay, files, None, false)?;
    // the schedules that play it: the new name beside the same id
    for g in groups(t)? {
        let mut sched = g.schedule();
        let mut changed = false;
        for entry in sched.iter_mut() {
            if entry.get("presentationId").map(|v| same_id(v, id)).unwrap_or(false) {
                entry["presentationName"] = Value::from(new_name);
                changed = true;
            }
        }
        if changed {
            save_schedule(t, &g.id, sched)?;
        }
    }
    Ok(())
}

/// Renames a file in the content library and keeps every presentation that shows it working:
/// the file is renamed in BSN.cloud (PUT Content/<id>/ with the new name), then each presentation
/// that uses it is published again with the new name in its playlist (the same file id).
pub fn rename_content(t: &Tokens, item: &ContentItem, new_name: &str, users: &[String]) -> Result<usize, String> {
    let new_name = new_name.trim();
    if new_name.is_empty() || new_name.contains(['\\', '/']) {
        return Err(crate::i18n::t("Ógilt skráarheiti", "Invalid file name").into());
    }
    let path = format!("Content/{}/", bsn::encode(&item.id));
    let mut entity = bsn::api(t, "GET", &path, None)?;
    for k in ["fileName", "name"] {
        if entity.get(k).is_some() {
            entity[k] = Value::from(new_name);
        }
    }
    if let Some(vp) = entity.get("virtualPath").and_then(|v| v.as_str()).map(String::from) {
        // the folder stays, the last part is the new name
        let folder = vp.rfind('\\').map(|i| &vp[..=i]).unwrap_or("\\").to_string();
        entity["virtualPath"] = Value::from(format!("{folder}{new_name}"));
    }
    bsn::api(t, "PUT", &path, Some(entity))?;
    let mut renamed = item.clone();
    renamed.name = new_name.to_string();
    let mut n = 0;
    for pid in users {
        let detail = presentation_detail(t, pid)?;
        let Some(old) = detail.files.iter().find(|f| f.id == item.id).cloned() else { continue };
        replace_files(t, &detail, &[(old, renamed.clone())], &[], &[])?;
        n += 1;
    }
    Ok(n)
}

/// Which presentations use each file of the content library: file id → (presentation id, name).
pub fn content_usage(t: &Tokens) -> Result<std::collections::HashMap<String, Vec<(String, String)>>, String> {
    let mut map: std::collections::HashMap<String, Vec<(String, String)>> = std::collections::HashMap::new();
    for p in presentations(t)? {
        let Ok(d) = presentation_detail(t, &p.id) else { continue };
        for f in &d.files {
            map.entry(f.id.clone()).or_default().push((p.id.clone(), p.name.clone()));
        }
    }
    Ok(map)
}

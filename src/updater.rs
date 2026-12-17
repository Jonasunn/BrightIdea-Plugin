//! "Leita að uppfærslum": asks GitHub for the newest BrightIdea release, downloads the
//! installer for this computer and runs it.
//!
//! The source code is in a private repository; the finished installers are published as
//! releases of the public repository `UPDATES_REPO` (only installers, no code), so the program
//! can read them without signing in to GitHub. Windows gets `BrightIdea-Setup-<v>.exe`
//! (Inno Setup, installs for the current user, so it needs no administrator), which is run
//! silently and opens BrightIdea again when it's done. A Mac gets `BrightIdea-mac.zip`: the
//! new BrightIdea.app takes the old one's place once the program has closed, and opens.

use serde_json::Value;
use std::io::Read;
use std::path::PathBuf;
use std::time::Duration;

/// Where the finished installers are published.
pub const UPDATES_REPO: &str = "Jonasunn/BrightIdea-updates";
/// This program's version.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Debug)]
pub struct Release {
    pub version: String,
    pub notes: String,
    pub asset_name: String,
    pub asset_url: String,
    pub size: u64,
}

/// "1.2.10" → [1, 2, 10] (a leading "v" and anything after "-" are ignored).
fn parts(v: &str) -> Vec<u64> {
    v.trim().trim_start_matches(['v', 'V']).split(['-', '+']).next().unwrap_or("").split('.').map(|p| p.parse().unwrap_or(0)).collect()
}

/// Whether `other` is a newer version than `mine`.
pub fn is_newer(other: &str, mine: &str) -> bool {
    let (a, b) = (parts(other), parts(mine));
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (a.get(i).copied().unwrap_or(0), b.get(i).copied().unwrap_or(0));
        if x != y {
            return x > y;
        }
    }
    false
}

/// The installer that fits this computer, from a release's asset names.
fn pick_asset(names: &[String]) -> Option<usize> {
    if cfg!(windows) {
        names.iter().position(|n| n.to_lowercase().ends_with(".exe") && n.to_lowercase().contains("setup"))
    } else if cfg!(target_os = "macos") {
        names.iter().position(|n| n.to_lowercase().ends_with("-mac.zip"))
    } else {
        None
    }
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(15)).timeout_read(Duration::from_secs(120)).build()
}

/// The newest release, when it's newer than this program (None: this is the newest).
pub fn check() -> Result<Option<Release>, String> {
    let url = format!("https://api.github.com/repos/{UPDATES_REPO}/releases/latest");
    let resp = agent()
        .get(&url)
        .set("Accept", "application/vnd.github+json")
        .set("User-Agent", &format!("BrightIdea/{VERSION}"))
        .call();
    let text = match resp {
        Ok(r) => r.into_string().map_err(|e| e.to_string())?,
        Err(ureq::Error::Status(404, _)) => return Err("Engin útgáfa hefur verið gefin út enn.".into()),
        Err(ureq::Error::Status(403, _)) => return Err("GitHub leyfir ekki fleiri fyrirspurnir í bili. Reyndu aftur eftir smástund.".into()),
        Err(ureq::Error::Status(code, _)) => return Err(format!("GitHub svaraði með villu ({code}).")),
        Err(_) => return Err("Næ ekki sambandi við GitHub. Athugaðu nettenginguna.".into()),
    };
    let v: Value = serde_json::from_str(&text).map_err(|_| "Óvænt svar frá GitHub.".to_string())?;
    let tag = v.get("tag_name").and_then(|t| t.as_str()).unwrap_or("").to_string();
    if !is_newer(&tag, VERSION) {
        return Ok(None);
    }
    let assets = v.get("assets").and_then(|a| a.as_array()).cloned().unwrap_or_default();
    let names: Vec<String> = assets.iter().map(|a| a.get("name").and_then(|n| n.as_str()).unwrap_or("").to_string()).collect();
    let i = pick_asset(&names).ok_or_else(|| format!("Útgáfa {} er komin en hún hefur ekkert uppsetningarforrit fyrir þessa tölvu.", tag.trim_start_matches('v')))?;
    Ok(Some(Release {
        version: tag.trim_start_matches(['v', 'V']).to_string(),
        notes: v.get("body").and_then(|b| b.as_str()).unwrap_or("").trim().to_string(),
        asset_name: names[i].clone(),
        asset_url: assets[i].get("browser_download_url").and_then(|u| u.as_str()).unwrap_or("").to_string(),
        size: assets[i].get("size").and_then(|s| s.as_u64()).unwrap_or(0),
    }))
}

/// Downloads the release's installer into a temporary folder; `progress` gets 0..1.
pub fn download(rel: &Release, progress: &dyn Fn(f32)) -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join(format!("BrightIdea-{}", rel.version));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(&rel.asset_name);
    let resp = agent().get(&rel.asset_url).set("User-Agent", &format!("BrightIdea/{VERSION}")).call().map_err(|_| "Gat ekki sótt uppfærsluna.".to_string())?;
    let total = resp.header("Content-Length").and_then(|v| v.parse::<u64>().ok()).unwrap_or(rel.size).max(1);
    let part = path.with_extension("part");
    let mut out = std::fs::File::create(&part).map_err(|e| e.to_string())?;
    let mut reader = resp.into_reader();
    let mut buf = vec![0u8; 256 * 1024];
    let mut done = 0u64;
    loop {
        let n = reader.read(&mut buf).map_err(|e| format!("Niðurhalið rofnaði: {e}"))?;
        if n == 0 {
            break;
        }
        std::io::Write::write_all(&mut out, &buf[..n]).map_err(|e| e.to_string())?;
        done += n as u64;
        progress((done as f32 / total as f32).min(1.0));
    }
    drop(out);
    if rel.size > 0 && done != rel.size {
        return Err("Uppfærslan kom ekki öll; reyndu aftur.".into());
    }
    let _ = std::fs::remove_file(&path);
    std::fs::rename(&part, &path).map_err(|e| e.to_string())?;
    Ok(path)
}

/// Starts the installer; the program should close right after this so it can be replaced.
pub fn install(path: &std::path::Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Inno Setup: shows only its progress, closes BrightIdea if it's still open, and
        // opens it again afterwards (the installer's postinstall entry).
        std::process::Command::new(path)
            .args(["/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/CLOSEAPPLICATIONS", "/SP-"])
            .creation_flags(0x0000_0008) // DETACHED_PROCESS
            .spawn()
            .map_err(|e| format!("Gat ekki ræst uppsetninguna: {e}"))?;
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        // .../BrightIdea.app/Contents/MacOS/brightidea → .../BrightIdea.app
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let bundle = exe.ancestors().nth(3).map(|p| p.to_path_buf()).filter(|p| p.extension().is_some_and(|e| e == "app")).ok_or("BrightIdea keyrir ekki úr BrightIdea.app, svo ekki er hægt að uppfæra það hér.")?;
        let work = path.parent().map(|p| p.join("nytt")).ok_or("Ógild slóð")?;
        let script = format!(
            "#!/bin/sh\nwhile kill -0 {pid} 2>/dev/null; do sleep 0.5; done\nrm -rf '{work}'\nmkdir -p '{work}'\n/usr/bin/ditto -x -k '{zip}' '{work}' || exit 1\nNEW=$(ls -d '{work}'/*.app | head -n 1)\n[ -d \"$NEW\" ] || exit 1\nrm -rf '{bundle}'\n/usr/bin/ditto \"$NEW\" '{bundle}'\n/usr/bin/xattr -dr com.apple.quarantine '{bundle}' 2>/dev/null\n/usr/bin/open '{bundle}'\n",
            pid = std::process::id(),
            work = work.display(),
            zip = path.display(),
            bundle = bundle.display(),
        );
        let sh = path.with_extension("sh");
        std::fs::write(&sh, script).map_err(|e| e.to_string())?;
        std::process::Command::new("/bin/sh").arg(&sh).spawn().map_err(|e| format!("Gat ekki ræst uppfærsluna: {e}"))?;
        Ok(())
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = path;
        Err("Sjálfvirk uppfærsla er aðeins til á Windows og Mac.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_versions() {
        assert!(is_newer("v1.0.1", "1.0.0"));
        assert!(is_newer("1.10.0", "1.9.9"));
        assert!(!is_newer("v1.0.0", "1.0.0"));
        assert!(!is_newer("0.9.0", "1.0.0"));
        assert!(is_newer("2", "1.9"));
    }

    #[test]
    fn picks_this_computers_installer() {
        let names: Vec<String> = ["BrightIdea-1.0.1-mac.dmg", "BrightIdea-mac.zip", "BrightIdea-Setup-1.0.1.exe"].iter().map(|s| s.to_string()).collect();
        let i = pick_asset(&names);
        if cfg!(windows) {
            assert_eq!(i, Some(2));
        } else if cfg!(target_os = "macos") {
            assert_eq!(i, Some(1));
        }
    }
}

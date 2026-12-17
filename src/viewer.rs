//! The preview window: its own window (so it can be dragged anywhere, also off the main window)
//! showing a page with pictures and videos that were first saved in the local cache.
//! Runs as a separate process: `skjastjorn --viewer <page.html> <title>`.

use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoop};
use tao::window::WindowBuilder;
use wry::{WebContext, WebViewBuilder};

/// `file:///C:/...` for a local path (spaces and non-ASCII letters percent-encoded).
pub fn file_url(path: &std::path::Path) -> String {
    let s = path.to_string_lossy().replace('\\', "/");
    let mut out = String::from("file:///");
    for b in s.trim_start_matches('/').bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' | b':' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub fn run(page: &str, title: &str) -> ! {
    let event_loop = EventLoop::new();
    let window = match WindowBuilder::new()
        .with_title(format!("Forskoðun – {title}"))
        .with_inner_size(LogicalSize::new(1100.0, 720.0))
        .build(&event_loop)
    {
        Ok(w) => w,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    };
    let data_dir = crate::data_dir(true).join("forskodun-vafri");
    let mut context = WebContext::new(Some(data_dir));
    let url = file_url(std::path::Path::new(page));
    let webview = match WebViewBuilder::new_with_web_context(&mut context).with_url(&url).with_autoplay(true).build(&window) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    };
    event_loop.run(move |event, _, control_flow| {
        let _keep = &webview;
        *control_flow = ControlFlow::Wait;
        if let Event::WindowEvent { event: WindowEvent::CloseRequested, .. } = event {
            std::process::exit(0);
        }
    });
}

/// One thing to show: a cached file, its kind ("Image"/"Video"/"Audio") and seconds (images).
pub struct PageItem {
    pub name: String,
    pub file_name: String,
    pub kind: String,
    pub secs: Option<u32>,
}

/// The page: a dark stage, the picture or video fitted in it, and a bar with
/// previous / pause / next for presentations. Images move on after their time; videos play to
/// the end (with sound and controls) and then move on, as on the player (mediaEnd).
pub fn page_html(title: &str, items: &[PageItem]) -> String {
    let list: Vec<serde_json::Value> = items
        .iter()
        .map(|i| serde_json::json!({ "name": i.name, "src": i.file_name, "kind": i.kind, "secs": i.secs }))
        .collect();
    let data = serde_json::to_string(&list).unwrap_or_else(|_| "[]".into()).replace("</", "<\\/");
    let title = title.replace('<', "&lt;");
    format!(
        r#"<!doctype html><html lang="is"><head><meta charset="utf-8"><title>{title}</title><style>
html,body{{margin:0;height:100%;background:#000;color:#dfe4ee;font-family:"Segoe UI",sans-serif;overflow:hidden;user-select:none}}
#stage{{position:absolute;inset:0 0 58px 0;display:flex;align-items:center;justify-content:center}}
#stage img,#stage video{{max-width:100%;max-height:100%;object-fit:contain;display:block}}
#prog{{position:absolute;left:0;bottom:58px;height:3px;background:#4c8dff;width:0}}
#bar{{position:absolute;left:0;right:0;bottom:0;height:58px;background:#121826;display:flex;align-items:center;gap:8px;padding:0 14px;box-sizing:border-box}}
button{{background:#263044;color:#fff;border:1px solid #3a4660;border-radius:6px;padding:7px 14px;font-size:15px;cursor:pointer}}
button:hover{{background:#31405c}}
#info{{flex:1;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;font-size:14px}}
#msg{{color:#9aa6bd;font-size:16px}}
</style></head><body>
<div id="stage"><span id="msg">Hleð…</span></div><div id="prog"></div>
<div id="bar"><button id="prev" title="Fyrri">&#9198;</button><button id="play" title="Hlé">&#9208;</button><button id="next" title="Næsta">&#9197;</button><span id="info"></span></div>
<script>
const items = {data};
let i = 0, paused = false, timer = null, started = 0, dur = 0, raf = null;
const stage = document.getElementById('stage'), info = document.getElementById('info'), prog = document.getElementById('prog');
const single = items.length < 2;
if (single) {{ document.getElementById('prev').style.display='none'; document.getElementById('next').style.display='none'; document.getElementById('play').style.display='none'; }}
function clear() {{ if (timer) clearTimeout(timer); timer = null; if (raf) cancelAnimationFrame(raf); raf = null; prog.style.width = '0'; }}
function tick() {{ if (!paused && dur > 0) {{ const f = Math.min(1, (Date.now() - started) / dur); prog.style.width = (f * 100) + '%'; }} raf = requestAnimationFrame(tick); }}
function show(k) {{
  clear(); if (!items.length) {{ stage.innerHTML = '<span id="msg">Ekkert til að sýna</span>'; return; }}
  i = (k + items.length) % items.length; const it = items[i]; stage.innerHTML = '';
  const src = encodeURIComponent(it.src);
  info.textContent = (single ? '' : (i + 1) + ' / ' + items.length + '   ·   ') + it.name + (it.kind === 'Image' && it.secs && !single ? '   ·   ' + it.secs + ' sek' : '');
  if (it.kind === 'Video' || it.kind === 'Audio') {{
    const v = document.createElement(it.kind === 'Audio' ? 'audio' : 'video'); v.src = src; v.controls = true; v.autoplay = true; v.loop = single;
    v.onended = () => {{ if (!single && !paused) show(i + 1); }};
    v.ontimeupdate = () => {{ if (v.duration) prog.style.width = (100 * v.currentTime / v.duration) + '%'; }};
    v.onerror = () => {{ stage.innerHTML = '<span id="msg">Þetta myndbandssnið spilast ekki í forskoðun: ' + it.name + '</span>'; if (!single) timer = setTimeout(() => show(i + 1), 4000); }};
    stage.appendChild(v); dur = 0;
  }} else {{
    const img = document.createElement('img'); img.src = src; stage.appendChild(img);
    dur = single ? 0 : (it.secs || 10) * 1000; started = Date.now();
    if (!single && !paused) timer = setTimeout(() => show(i + 1), dur);
    tick();
  }}
}}
document.getElementById('prev').onclick = () => show(i - 1);
document.getElementById('next').onclick = () => show(i + 1);
document.getElementById('play').onclick = (e) => {{
  paused = !paused; e.target.innerHTML = paused ? '&#9654;' : '&#9208;';
  const v = stage.querySelector('video,audio'); if (v) {{ paused ? v.pause() : v.play(); }} else if (!paused) show(i);
  else clear();
}};
document.addEventListener('keydown', (e) => {{ if (e.key === 'ArrowRight') show(i + 1); if (e.key === 'ArrowLeft') show(i - 1); if (e.key === ' ') document.getElementById('play').click(); }});
show(0);
</script></body></html>"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_urls_are_encoded() {
        let u = file_url(std::path::Path::new(r"C:\Users\Jón\cache\a b.html"));
        assert_eq!(u, "file:///C:/Users/J%C3%B3n/cache/a%20b.html");
    }

    /// Writes a two-picture page into %TEMP%\skj-viewer-test (run with `--ignored`; for a look).
    #[test]
    #[ignore]
    fn write_test_page() {
        let dir = std::env::temp_dir().join("skj-viewer-test");
        let items = [
            PageItem { name: "mynd a.png".into(), file_name: "mynd a.png".into(), kind: "Image".into(), secs: Some(3) },
            PageItem { name: "mynd b.png".into(), file_name: "mynd b.png".into(), kind: "Image".into(), secs: Some(3) },
        ];
        std::fs::write(dir.join("page.html"), page_html("Prufa", &items)).unwrap();
    }

    #[test]
    fn page_lists_items() {
        let p = page_html("x", &[PageItem { name: "a.jpg".into(), file_name: "k_a.jpg".into(), kind: "Image".into(), secs: Some(8) }]);
        assert!(p.contains("\"src\":\"k_a.jpg\""));
        assert!(p.contains("\"secs\":8"));
    }
}

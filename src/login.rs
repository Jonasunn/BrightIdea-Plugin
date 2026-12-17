//! The sign-in window: shows BrightSign's own sign-in page in a small browser
//! window and catches the `bacon://sso?...` address the page sends back when the
//! person has signed in. Runs as a separate process (`--bsn-login <url>`) and
//! prints `REDIRECT <address>` on its output, so the main window stays responsive.

use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoop};
use tao::window::WindowBuilder;
use wry::{WebContext, WebViewBuilder};

pub fn run(url: &str) -> ! {
    let event_loop = EventLoop::new();
    let window = match WindowBuilder::new()
        .with_title("Skrá inn á BrightSign aðganginn")
        .with_inner_size(LogicalSize::new(560.0, 760.0))
        .build(&event_loop)
    {
        Ok(w) => w,
        Err(e) => {
            println!("ERROR {e}");
            std::process::exit(2);
        }
    };

    let data_dir = crate::data_dir(true).join("innskraning");
    let mut context = WebContext::new(Some(data_dir));

    let webview = WebViewBuilder::new_with_web_context(&mut context)
        .with_url(url)
        .with_navigation_handler(|target: String| {
            if target.starts_with("bacon:") {
                println!("REDIRECT {target}");
                std::process::exit(0);
            }
            true
        })
        .build(&window);
    let webview = match webview {
        Ok(w) => w,
        Err(e) => {
            println!("ERROR {e}");
            std::process::exit(2);
        }
    };

    event_loop.run(move |event, _, control_flow| {
        let _keep = &webview;
        *control_flow = ControlFlow::Wait;
        if let Event::WindowEvent { event: WindowEvent::CloseRequested, .. } = event {
            println!("CANCELLED");
            std::process::exit(1);
        }
    });
}

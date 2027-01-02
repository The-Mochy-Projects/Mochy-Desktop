use super::Message;
use std::time::Duration;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy};
use winit::platform::pump_events::{EventLoopExtPumpEvents, PumpStatus};
use winit::window::{Window, WindowId};
use wry::{NewWindowResponse, WebContext, WebView, WebViewBuilder};

const HOST_URL: &str = "tauri://localhost";
const SIZE: LogicalSize<f64> = LogicalSize::new(380.0, 340.0);
const FRAME: Duration = Duration::from_millis(50);
const HOST_PAGE: &str = r#"<!doctype html>
<html>
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width,initial-scale=1">
  <style>html,body,iframe{width:100%;height:100%;margin:0;border:0;overflow:hidden}</style>
</head>
<body>
  <script>
    window.addEventListener('message', event => {
      if (event.origin !== 'https://monochrome.st') return;
      const message = event.data;
      if (!message || message.type !== 'monochrome-challenge') return;
      if (message.state === 'done' && typeof message.token === 'string') {
        window.ipc.postMessage(JSON.stringify({token: message.token}));
      } else if (message.state === 'error') {
        window.ipc.postMessage(JSON.stringify({error: 'Cloudflare verification failed.'}));
      }
    });
  </script>
  <iframe src="https://monochrome.st/challenge" title="Verify Monochrome"></iframe>
</body>
</html>"#;

enum Event {
    Token(String),
    Error(String),
}

struct App {
    context: WebContext,
    view: Option<WebView>,
    window: Option<Window>,
    proxy: EventLoopProxy<Event>,
    result: Option<Result<String, String>>,
}

pub(super) fn show(done: &dyn Fn() -> bool) -> Result<String, String> {
    let mut events = EventLoop::<Event>::with_user_event()
        .build()
        .map_err(|error| format!("Couldn't start Monochrome verification: {error}"))?;
    let folder = std::env::temp_dir().join(format!("mochy-monochrome-{}", std::process::id()));
    let mut app = App {
        context: WebContext::new(Some(folder.clone())),
        view: None,
        window: None,
        proxy: events.create_proxy(),
        result: None,
    };
    while !done() && !matches!(events.pump_app_events(Some(FRAME), &mut app), PumpStatus::Exit(_)) {}
    app.view = None;
    let result = app.result.take().unwrap_or_else(|| Err("Monochrome verification closed before completion.".into()));
    drop(app);
    let _ = std::fs::remove_dir_all(folder);
    result
}

fn may_open(address: &str) -> bool {
    if address == "about:blank" {
        return true;
    }
    let Ok(address) = reqwest::Url::parse(address) else { return false };
    let Some(host) = address.host_str() else { return false };
    (host == "localhost" && address.scheme() == "tauri")
        || (host == "tauri.localhost" && matches!(address.scheme(), "http" | "https"))
        || (address.scheme() == "https"
        && (host == "monochrome.st"
            || host.ends_with(".monochrome.st")
            || host == "challenges.cloudflare.com"
            || host.ends_with(".cloudflare.com")))
}

impl App {
    fn open(&mut self, events: &ActiveEventLoop) -> Result<(), String> {
        let window = events
            .create_window(Window::default_attributes().with_title("Verify Monochrome").with_inner_size(SIZE))
            .map_err(|error| format!("Couldn't open Monochrome verification: {error}"))?;
        let proxy = self.proxy.clone();
        let builder = WebViewBuilder::new_with_web_context(&mut self.context)
            .with_autoplay(false)
            .with_custom_protocol("tauri".into(), |_webview_id, _request| {
                wry::http::Response::builder()
                    .header(wry::http::header::CONTENT_TYPE, "text/html; charset=utf-8")
                    .body(HOST_PAGE.as_bytes().to_vec())
                    .unwrap()
                    .map(Into::into)
            })
            .with_url(HOST_URL)
            .with_navigation_handler(|address| may_open(&address))
            .with_new_window_req_handler(|address, _| if may_open(&address) { NewWindowResponse::Allow } else { NewWindowResponse::Deny })
            .with_ipc_handler(move |message| {
                if let Ok(message) = serde_json::from_str::<Message>(message.body()) {
                    if let Some(token) = message.token.filter(|token| (16..=8192).contains(&token.len())) {
                        let _ = proxy.send_event(Event::Token(token));
                    } else if let Some(error) = message.error {
                        let _ = proxy.send_event(Event::Error(error));
                    }
                }
            });
        let view = builder.build(&window).map_err(|_| {
            "Monochrome verification needs Microsoft WebView2. Install or repair WebView2, then try again.".to_string()
        })?;
        window.focus_window();
        let _ = view.focus();
        self.view = Some(view);
        self.window = Some(window);
        Ok(())
    }
}

impl ApplicationHandler<Event> for App {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        if let Err(error) = self.open(events) {
            self.result = Some(Err(error));
            events.exit();
        }
    }

    fn user_event(&mut self, events: &ActiveEventLoop, event: Event) {
        match event {
            Event::Token(token) => {
                self.result = Some(Ok(token));
                events.exit();
            }
            Event::Error(error) => {
                self.result = Some(Err(error));
                events.exit();
            }
        }
    }

    fn window_event(&mut self, events: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        if matches!(event, WindowEvent::CloseRequested) {
            self.result = Some(Err("Monochrome verification closed before completion.".into()));
            events.exit();
        }
    }
}

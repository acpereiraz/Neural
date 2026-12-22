#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! The desktop window. It shows the same page as V2, served by the Rust core.
mod window;
use neural::{
    cli,
    engine::{Engine, Result},
    projects::Projects,
    runner::Runner,
    server::Server,
    settings,
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, atomic::AtomicBool},
};
use tao::{
    dpi::{LogicalSize, PhysicalPosition, PhysicalSize},
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy},
    platform::windows::{IconExtWindows, WindowExtWindows},
    window::{Icon, ResizeDirection, Window, WindowBuilder},
};
use wry::{WebContext, WebViewBuilder, WebViewExtWindows, http::Response};

pub enum Action {
    Edit(String),
    Window(String),
    Ready,
    Failed,
    Quit,
}
struct Bridge {
    home: PathBuf,
    origin: String,
    window: Arc<Window>,
    events: EventLoopProxy<Action>,
    /// Folders chosen in the native dialog and not saved by the page yet.
    picked: Mutex<HashMap<PathBuf, PathBuf>>,
}
impl Bridge {
    fn answer(&self, name: &str, data: &Value) -> Result<Value> {
        let text = data.as_str().unwrap_or("");
        Ok(match name {
            "project-state" => Projects::preferences(&self.home),
            "save-projects" => {
                let mut picked = self.picked.lock().unwrap();
                Projects::accept(&self.home, data, &picked)?;
                picked.clear();
                json!(true)
            }
            "pick-folder" => {
                let dialog = rfd::FileDialog::new().set_parent(&*self.window);
                let Some(folder) = dialog.pick_folder() else {
                    return Ok(Value::Null);
                };
                let root = dunce::canonicalize(&folder)?;
                self.picked.lock().unwrap().insert(folder.clone(), root);
                json!(folder)
            }
            "open-path" => {
                let root = Projects::load(&self.home)?.validate(Path::new(text))?;
                std::process::Command::new("explorer").arg(root).spawn()?;
                json!("")
            }
            // The provider signs the user in on its own terminal.
            "connect" => json!(cli::login(text).is_ok()),
            "notify" => {
                if !self.window.is_focused() {
                    let part = |key: &str| data[key].as_str().unwrap_or("").to_owned();
                    window::notify(&part("title"), &part("body"))?;
                }
                Value::Null
            }
            "edit" => {
                let _ = self.events.send_event(Action::Edit(text.into()));
                Value::Null
            }
            "window" => {
                let _ = self.events.send_event(Action::Window(text.into()));
                Value::Null
            }
            _ => return Err("Função desconhecida".into()),
        })
    }
}

fn main() {
    let first = std::env::args().nth(1).unwrap_or_default();
    if first == "--statusline" {
        if neural::usage::claude::statusline().is_err() {
            std::process::exit(1);
        }
        return;
    }
    if first == "--check-balances" {
        for (key, label) in cli::PROVIDERS {
            match neural::usage::read(key, &AtomicBool::new(false)) {
                Ok(sample) => println!(
                    "{}: {} windows, {} with percentages",
                    label,
                    sample.windows.len(),
                    sample.windows.iter().filter(|w| w.left.is_some()).count()
                ),
                Err(error) => eprintln!("{label}: {error}"),
            }
        }
        return;
    }
    if let Err(e) = run() {
        rfd::MessageDialog::new()
            .set_title("Neural")
            .set_description(e.to_string())
            .set_level(rfd::MessageLevel::Error)
            .show();
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let home = std::env::var_os("NEURAL_HOME").map_or_else(settings::home, PathBuf::from);
    let shot = std::env::var_os("NEURAL_SMOKE_SCREENSHOT").map(PathBuf::from);
    let engine = Engine::new(home.clone(), settings::load(&home)?);
    let runner = match Runner::open(engine) {
        Ok(runner) => runner,
        // Opening Neural again brings its window to the front.
        Err(_) if shot.is_none() && window::focus_existing() => return Ok(()),
        Err(e) => return Err(e),
    };
    let server = Server::start(runner)?;

    let events = EventLoopBuilder::<Action>::with_user_event().build();
    let screen = events.primary_monitor().map_or((1440., 900.), |m| {
        let size = m.size().to_logical::<f64>(m.scale_factor());
        (size.width, size.height - 40.)
    });
    let size = LogicalSize::new(screen.0.min(1440.), screen.1.min(900.));
    let window = Arc::new(
        WindowBuilder::new()
            .with_title("Neural")
            .with_inner_size(size)
            .with_min_inner_size(LogicalSize::new(960., 600.))
            .with_background_color((0x13, 0x14, 0x18, 255))
            .with_window_icon(Icon::from_resource(1, None).ok())
            .with_visible(false)
            .build(&events)?,
    );
    window::hide_title(window.hwnd());
    // The hidden title bar became part of the page's area, so take its height back.
    let wanted = size.to_physical::<u32>(window.scale_factor());
    let extra = window.inner_size().height.saturating_sub(wanted.height);
    window.set_inner_size(PhysicalSize::new(wanted.width, wanted.height - extra));
    if let Some(m) = window.current_monitor() {
        let (all, own) = (m.size(), window.outer_size());
        window.set_outer_position(PhysicalPosition::new(
            m.position().x + (all.width as i32 - own.width as i32) / 2,
            m.position().y + ((all.height as i32 - own.height as i32) / 2).max(0),
        ));
    }

    let bridge = Arc::new(Bridge {
        home: home.clone(),
        origin: server.url().trim_end_matches('/').into(),
        window: window.clone(),
        events: events.create_proxy(),
        picked: Mutex::default(),
    });
    let address = server.url();
    let proxy = events.create_proxy();
    let mut context = WebContext::new(Some(home.join("webview")));
    let webview = WebViewBuilder::new_with_web_context(&mut context)
        .with_background_color((0x13, 0x14, 0x18, 255))
        .with_initialization_script(include_str!("bridge.js"))
        .with_devtools(cfg!(debug_assertions))
        .with_asynchronous_custom_protocol("desktop".into(), move |_, request, responder| {
            let bridge = bridge.clone();
            // The folder dialog blocks, and this callback runs on the window's thread.
            std::thread::spawn(move || {
                let origin = request
                    .headers()
                    .get("Origin")
                    .and_then(|v| v.to_str().ok());
                let (code, body) = if origin == Some(&bridge.origin) {
                    let data = serde_json::from_slice(request.body()).unwrap_or(Value::Null);
                    match bridge.answer(request.uri().path().trim_start_matches('/'), &data) {
                        Ok(v) => (200, v),
                        Err(e) => {
                            eprintln!("{}: {e}", request.uri().path());
                            (200, json!(false))
                        }
                    }
                } else {
                    (403, Value::Null)
                };
                responder.respond(
                    Response::builder()
                        .status(code)
                        .header("Access-Control-Allow-Origin", &bridge.origin)
                        .header("Content-Type", "application/json")
                        .body(body.to_string().into_bytes())
                        .expect("static headers"),
                );
            });
        })
        // Links open in the user's browser. The window only ever shows the local page.
        .with_navigation_handler({
            let address = address.clone();
            move |to| {
                let own = to == address || to == "about:blank";
                if !own {
                    window::open_link(&to);
                }
                own
            }
        })
        .with_new_window_req_handler(|to, _| {
            window::open_link(&to);
            wry::NewWindowResponse::Deny
        })
        .with_on_page_load_handler(move |event, _| {
            if matches!(event, wry::PageLoadEvent::Finished) {
                let _ = proxy.send_event(Action::Ready);
            }
        })
        .with_url(&address)
        .build(&*window)?;

    let proxy = events.create_proxy();
    let mut shown = false;
    events.run(move |event, _, flow| {
        *flow = ControlFlow::Wait;
        match event {
            Event::UserEvent(Action::Ready) if !shown => {
                shown = true;
                if let Some(file) = &shot {
                    let script = std::env::var("NEURAL_SMOKE_JS").unwrap_or_default();
                    window::capture(webview.webview(), script, file.clone(), proxy.clone());
                }
                window.set_visible(true);
                window.set_focus();
            }
            Event::UserEvent(Action::Edit(command)) => {
                window::edit(&webview.webview(), &command);
            }
            Event::UserEvent(Action::Window(command)) => match command.as_str() {
                "minimize" => window.set_minimized(true),
                "maximize" => window.set_maximized(!window.is_maximized()),
                "drag" => {
                    let _ = window.drag_window();
                }
                "resize" => {
                    let _ = window.drag_resize_window(ResizeDirection::North);
                }
                "close" => {
                    let _ = proxy.send_event(Action::Quit);
                }
                _ => {}
            },
            Event::WindowEvent {
                event: WindowEvent::Resized(_),
                ..
            } => {
                let on = window.is_maximized();
                let _ = webview.evaluate_script(&format!("window.neuralMaximized?.({on})"));
            }
            Event::UserEvent(Action::Failed) => {
                server.close();
                std::process::exit(1);
            }
            Event::UserEvent(Action::Quit)
            | Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                window.set_visible(false);
                server.close();
                *flow = ControlFlow::Exit;
            }
            _ => {}
        }
    })
}

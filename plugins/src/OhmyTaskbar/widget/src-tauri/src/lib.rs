//! Wiring only (spec 5.5): who owns which state, which channel carries what. Rules live in the modules.
//!
//! State owners
//!   link.rs      Link (Snapshot + the one plugin connection)   -> callback for `FromPlugin`, connected watch
//!   taskbar.rs   poll thread (Anchor, fullscreen, ncm process) -> `Display` watch (reads the connected watch;
//!                woken early by the foreground hook through `Thread::unpark`)
//!   lib.rs       `App.mode` (the UI's WidgetMode) - written only by `set_mode`
//!   window_fx.rs stateless; only `refresh` (main thread) calls `apply`, so the region has one writer
//!   theme.rs     registry watcher thread -> callback
//! Events to the UI: "plugin-msg", "presence", "theme" (one `emit_*` helper each).

pub mod link;
mod taskbar;
mod theme;
mod window_fx;

use std::{net::TcpListener, sync::Mutex};

use tauri::{async_runtime, AppHandle, Emitter, Manager, State, WebviewWindow};
use tokio::sync::watch;

use link::{Cmd, FromPlugin, Link, Snapshot};
use taskbar::{Display, Presence};
use window_fx::{FxError, WidgetMode};

struct App {
    link: Link,
    mode: Mutex<WidgetMode>,
    display: watch::Receiver<Display>,
}

fn emit_plugin_msg(h: &AppHandle, m: &FromPlugin) {
    let _ = h.emit("plugin-msg", m);
}
fn emit_presence(h: &AppHandle, p: &Presence) {
    let _ = h.emit("presence", p);
}
fn emit_theme(h: &AppHandle, light: bool) {
    log::info!("theme: light = {light}");
    let _ = h.emit("theme", serde_json::json!({ "light": light }));
}

/// MAIN THREAD ONLY. Reads mode (lock released before the Win32 call) and the latest Display, then
/// `window_fx::apply`; logs FxError. The only caller of apply.
fn refresh(app: &App, window: &WebviewWindow) -> Result<(), FxError> {
    let mode = *app.mode.lock().unwrap();
    let display = *app.display.borrow();
    window_fx::apply(window, mode, &display).inspect_err(|e| log::error!("window: {e}"))
}

/// UI -> plugin. LinkError becomes a string here, at the command boundary (spec 5.7).
#[tauri::command]
fn send_cmd(app: State<App>, cmd: Cmd) -> Result<(), String> {
    app.link.send(cmd).map_err(|e| e.to_string())
}

/// Sync command (runs on the main thread): store the mode, release the lock, call `refresh` inline.
#[tauri::command]
fn set_mode(app: State<App>, window: WebviewWindow, mode: WidgetMode) -> Result<(), String> {
    *app.mode.lock().unwrap() = mode;
    refresh(&app, &window).map_err(|e| e.to_string())
}

/// UI start/reload. Also re-emits the current "presence" and "theme" events via the `emit_*` helpers,
/// so the UI needs no further commands to catch up (hello is in the returned Snapshot).
#[tauri::command]
fn get_snapshot(app: State<App>, handle: AppHandle) -> Snapshot {
    emit_presence(&handle, &app.display.borrow().presence);
    emit_theme(&handle, theme::is_light());
    app.link.snapshot()
}

/// `Display` watch (changes only) -> "presence" + `handle.run_on_main_thread(refresh)`.
async fn drive_window(handle: AppHandle, window: WebviewWindow, mut rx: watch::Receiver<Display>) {
    let mut last = None;
    while rx.changed().await.is_ok() {
        let presence = rx.borrow_and_update().presence;
        if last != Some(presence) {
            last = Some(presence);
            log::info!("presence: {presence:?}");
            emit_presence(&handle, &presence);
        }
        let (h, w) = (handle.clone(), window.clone());
        let _ = handle.run_on_main_thread(move || {
            let _ = refresh(&h.state::<App>(), &w);
        });
    }
}

/// %LOCALAPPDATA%\ohmy-ncm\widget.log, opened in append mode.
fn init_log() {
    let Some(dir) = std::env::var_os("LOCALAPPDATA").map(|d| std::path::PathBuf::from(d).join("ohmy-ncm")) else {
        return;
    };
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(file) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("widget.log")) {
        let _ = simplelog::WriteLogger::init(log::LevelFilter::Info, simplelog::Config::default(), file);
    }
}

pub fn run() {
    init_log();
    // Bind first: a second instance stops here, before window, hook and poll exist.
    let listener = match TcpListener::bind(("127.0.0.1", link::PORT)) {
        Ok(l) => l,
        Err(e) => {
            log::error!("cannot bind 127.0.0.1:{}: {e}", link::PORT);
            return;
        }
    };
    log::info!("link server bound to 127.0.0.1:{}", link::PORT);

    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![send_cmd, set_mode, get_snapshot])
        .setup(move |app| {
            let handle = app.handle().clone();
            let window = app.get_webview_window("main").expect("main window");
            let hwnd = window.hwnd()?.0 as isize;
            window_fx::init(&window)?;

            let link = Link::new({
                let h = handle.clone();
                move |m| emit_plugin_msg(&h, &m)
            });
            let display = taskbar::spawn_poll(link.connected_rx(), hwnd);
            taskbar::install_foreground_hook();
            app.manage(App { link: link.clone(), mode: Mutex::new(WidgetMode::Collapsed), display: display.clone() });

            // from_std needs the runtime: do it inside the spawned task
            let serving = link.clone();
            async_runtime::spawn(async move {
                listener.set_nonblocking(true).expect("nonblocking listener");
                let l = tokio::net::TcpListener::from_std(listener).expect("from_std");
                serving.serve(l).await;
            });
            async_runtime::spawn(drive_window(handle.clone(), window, display));
            let h = handle.clone();
            theme::watch(move |light| emit_theme(&h, light));
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("tauri run");
}

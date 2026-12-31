//! Independent WebView. No game hooks, screen capture or polling.
//! Closing only hides its window: the page stays as it was, already drawn in the memory of the graphics card, and opening
//! again shows it at once. Hidden, the page stops what moves (`watchShown`) and costs the processor nothing.
use crate::config::{app_dir, err, write_atomic, Res, Settings};
use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

#[derive(Serialize, Deserialize, Clone)]
pub struct Options {
    on: bool,
    key: String,
    dim: u8,
    /// Of the panel, in percent of the monitor.
    #[serde(default = "size")]
    size: u8,
    #[serde(default)]
    hidden: Vec<String>,
}

fn size() -> u8 {
    80
}

impl Default for Options {
    fn default() -> Self {
        Self {
            on: false,
            key: "Alt+KeyG".into(),
            dim: 45,
            size: size(),
            hidden: Vec::new(),
        }
    }
}

#[derive(Default)]
pub struct Overlay {
    options: Mutex<Options>,
    toggle: Mutex<()>,
}

fn register(app: &AppHandle, key: &str) -> Res<()> {
    let s = Settings::load();
    let conflict = || {
        tr!(
            "Shortcut unavailable. Choose another.",
            "Atalho indisponível. Escolha outro."
        )
        .to_string()
    };
    let key = key.parse::<Shortcut>().map_err(|_| conflict())?;
    if [s.clips.key, s.replay.key, s.record.key]
        .iter()
        .any(|k| k.parse::<Shortcut>().ok() == Some(key))
    {
        return Err(conflict());
    }
    app.global_shortcut()
        .on_shortcut(key, |app, _, event| {
            if event.state == ShortcutState::Pressed {
                let app = app.clone();
                tauri::async_runtime::spawn_blocking(move || {
                    if let Err(e) = overlay_toggle(app) {
                        crate::log(&format!("Overlay: {e}"));
                    }
                });
            }
        })
        .map_err(|_| conflict())
}

pub fn init(app: &AppHandle) {
    let mut opts: Options = std::fs::read(app_dir().join("overlay.json"))
        .ok()
        .and_then(|s| serde_json::from_slice(&s).ok())
        .unwrap_or_default();
    if opts.on {
        if let Err(e) = register(app, &opts.key) {
            crate::log(&format!("Overlay: {e}"));
            opts.on = false;
        }
    }
    *app.state::<Overlay>().options.lock().unwrap() = opts;
}

#[tauri::command(async)]
pub fn overlay_options(app: AppHandle, next: Option<Options>) -> Res<Options> {
    let overlay = app.state::<Overlay>();
    let mut current = overlay.options.lock().unwrap();
    if let Some(next) = next {
        let changed = current.key != next.key;
        let adding = next.on && (!current.on || changed);
        if adding {
            register(&app, &next.key)?;
        }
        if let Err(e) = write_atomic(
            &app_dir().join("overlay.json"),
            serde_json::to_vec(&next).map_err(err)?,
        ) {
            if adding {
                let _ = app.global_shortcut().unregister(next.key.as_str());
            }
            return Err(e);
        }
        if current.on && (!next.on || changed) {
            let _ = app.global_shortcut().unregister(current.key.as_str());
        }
        *current = next;
        if !current.on {
            forget(&app);
        }
        let _ = app.emit_to("overlay", "overlay-options", &*current); // the page is not loaded again when it opens
    }
    Ok(current.clone())
}

/// The next time it opens is from the start, as after the language changed.
pub fn forget(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("overlay") {
        let _ = win.destroy();
    }
}

pub fn showing(app: &AppHandle) -> bool {
    app.get_webview_window("overlay").is_some_and(|w| w.is_visible().unwrap_or(false))
}

/// CS2 opened: leaves the window ready, hidden, for the first time to be as fast as the others.
pub fn warm(app: &AppHandle) {
    let state = app.state::<Overlay>();
    let _guard = state.toggle.lock().unwrap();
    if state.options.lock().unwrap().on && app.get_webview_window("overlay").is_none() {
        if let Err(e) = build(app) {
            crate::log(&format!("Overlay: {e}"));
        }
    }
}

fn build(app: &AppHandle) -> Res<WebviewWindow> {
    let win = WebviewWindowBuilder::new(app, "overlay", WebviewUrl::App("overlay.html".into()))
        .title("CS2 Highlights • Overlay")
        .decorations(false)
        .shadow(false)
        .skip_taskbar(true)
        .transparent(true)
        .always_on_top(true)
        .resizable(false)
        .visible(false)
        .build()
        .map_err(err)?;
    let handle = app.clone();
    win.on_window_event(move |event| match event {
        // Destroying the WebView may skip React cleanup.
        tauri::WindowEvent::Destroyed => crate::optimize::watch("overlay", false),
        tauri::WindowEvent::CloseRequested { api, .. } => { // Alt+F4
            api.prevent_close();
            let _ = hide(&handle);
        }
        _ => (),
    });
    // The page lives for hours: if it crashes, the next time opens a new one.
    let handle = app.clone();
    let _ = win.with_webview(move |w| {
        use webview2_com::{Microsoft::Web::WebView2::Win32::*, ProcessFailedEventHandler};
        let failed = ProcessFailedEventHandler::create(Box::new(move |_, args| {
            let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
            if let Some(args) = args { unsafe { args.ProcessFailedKind(&mut kind)? } }
            if [COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED, COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED].contains(&kind) {
                crate::log("Overlay: its page stopped and will be loaded again.");
                forget(&handle);
            }
            Ok(())
        }));
        if let Ok(page) = unsafe { w.controller().CoreWebView2() } {
            let _ = unsafe { page.add_ProcessFailed(&failed, &mut 0) };
        }
    });
    Ok(win)
}

fn hide(app: &AppHandle) -> Res<()> {
    let _ = app.emit_to("overlay", "window-shown", false);
    app.get_webview_window("overlay").map_or(Ok(()), |w| w.hide()).map_err(err)
}

#[tauri::command(async)]
pub fn overlay_toggle(app: AppHandle) -> Res<()> {
    let state = app.state::<Overlay>();
    let _guard = state.toggle.lock().unwrap();
    if showing(&app) {
        return hide(&app);
    }
    if !state.options.lock().unwrap().on {
        return Ok(());
    }
    let monitor = app.cursor_position().ok()
        .and_then(|pos| app.monitor_from_point(pos.x, pos.y).ok().flatten())
        .or_else(|| app.primary_monitor().ok().flatten())
        .ok_or("No monitor")?;
    let win = match app.get_webview_window("overlay") {
        Some(win) => win,
        None => build(&app)?,
    };
    let place = || -> tauri::Result<()> {
        win.set_position(*monitor.position())?;
        win.set_size(*monitor.size())?;
        win.show()?;
        win.set_focus()
    };
    if let Err(e) = place() {
        let _ = win.destroy();
        return Err(err(e));
    }
    let _ = app.emit_to("overlay", "window-shown", true);
    Ok(())
}

// Serve only bundled static assets on loopback. No IPC, user files or writable endpoints.
#[tauri::command]
pub fn strategy_page(app: AppHandle) -> Res<String> {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::time::Duration;
    static RUNNING: Mutex<bool> = Mutex::new(false);
    const HOST: &str = "127.0.0.1:49732";
    let mut started = RUNNING.lock().unwrap();
    if !*started {
        let listener = TcpListener::bind(HOST).map_err(err)?;
        std::thread::Builder::new().name("strategy-page".into()).spawn(move || {
            for mut socket in listener.incoming().flatten() {
                let _ = socket.set_read_timeout(Some(Duration::from_secs(1)));
                let _ = socket.set_write_timeout(Some(Duration::from_secs(2)));
                let mut lines = BufReader::new((&socket).take(16384)).lines();
                let Some(Ok(request)) = lines.next() else { continue };
                let host = lines.map_while(Result::ok).take_while(|s| !s.is_empty())
                    .any(|s| s.eq_ignore_ascii_case(&format!("Host: {HOST}")));
                let Some(path) = request.strip_prefix("GET ").and_then(|r| r.split_whitespace().next()) else { continue };
                let path = path.split('?').next().unwrap_or("");
                let asset = path.strip_prefix("/assets/").is_some_and(|f| {
                    f.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
                        && matches!(f.rsplit('.').next(), Some("js" | "css" | "webp" | "woff2" | "svg"))
                });
                if host && (path == "/steam.html" || asset) {
                    if let Some(file) = app.asset_resolver().get(path.to_owned()) {
                        let _ = write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Frame-Options: DENY\r\nCross-Origin-Resource-Policy: same-origin\r\nConnection: close\r\n\r\n", file.mime_type(), file.bytes().len());
                        let _ = socket.write_all(file.bytes());
                        continue;
                    }
                }
                let _ = socket.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            }
        }).map_err(err)?;
        *started = true;
    }
    Ok(format!("http://{HOST}/steam.html"))
}

#[cfg(test)]
mod tests {
    /// The file of 6.7.0 has a first page, which is gone, and no size.
    #[test]
    fn older_options_stay() {
        let old = r#"{"on":true,"key":"Ctrl+Tab","page":"nades","dim":30,"hidden":["exec"]}"#;
        let o: super::Options = serde_json::from_str(old).unwrap();
        assert_eq!((o.on, o.key.as_str(), o.dim, o.size, o.hidden.len()), (true, "Ctrl+Tab", 30, 80, 1));
    }
}

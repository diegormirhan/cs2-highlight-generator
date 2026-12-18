//! The accounts the app makes use of. The user signs in on the page of each service, in a window of the app, and WebView2
//! keeps the session. The app only looks at whether there is one: passwords never reach it.
use crate::config::{app_dir, err, Res};
use serde::Serialize;
use std::sync::mpsc;
use std::time::Duration;
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

const WINDOW: &str = "login";

#[derive(Serialize)]
pub struct Accounts {
    steam: bool,
    ncs: bool,
    youtube: bool,
}

/// NCS keeps its session in the page's storage, which only its own pages can read: this file remembers what they said.
fn ncs() -> std::path::PathBuf {
    app_dir().join("ncs_conectada")
}

/// The sites whose cookies make the session, and the cookie that only exists with one.
fn cookies(service: &str) -> Res<(&'static [&'static str], &'static str)> {
    match service {
        "steam" => Ok((&["steamcommunity.com", "steampowered.com"], "steamLoginSecure")),
        "youtube" => Ok((&["youtube.com", "google.com"], "LOGIN_INFO")),
        _ => Err(t!("Unknown service: {service}", "Serviço desconhecido: {service}")),
    }
}

fn belongs(domain: &str, site: &str) -> bool {
    let d = domain.trim_start_matches('.');
    d == site || d.strip_suffix(site).is_some_and(|rest| rest.ends_with('.'))
}

fn connected(handle: &AppHandle, service: &str) -> Res<bool> {
    if service == "ncs" {
        return Ok(ncs().exists());
    }
    let (sites, name) = cookies(service)?;
    let all = handle.get_webview("main").ok_or(tr!("The app's window is not open.", "A janela do app não está aberta."))?.cookies().map_err(err)?;
    Ok(all.iter().any(|c| c.name() == name && c.domain().is_some_and(|d| belongs(d, sites[0]))))
}

pub fn list(handle: &AppHandle) -> Res<Accounts> {
    let has = |s| connected(handle, s);
    Ok(Accounts { steam: has("steam")?, ncs: has("ncs")?, youtube: has("youtube")? })
}

fn window(handle: &AppHandle, title: &str, url: &str) -> Res<WebviewWindow> {
    if let Some(w) = handle.get_webview_window(WINDOW) {
        let _ = w.destroy();
    }
    WebviewWindowBuilder::new(handle, WINDOW, WebviewUrl::External(url.parse().map_err(err)?)).title(title).inner_size(1000.0, 780.0).center()
        .visible(false).build().map_err(err)
}

/// Runs in NCS's page. None while it changes.
fn ask(w: &WebviewWindow, script: &str) -> Option<bool> {
    let (tx, rx) = mpsc::channel();
    w.eval_with_callback(script, move |answer| drop(tx.send(answer))).ok()?;
    serde_json::from_str(&rx.recv_timeout(Duration::from_secs(5)).ok()?).ok()
}

const SESSION: &str = "location.hostname === 'ncs.io' && Object.keys(localStorage).some((k) => /^sb-.+-auth-token$/.test(k))";

/// Waits until the user signs in, or closes the window. (Steam's is in history.rs: it reads the matches too.)
pub fn sign_in(handle: &AppHandle, service: &str) -> Res<bool> {
    let w = match service {
        "ncs" => window(handle, tr!("Sign in to NCS", "Entrar na NCS"), "https://ncs.io/library")?,
        "youtube" => window(handle, tr!("Sign in to YouTube", "Entrar no YouTube"), "https://accounts.google.com/ServiceLogin?service=youtube&continue=https%3A%2F%2Fwww.youtube.com%2F")?,
        _ => return Err(t!("Unknown service: {service}", "Serviço desconhecido: {service}")),
    };
    for turn in 0.. {
        std::thread::sleep(Duration::from_millis(700));
        if handle.get_webview_window(WINDOW).is_none() {
            return connected(handle, service);
        }
        let done = if service == "ncs" { ask(&w, SESSION) == Some(true) } else { connected(handle, service)? };
        if done {
            if service == "ncs" {
                std::fs::write(ncs(), "").map_err(err)?;
            }
            std::thread::sleep(Duration::from_secs(1)); // the page finishes writing the session
            break;
        }
        if turn == 2 {
            w.show().map_err(err)?; // who already has a session doesn't see the window
        }
    }
    let _ = w.destroy();
    Ok(true)
}

/// Forgets the session on this PC.
pub fn sign_out(handle: &AppHandle, service: &str) -> Res<()> {
    if service == "ncs" {
        let w = window(handle, "NCS", "https://ncs.io/library")?;
        let forget = format!("({SESSION}) && Object.keys(localStorage).filter((k) => /^sb-.+-auth-token/.test(k)).forEach((k) => localStorage.removeItem(k)), location.hostname === 'ncs.io'");
        let gone = (0..20).any(|_| {
            std::thread::sleep(Duration::from_millis(700));
            ask(&w, &forget) == Some(true)
        });
        let _ = w.destroy();
        if !gone {
            return Err(tr!("The NCS site did not open. Check your internet and try again.", "O site da NCS não abriu. Veja sua internet e tente de novo.").into());
        }
        return if ncs().exists() { std::fs::remove_file(ncs()).map_err(err) } else { Ok(()) };
    }
    let (sites, _) = cookies(service)?;
    let main = handle.get_webview("main").ok_or(tr!("The app's window is not open.", "A janela do app não está aberta."))?;
    for c in main.cookies().map_err(err)? {
        let Some(domain) = c.domain().filter(|d| sites.iter().any(|s| belongs(d, s))).map(str::to_string) else { continue };
        // `domain()` hides the first dot, and without it WebView2 misses the cookies of a whole site: hence two.
        let mut whole = c.clone();
        whole.set_domain(format!("..{domain}"));
        main.delete_cookie(whole).map_err(err)?;
        main.delete_cookie(c).map_err(err)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_right_sites() {
        assert!(belongs(".youtube.com", "youtube.com") && belongs("steamcommunity.com", "steamcommunity.com") && belongs("login.steampowered.com", "steampowered.com"));
        assert!(!belongs("notyoutube.com", "youtube.com") && !belongs("youtube.com.evil.org", "youtube.com"));
    }
}

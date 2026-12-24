//! The accounts the app makes use of. The user signs in on the page of each service, in a window of the app, and WebView2
//! keeps the session. The app only looks at whether there is one: passwords never reach it.
use crate::config::{app_dir, err, Res};
use serde::Serialize;
use std::sync::mpsc;
use std::time::Duration;
use tauri::webview::cookie::Cookie;
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

const WINDOW: &str = "login";

#[derive(Serialize)]
pub struct Accounts {
    steam: bool,
    ncs: bool,
    youtube: bool,
    youtube_dl: bool,
    instagram: bool,
    tiktok: bool,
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
        "instagram" => Ok((&["instagram.com"], "sessionid")),
        "tiktok" => Ok((&["tiktok.com"], "sessionid")),
        _ => Err(t!("Unknown service: {service}", "Serviço desconhecido: {service}")),
    }
}

fn belongs(domain: &str, site: &str) -> bool {
    let d = domain.trim_start_matches('.');
    d == site || d.strip_suffix(site).is_some_and(|rest| rest.ends_with('.'))
}

/// The session of "YouTube for yt-dlp": yt-dlp only takes one from a file.
fn cookies_file() -> std::path::PathBuf {
    app_dir().join("youtube_cookies.txt")
}

/// The one of the YouTube account, for downloads when there is no other: made again for each.
fn lent_file() -> std::path::PathBuf {
    app_dir().join("youtube_cookies_conta.txt")
}

/// Whether the cookie that only exists with a session of `service` is there.
fn signed(all: &[Cookie], service: &str) -> Res<bool> {
    let (sites, name) = cookies(service)?;
    Ok(all.iter().any(|c| c.name() == name && c.domain().is_some_and(|d| belongs(d, sites[0]))))
}

fn connected(handle: &AppHandle, service: &str) -> Res<bool> {
    if service == "ncs" {
        return Ok(ncs().exists());
    }
    if service == "youtube_dl" {
        return Ok(cookies_file().is_file());
    }
    signed(&handle.get_webview("main").ok_or(tr!("The app's window is not open.", "A janela do app não está aberta."))?.cookies().map_err(err)?, service)
}

pub fn list(handle: &AppHandle) -> Res<Accounts> {
    let has = |s| connected(handle, s);
    Ok(Accounts { steam: has("steam")?, ncs: has("ncs")?, youtube: has("youtube")?, youtube_dl: has("youtube_dl")?, instagram: has("instagram")?, tiktok: has("tiktok")? })
}

/// `apart`: with a session of its own, which ends with the window.
fn window(handle: &AppHandle, title: &str, url: &str, apart: bool) -> Res<WebviewWindow> {
    if let Some(w) = handle.get_webview_window(WINDOW) {
        let _ = w.destroy();
    }
    WebviewWindowBuilder::new(handle, WINDOW, WebviewUrl::External(url.parse().map_err(err)?)).title(title).inner_size(1000.0, 780.0).center()
        .incognito(apart).visible(false).build().map_err(err)
}

/// Runs in NCS's page. None while it changes.
fn ask(w: &WebviewWindow, script: &str) -> Option<bool> {
    let (tx, rx) = mpsc::channel();
    w.eval_with_callback(script, move |answer| drop(tx.send(answer))).ok()?;
    serde_json::from_str(&rx.recv_timeout(Duration::from_secs(5)).ok()?).ok()
}

const YOUTUBE: &str = "https://accounts.google.com/ServiceLogin?service=youtube&continue=https%3A%2F%2Fwww.youtube.com%2F";
const SESSION: &str = "location.hostname === 'ncs.io' && Object.keys(localStorage).some((k) => /^sb-.+-auth-token$/.test(k))";

/// Waits until the user signs in, or closes the window. (Steam's is in history.rs: it reads the matches too.)
pub fn sign_in(handle: &AppHandle, service: &str) -> Res<bool> {
    let w = match service {
        "ncs" => window(handle, tr!("Sign in to NCS", "Entrar na NCS"), "https://ncs.io/library", false)?,
        "youtube" => window(handle, tr!("Sign in to YouTube", "Entrar no YouTube"), YOUTUBE, false)?,
        "youtube_dl" => window(handle, tr!("Sign in to YouTube for yt-dlp", "Entrar no YouTube para yt-dlp"), YOUTUBE, true)?, // the other account stays as it is
        "instagram" => window(handle, tr!("Sign in to Instagram", "Entrar no Instagram"), "https://www.instagram.com/accounts/login/", false)?,
        "tiktok" => window(handle, tr!("Sign in to TikTok", "Entrar no TikTok"), "https://www.tiktok.com/login", false)?,
        _ => return Err(t!("Unknown service: {service}", "Serviço desconhecido: {service}")),
    };
    for turn in 0.. {
        std::thread::sleep(Duration::from_millis(700));
        if handle.get_webview_window(WINDOW).is_none() {
            return connected(handle, service);
        }
        let done = match service {
            "ncs" => ask(&w, SESSION) == Some(true),
            "youtube_dl" => w.cookies().is_ok_and(|all| signed(&all, "youtube") == Ok(true)), // an error: it was just closed
            _ => connected(handle, service)?,
        };
        if done {
            if service == "ncs" {
                std::fs::write(ncs(), "").map_err(err)?;
            }
            std::thread::sleep(Duration::from_secs(1)); // the page finishes writing the session
            if service == "youtube_dl" {
                std::fs::write(cookies_file(), netscape(&w.cookies().map_err(err)?)).map_err(err)?;
            }
            break;
        }
        if turn == 2 {
            w.show().map_err(err)?; // who already has a session doesn't see the window
        }
    }
    let _ = w.destroy();
    Ok(true)
}

/// The cookies of YouTube as the file yt-dlp reads. `domain()` hides the first dot, so all of them are for the whole site:
/// without it, yt-dlp keeps the ones YouTube renews twice, and sends the old one with the new.
fn netscape(all: &[Cookie]) -> String {
    let ours = all.iter().filter_map(|c| Some((c, c.domain().filter(|d| ["youtube.com", "google.com"].iter().any(|s| belongs(d, s)))?)));
    std::iter::once("# Netscape HTTP Cookie File\n".to_string()).chain(ours.map(|(c, domain)| {
        let (secure, expires) = (if c.secure() == Some(true) { "TRUE" } else { "FALSE" }, c.expires_datetime().map_or(0, |t| t.unix_timestamp()));
        format!(".{domain}\tTRUE\t{}\t{secure}\t{expires}\t{}\t{}\n", c.path().unwrap_or("/"), c.name(), c.value())
    })).collect()
}

/// The session yt-dlp uses: the one of "YouTube for yt-dlp" or, without it, the one of the YouTube account.
/// Never on the main thread: reading the cookies there freezes the app.
pub fn youtube_cookies_file(handle: &AppHandle) -> Option<std::path::PathBuf> {
    let own = cookies_file();
    if own.is_file() { return Some(own) }
    let all = handle.get_webview("main")?.cookies().ok()?;
    if !signed(&all, "youtube").ok()? { return None }
    std::fs::write(lent_file(), netscape(&all)).ok()?;
    Some(lent_file())
}

fn forget(file: std::path::PathBuf) -> Res<()> {
    if file.exists() { std::fs::remove_file(file).map_err(err) } else { Ok(()) }
}

/// Forgets the session on this PC.
pub fn sign_out(handle: &AppHandle, service: &str) -> Res<()> {
    if service == "youtube_dl" {
        return forget(cookies_file());
    }
    if service == "ncs" {
        let w = window(handle, "NCS", "https://ncs.io/library", false)?;
        let script = format!("({SESSION}) && Object.keys(localStorage).filter((k) => /^sb-.+-auth-token/.test(k)).forEach((k) => localStorage.removeItem(k)), location.hostname === 'ncs.io'");
        let gone = (0..20).any(|_| {
            std::thread::sleep(Duration::from_millis(700));
            ask(&w, &script) == Some(true)
        });
        let _ = w.destroy();
        if !gone {
            return Err(tr!("The NCS site did not open. Check your internet and try again.", "O site da NCS não abriu. Veja sua internet e tente de novo.").into());
        }
        return forget(ncs());
    }
    if service == "youtube" { forget(lent_file())? }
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

    #[test]
    fn session_for_ytdlp() {
        let of = |domain: &'static str, name: &'static str| Cookie::build((name, "v")).domain(domain).path("/").secure(true).build();
        let all = [of(".youtube.com", "LOGIN_INFO"), of("accounts.google.com", "A"), of("steamcommunity.com", "steamLoginSecure")];
        assert_eq!(netscape(&all), "# Netscape HTTP Cookie File\n.youtube.com\tTRUE\t/\tTRUE\t0\tLOGIN_INFO\tv\n.accounts.google.com\tTRUE\t/\tTRUE\t0\tA\tv\n");
        assert_eq!((signed(&all, "youtube"), signed(&all[1..], "youtube"), signed(&all, "steam")), (Ok(true), Ok(false), Ok(true)));
    }
}

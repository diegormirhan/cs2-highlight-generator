//! Every Premier and Competitive match of the account, from the page where Steam lists them to their owner. The user signs
//! in on Steam's own page, in a window of the app; `history.js` reads the matches there. Passwords never reach the app.
use crate::config::{app_dir, err, write_atomic, Res};
use crate::{plan, steam};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

const WINDOW: &str = "steam";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Past {
    pub date: i64, // ms
    pub premier: bool,
    pub map: String,
    pub score: (i32, i32), // mine first
    pub kills: i32,
    pub assists: i32,
    pub deaths: i32,
    pub mvps: i32,
    pub hs: i32, // % of the kills
    pub seconds: i32,
}

#[derive(Deserialize)]
#[serde(tag = "state", rename_all = "lowercase")]
enum Page {
    Login,
    Loading,
    Lost,
    Reading { count: usize },
    Done { player: String, matches: Vec<Past> },
    Failed { error: String },
}

fn file(player: &str) -> PathBuf {
    app_dir().join(format!("partidas_{player}.json"))
}

pub fn known(player: &str) -> Vec<Past> {
    std::fs::read_to_string(file(player)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// Steam may forget old matches, so the ones already kept stay.
fn merge(old: Vec<Past>, new: Vec<Past>) -> Vec<Past> {
    let named = new.into_iter().map(|mut m| {
        m.map = map_name(&m.map);
        m
    });
    old.into_iter().chain(named).map(|m| (m.date, m)).collect::<BTreeMap<_, _>>().into_values().collect()
}

/// The page says "Dust II", or "de_dust2" for a map it doesn't know well.
fn map_name(text: &str) -> String {
    match text {
        "Dust II" => "Dust2".into(),
        t if t.contains('_') => plan::map_name(t),
        t => t.into(),
    }
}

fn site() -> String {
    std::env::var("CS2HL_STEAM").unwrap_or("https://steamcommunity.com".into()) // the tests have their own
}

fn look(w: &WebviewWindow, script: &str) -> Option<Page> {
    let (tx, rx) = mpsc::channel();
    w.eval_with_callback(script, move |answer| drop(tx.send(answer))).ok()?;
    let text: String = serde_json::from_str(&rx.recv_timeout(Duration::from_secs(5)).ok()?).ok()?; // nothing while the page changes
    Some(serde_json::from_str(&text).unwrap_or_else(|e| Page::Failed { error: t!("Could not understand Steam's list of matches: {e}", "Não entendi a lista de partidas da Steam: {e}") }))
}

/// Opens Steam's page, which asks for the sign-in if needed, and keeps the matches that are new.
pub fn refresh(handle: &AppHandle) -> Res<()> {
    let me = steam::my_steamid64().ok_or(tr!("Open Steam with your account to see your numbers.", "Abra a Steam com a sua conta para ver seus números."))?;
    if let Some(w) = handle.get_webview_window(WINDOW) {
        let _ = w.set_focus();
        while handle.get_webview_window(WINDOW).is_some() { std::thread::sleep(Duration::from_millis(300)) } // already reading: it ends with that one
        return Ok(());
    }
    let old = known(&me);
    let site = site();
    let url: tauri::Url = format!("{site}/my/gcpd/730/?l=english&tab=matchhistorypremier").parse().map_err(err)?;
    let script = include_str!("history.js").replace("\"PT\"", &crate::lang::pt().to_string()).replace("SITE", &format!("{site:?}")).replace("SINCE", &old.last().map_or(0, |m| m.date).to_string());
    let w = WebviewWindowBuilder::new(handle, WINDOW, WebviewUrl::External(url.clone())).title(tr!("Sign in to Steam", "Entrar na Steam")).inner_size(980.0, 760.0)
        .center().visible(false).build().map_err(err)?;
    let saved = follow(handle, &w, &url, &script, &me).and_then(|new| write_atomic(&file(&me), &serde_json::to_string(&merge(old, new)).map_err(err)?));
    let _ = w.destroy();
    saved
}

fn follow(handle: &AppHandle, w: &WebviewWindow, url: &tauri::Url, script: &str, me: &str) -> Res<Vec<Past>> {
    let mut silent = 0;
    loop {
        std::thread::sleep(Duration::from_millis(600));
        if handle.get_webview_window(WINDOW).is_none() {
            return Err(tr!("The Steam sign-in was closed before it finished.", "O login na Steam foi fechado antes de terminar.").into());
        }
        let page = look(w, script);
        silent = if matches!(page, None | Some(Page::Loading)) { silent + 1 } else { 0 };
        match page {
            Some(Page::Login) => w.show().map_err(err)?,
            Some(Page::Lost) => w.navigate(url.clone()).map_err(err)?, // signed in, but Steam went to another page
            Some(Page::Reading { count }) => {
                let _ = w.hide();
                let _ = handle.emit("history", count);
            }
            Some(Page::Done { player, .. }) if player != me => return Err(tr!("You signed in with another account. Use the same one that is open in Steam.", "Você entrou com outra conta. Entre com a mesma que está aberta na Steam.").into()),
            Some(Page::Done { matches, .. }) => return Ok(matches),
            Some(Page::Failed { error }) => return Err(error),
            None | Some(Page::Loading) if silent > 60 => return Err(tr!("The Steam page did not open. Check your internet and try again.", "A página da Steam não abriu. Veja sua internet e tente de novo.").into()),
            None | Some(Page::Loading) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_what_steam_forgets() {
        let m = |date, map: &str| Past { date, premier: true, map: map.into(), score: (13, 5), kills: 1, assists: 0, deaths: 0, mvps: 0, hs: 0, seconds: 0 };
        let all = merge(vec![m(1, "Nuke"), m(2, "Mirage")], vec![m(3, "Dust II"), m(2, "Mirage"), m(4, "de_ancient")]);
        assert_eq!(all.iter().map(|m| (m.date, m.map.as_str())).collect::<Vec<_>>(), [(1, "Nuke"), (2, "Mirage"), (3, "Dust2"), (4, "Ancient")]);
    }
}

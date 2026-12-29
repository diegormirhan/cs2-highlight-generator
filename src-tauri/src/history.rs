//! Every Premier and Competitive match of the account, from the page where Steam lists them to their owner. The user signs
//! in on Steam's own page, in a window of the app; `history.js` reads the matches there. Passwords never reach the app.
use crate::config::{app_dir, err, write_atomic, Res};
use crate::report::Player;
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
    Done { player: String, matches: Vec<Whole> },
    Failed { error: String },
}

/// As it is kept: with the scoreboard of the ten. None: read before the app looked at the other nine.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Whole {
    #[serde(flatten)]
    past: Past,
    #[serde(default)]
    players: Option<Vec<Seat>>,
    #[serde(default)]
    tried: bool, // read again for the scoreboard, and it did not come whole: once is enough
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Seat {
    id: String, // steamid64, or empty
    name: String,
    mine: bool,
    kills: i32,
    assists: i32,
    deaths: i32,
    hs: i32,
}

fn file(player: &str) -> PathBuf {
    app_dir().join(format!("partidas_{player}.json"))
}

pub fn known(player: &str) -> Vec<Past> {
    whole(player).into_iter().map(|m| m.past).collect()
}

/// The scoreboard of the ten in the match of this date (ms), as Steam's page had it.
pub fn board(player: &str, date: i64) -> Vec<Player> {
    let seats = whole(player).into_iter().find(|m| m.past.date / 1000 == date / 1000).and_then(|m| m.players).unwrap_or_default();
    seats.into_iter().map(|s| Player { me: s.id == player, id: s.id, name: s.name, mine: s.mine, kills: s.kills, assists: Some(s.assists), deaths: s.deaths, hs: Some(s.hs as f64), ..Default::default() }).collect()
}

fn whole(player: &str) -> Vec<Whole> {
    std::fs::read_to_string(file(player)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn complete(m: &Whole) -> bool {
    m.players.as_ref().is_some_and(|p| [true, false].iter().all(|team| p.iter().filter(|s| s.mine == *team).count() >= 5))
}

/// Backfill every missing scoreboard once, including holes behind a complete recent match.
fn since(old: &[Whole]) -> i64 {
    old.iter().find(|m| !m.tried && !complete(m)).map_or_else(
        || old.last().map_or(0, |m| m.past.date),
        |m| m.past.date.saturating_sub(1),
    )
}

/// Steam may forget old matches, so the ones already kept stay. `new` goes back to `since(old)`, so no scoreboard is left to look for.
fn merge(old: Vec<Whole>, new: Vec<Whole>) -> Vec<Whole> {
    let mut kept: BTreeMap<_, _> = old.into_iter().map(|m| (m.past.date, m)).collect();
    for mut m in new {
        m.past.map = map_name(&m.past.map);
        if let Some(previous) = kept.get(&m.past.date) {
            let before = previous.players.as_deref().unwrap_or_default();
            let after = m.players.as_deref().unwrap_or_default();
            if after.len() < before.len() || before.iter().any(|s| !s.id.is_empty() && !after.iter().any(|a| a.id == s.id)) {
                continue;
            }
            if m.past.seconds == 0 { m.past.seconds = previous.past.seconds; }
            if let Some(players) = &mut m.players {
                for p in players.iter_mut().filter(|p| !p.id.is_empty() && p.name.trim().is_empty()) {
                    if let Some(old) = before.iter().find(|s| s.id == p.id) { p.name.clone_from(&old.name) }
                }
            }
        }
        kept.insert(m.past.date, m);
    }
    kept.into_values().map(|m| Whole { tried: !complete(&m), ..m }).collect()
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
    let old = whole(&me);
    let since = since(&old);
    let site = site();
    let url: tauri::Url = format!("{site}/my/gcpd/730/?l=english&tab=matchhistorypremier").parse().map_err(err)?;
    let script = include_str!("history.js").replace("\"PT\"", &crate::lang::pt().to_string()).replace("SITE", &format!("{site:?}")).replace("SINCE", &since.to_string());
    let w = WebviewWindowBuilder::new(handle, WINDOW, WebviewUrl::External(url.clone())).title(tr!("Sign in to Steam", "Entrar na Steam")).inner_size(980.0, 760.0)
        .center().visible(false).build().map_err(err)?;
    let saved = follow(handle, &w, &url, &script, &me).and_then(|new| write_atomic(&file(&me), &serde_json::to_string(&merge(old, new)).map_err(err)?));
    let _ = w.destroy();
    saved
}

fn follow(handle: &AppHandle, w: &WebviewWindow, url: &tauri::Url, script: &str, me: &str) -> Res<Vec<Whole>> {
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
        let m = |date, map: &str| Whole { past: Past { date, premier: true, map: map.into(), score: (13, 5), kills: 1, assists: 0, deaths: 0, mvps: 0, hs: 0, seconds: 0 }, players: None, tried: false };
        let all = merge(vec![m(1, "Nuke"), m(2, "Mirage")], vec![m(3, "Dust II"), m(2, "Mirage"), m(4, "de_ancient")]);
        assert_eq!(all.iter().map(|m| (m.past.date, m.past.map.as_str())).collect::<Vec<_>>(), [(1, "Nuke"), (2, "Mirage"), (3, "Dust2"), (4, "Ancient")]);
        // The file of a version that kept only my line, and one with the ten.
        let old = serde_json::to_string(&all[0].past).unwrap();
        assert_eq!(serde_json::from_str::<Whole>(&old).unwrap().players, None);
        let ten = Whole { players: Some(vec![Seat { id: "7".into(), name: "a".into(), mine: true, kills: 9, assists: 1, deaths: 2, hs: 50 }]), ..all[0].clone() };
        assert_eq!(serde_json::from_str::<Whole>(&serde_json::to_string(&ten).unwrap()).unwrap(), ten);
    }

    #[test]
    fn incomplete_scoreboards_do_not_replace_or_hide_complete_ones() {
        let game = |date, n| Whole {
            past: Past { date, premier: true, map: "Nuke".into(), score: (13, 5), kills: 1, assists: 0, deaths: 0, mvps: 0, hs: 0, seconds: 1200 },
            players: Some((0..n).map(|i| Seat { id: i.to_string(), name: "A".into(), mine: i < 5, kills: 1, assists: 0, deaths: 0, hs: 0 }).collect()),
            tried: false,
        };
        let full = game(2000, 10);
        assert_eq!(since(std::slice::from_ref(&full)), 2000);
        assert!(since(&[game(1000, 0), full.clone()]) < 1000);
        assert!(since(&[game(1000, 9), full.clone()]) < 1000);
        // Steam no longer lists it, or lists it with nine: it is not looked for again.
        for again in [vec![], vec![game(1000, 9)]] {
            assert_eq!(since(&merge(vec![game(1000, 9), full.clone()], again)), 2000);
        }
        let mut blank = full.clone();
        blank.past.seconds = 0;
        blank.players.as_mut().unwrap()[0].name.clear();
        assert_eq!(merge(vec![full.clone()], vec![game(2000, 8), blank]), [full]);
    }
}

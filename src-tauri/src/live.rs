//! What is happening in the match right now, sent by CS2 itself: Game State Integration, Valve's official way for
//! programs to follow a match. CS2 reads the small .cfg written here when it opens and posts JSON to this PC only.
use crate::config::{app_dir, err, write_atomic, Res};
use serde::Serialize;
use serde_json::Value;
use std::hash::{BuildHasher, Hasher};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::Path;

const CFG: &str = "gamestate_integration_cs2highlights.cfg";
const PORT: u16 = 38217;

/// My numbers stay the last ones known while I am dead and CS2 reports whoever I am watching.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Live {
    pub map: String, // empty: in the menu
    pub workshop: bool, // a map of the Workshop
    pub mode: String,
    pub phase: String, // of the match: warmup, live, intermission, gameover
    pub round: String, // freezetime, live, over
    pub ct: i64,
    pub t: i64,
    pub side: String, // CT, T
    pub kills: i64,
    pub deaths: i64,
    pub assists: i64,
    pub knife: bool, // in my hand
}

impl Live {
    pub fn next(&self, v: &Value) -> Self {
        let text = |p: &str| v.pointer(p).and_then(Value::as_str).unwrap_or_default().to_string();
        let num = |p: &str, old: i64| v.pointer(p).and_then(Value::as_i64).unwrap_or(old);
        let full = text("/map/name"); // workshop/<id>/<name>
        let map = full.rsplit('/').next().unwrap_or_default().to_string();
        if map.is_empty() {
            return Self::default();
        }
        let old = if map == self.map { self.clone() } else { Self::default() };
        let mut new = Self { map, workshop: full.starts_with("workshop/"), mode: text("/map/mode"), phase: text("/map/phase"), round: text("/round/phase"), ct: num("/map/team_ct/score", 0), t: num("/map/team_t/score", 0), ..old };
        if text("/player/steamid") == text("/provider/steamid") && v.pointer("/player/match_stats").is_some() {
            new.side = text("/player/team");
            new.kills = num("/player/match_stats/kills", new.kills);
            new.deaths = num("/player/match_stats/deaths", new.deaths);
            new.assists = num("/player/match_stats/assists", new.assists);
            let weapons = v.pointer("/player/weapons").and_then(Value::as_object);
            new.knife = weapons.is_some_and(|w| w.values().any(|w| w["type"] == "Knife" && w["state"] == "active"));
        }
        new
    }

    /// "9 x 11", mine first.
    pub fn score(&self) -> String {
        let (a, b) = if self.side == "T" { (self.t, self.ct) } else { (self.ct, self.t) };
        format!("{a} x {b}")
    }
}

/// Keeps other programs and web pages of this PC from posting false matches.
fn token() -> Res<String> {
    let file = app_dir().join("live_token");
    if let Ok(t) = std::fs::read_to_string(&file) {
        return Ok(t);
    }
    let random = || std::collections::hash_map::RandomState::new().build_hasher().finish();
    let t = format!("{:016x}{:016x}", random(), random());
    write_atomic(&file, &t)?;
    Ok(t)
}

/// Writes (or removes) the file that makes CS2 report the match. CS2 only reads it when it opens.
pub fn install(cs2: &Path, on: bool) -> Res<()> {
    let file = cs2.join(r"game\csgo\cfg").join(CFG);
    if !on {
        return if file.exists() { std::fs::remove_file(&file).map_err(err) } else { Ok(()) };
    }
    let text = format!(
        "\"CS2 Highlights\"\n{{\n  \"uri\" \"http://127.0.0.1:{PORT}\"\n  \"timeout\" \"2.0\"\n  \"buffer\" \"0.1\"\n  \"throttle\" \"0.1\"\n  \"heartbeat\" \"10.0\"\n  \
         \"auth\" {{ \"token\" \"{}\" }}\n  \"data\"\n  {{\n    \"provider\" \"1\"\n    \"map\" \"1\"\n    \"round\" \"1\"\n    \"player_id\" \"1\"\n    \
         \"player_state\" \"1\"\n    \"player_weapons\" \"1\"\n    \"player_match_stats\" \"1\"\n  }}\n}}\n", token()?
    );
    if std::fs::read_to_string(&file).is_ok_and(|old| old == text) {
        return Ok(());
    }
    std::fs::write(&file, text).map_err(|e| t!("Could not set CS2 up to report the score: {e}", "Não consegui preparar o CS2 para informar o placar: {e}"))
}

/// Calls `heard` with everything CS2 posts. Runs forever on its own thread.
pub fn listen(heard: impl Fn(Value) + Send + 'static) -> Res<()> {
    let server = TcpListener::bind(("127.0.0.1", PORT)).map_err(|e| t!("Port {PORT} is already used by another program: {e}", "A porta {PORT} já está em uso por outro programa: {e}"))?;
    let token = token()?;
    std::thread::spawn(move || {
        for stream in server.incoming().flatten() {
            let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(1)));
            let Some(v) = read(&stream) else { continue };
            let _ = (&stream).write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            if v.pointer("/auth/token").and_then(Value::as_str) == Some(&token) {
                heard(v);
            }
        }
    });
    Ok(())
}

fn read(stream: &std::net::TcpStream) -> Option<Value> {
    let mut from = BufReader::new(stream.take(1 << 20));
    let mut size = 0;
    loop {
        let mut line = String::new();
        if from.read_line(&mut line).ok()? == 0 {
            return None;
        }
        if line.trim().is_empty() {
            break;
        }
        if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            size = n.trim().parse().ok()?;
        }
    }
    let mut body = vec![0; std::cmp::min(size, 1 << 20)];
    from.read_exact(&mut body).ok()?;
    serde_json::from_slice(&body).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn follows_me_and_not_who_i_watch() {
        let post = |id: &str, kills: i64| json!({ "provider": { "steamid": "1" }, "map": { "name": "de_dust2", "mode": "competitive", "phase": "live", "team_ct": { "score": 9 }, "team_t": { "score": 11 } },
            "round": { "phase": "live" }, "player": { "steamid": id, "team": "T", "match_stats": { "kills": kills, "deaths": 2 }, "weapons": { "weapon_0": { "type": "Knife", "state": "active" } } } });
        let a = Live::default().next(&post("1", 5));
        assert_eq!((a.kills, a.deaths, a.knife, a.score().as_str()), (5, 2, true, "11 x 9"));
        assert_eq!(a.next(&post("2", 20)).kills, 5);
        let aim = a.next(&json!({ "map": { "name": "workshop/3070244462/aim_botz", "mode": "casual" } }));
        assert_eq!((aim.map.as_str(), aim.workshop, a.workshop), ("aim_botz", true, false));
        assert_eq!(a.next(&json!({ "provider": { "steamid": "1" } })), Live::default());
    }
}

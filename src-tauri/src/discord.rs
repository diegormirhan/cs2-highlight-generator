//! Status shown on Discord (Rich Presence), through the pipe the Discord program opens on this PC.
use crate::config::{err, Res};
use crate::live::Live;
use crate::plan::map_name;
use serde_json::{json, Value};
use std::fs::File;
use std::io::{Read, Write};

/// "Clipping with CS2", the application whose name and picture Discord shows. It is public: anyone who sees the status has it.
pub const ID: &str = "1582828736179478672";

pub struct Discord {
    pipe: File,
    count: u32,
    pub id: String,
}

impl Discord {
    pub fn connect(id: &str) -> Res<Self> {
        let pipe = (0..10).find_map(|n| File::options().read(true).write(true).open(format!(r"\\.\pipe\discord-ipc-{n}")).ok()).ok_or(tr!("Discord is not open.", "O Discord não está aberto."))?;
        let mut me = Self { pipe, count: 0, id: id.into() };
        let hello = me.talk(0, json!({ "v": 1, "client_id": id }))?;
        if hello["evt"] != "READY" {
            return Err(t!("Discord did not accept the application ID: {}", "O Discord não aceitou o ID do aplicativo: {}", hello["message"].as_str().unwrap_or(tr!("check the number", "confira o número"))));
        }
        Ok(me)
    }

    /// None takes the status away.
    pub fn show(&mut self, activity: Option<Value>) -> Res<()> {
        self.count += 1;
        let answer = self.talk(1, json!({ "cmd": "SET_ACTIVITY", "nonce": self.count.to_string(), "args": { "pid": std::process::id(), "activity": activity } }))?;
        if answer["evt"] == "ERROR" { Err(format!("Discord: {}", answer["data"]["message"].as_str().unwrap_or("error"))) } else { Ok(()) }
    }

    fn talk(&mut self, op: u32, body: Value) -> Res<Value> {
        self.send(op, &serde_json::to_vec(&body).map_err(err)?)?;
        loop {
            let mut head = [0; 8];
            self.pipe.read_exact(&mut head).map_err(err)?;
            let (op, size) = (u32::from_le_bytes(head[..4].try_into().unwrap()), u32::from_le_bytes(head[4..].try_into().unwrap()));
            let mut body = vec![0; size.min(1 << 20) as usize];
            self.pipe.read_exact(&mut body).map_err(err)?;
            if op != 3 {
                return serde_json::from_slice(&body).map_err(err);
            }
            self.send(4, &body)?; // ping
        }
    }

    fn send(&mut self, op: u32, body: &[u8]) -> Res<()> {
        let all = [&op.to_le_bytes()[..], &(body.len() as u32).to_le_bytes(), body].concat();
        self.pipe.write_all(&all).map_err(err)
    }
}

/// The modes as CS2 names them: in its reports, in English (also on Steam) and in Portuguese.
const MODES: [(&str, &str, &str); 11] = [
    ("", "Premier", "Premier"), // CS2 reports it as competitive
    ("competitive", "Competitive", "Competitivo"),
    ("scrimcomp2v2", "Wingman", "Braço Direito"),
    ("casual", "Casual", "Casual"),
    ("deathmatch", "Deathmatch", "Mata-mata"),
    ("gungameprogressive", "Arms Race", "Corrida Armada"),
    ("gungametrbomb", "Demolition", "Demolição"),
    ("retakes", "Retakes", "Retomada"),
    ("skirmish", "War Games", "Jogos de Guerra"),
    ("training", "Training", "Treinamento"),
    ("custom", "Custom", "Personalizado"),
];

/// `steam`: what Steam shows my friends (presence.rs), some seconds late. `since`: when this match (or the game) started,
/// in seconds since 1970.
pub fn activity(live: &Live, steam: &str, since: i64) -> Value {
    let label = |m: &(&'static str, &'static str, &'static str)| if crate::lang::pt() { m.2 } else { m.1 };
    let named = |english: &str| MODES.iter().find(|m| m.1 == english).map_or("", label);
    let join = |all: &[&str]| all.iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" · ");
    let times = json!({ "start": since });
    if live.map.is_empty() {
        let details = match steam.strip_prefix("In Lobby - ") {
            Some(mode) => join(&[tr!("In a lobby", "Em lobby"), named(mode)]),
            None if steam == "Watching a Match" => tr!("Watching a match", "Assistindo a uma partida").into(),
            None => tr!("In the menu", "No menu").into(),
        };
        return json!({ "details": details, "timestamps": times });
    }
    let premier = live.mode == "competitive" && steam.starts_with("Premier - ");
    let mode = if premier { "Premier" } else { MODES.iter().find(|m| m.0 == live.mode).map_or("", label) };
    let score = match live.phase.as_str() {
        "warmup" => tr!("Warmup", "Aquecimento").into(),
        _ if live.mode == "deathmatch" => String::new(), // it has none
        "intermission" => t!("{} (halftime)", "{} (intervalo)", live.score()),
        "gameover" => t!("{} (match over)", "{} (fim de partida)", live.score()),
        _ => live.score(),
    };
    let place = if live.workshop || steam.contains(" - Workshop map") { tr!("Workshop map", "Mapa da Oficina") } else { "" };
    let plural = |n: i64, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    let mine = [plural(live.kills, "kill", "kills"), plural(live.deaths, tr!("death", "morte"), tr!("deaths", "mortes")), plural(live.assists, tr!("assist", "assistência"), tr!("assists", "assistências"))].join(" · ");
    json!({ "details": join(&[mode, place, &map_name(&live.map), &score]), "state": mine, "timestamps": times })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_where_i_am() {
        let live = Live { map: "de_dust2".into(), mode: "competitive".into(), phase: "live".into(), ct: 9, t: 11, side: "T".into(), kills: 18, deaths: 1, ..Default::default() };
        let say = |live: &Live, steam: &str| activity(live, steam, 5)["details"].as_str().unwrap().to_string();
        assert_eq!(activity(&live, "", 5)["state"], "18 kills · 1 death · 0 assists");
        assert_eq!(say(&live, "Competitive - Dust II [ 9 : 11 ]"), "Competitive · Dust2 · 11 x 9");
        assert_eq!(say(&live, "Premier - Dust II [ 9 : 11 ]"), "Premier · Dust2 · 11 x 9");
        assert_eq!(say(&Live { phase: "intermission".into(), ..live.clone() }, ""), "Competitive · Dust2 · 11 x 9 (halftime)");
        assert_eq!(say(&Live { mode: "deathmatch".into(), ..live.clone() }, "Premier - Dust II"), "Deathmatch · Dust2"); // Steam is late
        assert_eq!(say(&Live { map: "aim_botz".into(), workshop: true, mode: "custom".into(), phase: "warmup".into(), ..live }, ""), "Custom · Workshop map · Aim Botz · Warmup");
        let menu = Live::default();
        assert_eq!(say(&menu, "In Lobby - Premier"), "In a lobby · Premier");
        assert_eq!(say(&menu, "In Lobby - Something new"), "In a lobby");
        assert_eq!(say(&menu, "Watching a Match"), "Watching a match");
        assert_eq!(say(&menu, "Playing Counter-Strike 2") + &say(&menu, "Premier - Dust II [ 13 : 9 ]") + &say(&menu, ""), "In the menuIn the menuIn the menu");
    }
}

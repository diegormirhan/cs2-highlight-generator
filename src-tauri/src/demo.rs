//! Demo analysis on top of demoparser (MIT, vendored in vendor/parser).
//! All ticks are *demo* ticks: the unit demo_gototick and HLAE's mirv_cmd addAtTick use.
use crate::config::{err, Res};
use ahash::AHashMap;
use parser::first_pass::parser_settings::{rm_user_friendly_names, ParserInputs};
use parser::parse_demo::{DemoOutput, Parser, ParsingMode};
use parser::second_pass::game_events::GameEvent;
use parser::second_pass::parser_settings::create_huffman_lookup_table;
use parser::second_pass::variants::{VarVec, Variant};
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::Path;
use crate::file_cache::{cached, FileCache};
use std::sync::{LazyLock, Mutex};

pub const TICKRATE: i32 = 64; // shortcut: CS2 servers are 64-tick; read from the demo if Valve ever changes it

static HUFFMAN: LazyLock<Vec<(u8, u8)>> = LazyLock::new(create_huffman_lookup_table);

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Kill {
    pub tick: i32,
    pub round: i32, // 1-based
    pub victim: String,
    pub victim_slot: i32, // spectate with `spec_player <slot + 1>`
    pub my_slot: i32,
    pub weapon: String,
    pub headshot: bool,
    pub wallbang: bool,
    pub thrusmoke: bool,
    pub noscope: bool,
    pub attackerblind: bool,
    pub inair: bool,
    pub opening: bool, // first death of the round
    pub swing: f64,    // how much it raised my team's chance of winning the round (0 to 1)
    pub hp: i32,       // mine at that moment
    pub gear: (i32, i32), // value of my equipment and of the victim's
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Round {
    pub num: i32,
    pub reset: i32, // the round before it leaves the screen
    pub start: i32, // freeze time end
    pub end: i32,   // round_end
    pub winner: String, // "T" / "CT"
    pub my_slot: Option<i32>,
    pub my_death: Option<i32>,
    pub fallback_slot: Option<i32>, // teammate to spectate after I die: alive long enough to be worth it
    pub clutch: i32, // `alone`, if I killed them all and we won; else 0
    pub alone: i32, // enemies left when I was the last one alive
    pub alone_at: i32, // when my last teammate died and it became 1 against `alone`
    pub won: bool,
    pub tight: bool, // decides the match, or is late in a close one
    pub kills: Vec<Kill>,
}

impl Round {
    /// The enemies of a clutch, only if none was left: one that the bomb won, with an enemy alive, is no play to show.
    fn finished(&self) -> i32 {
        let mine = self.kills.iter().filter(|k| (self.alone_at..=self.end).contains(&k.tick)).count() as i32;
        if self.won && mine >= self.alone { self.alone } else { 0 }
    }
    /// "ACE", "4K", "3K", "2K" or "".
    pub fn multi(&self) -> &'static str {
        ["", "", "2K", "3K", "4K", "ACE"][self.kills.len().min(5)]
    }
    /// Multikill / clutch tag shown in overlays and used by the "only highlights" filter.
    pub fn label(&self) -> String {
        let clutch = if self.clutch > 0 { format!("CLUTCH 1v{}", self.clutch) } else { String::new() };
        [self.multi().to_string(), clutch].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ")
    }
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Info {
    pub maps: Vec<String>, // one per match: see `join`
    pub me_id: String, // steamid64
    pub me_name: String,
    pub kills: Vec<Kill>,
    pub rounds: BTreeMap<i32, Round>,
    pub over: Vec<i32>, // the end-of-match screen opens
    pub blinds: Vec<(i32, i32, i32)>, // flashed players: (from tick, to tick, slot)
}

/// In several matches joined, match n (from 0) has its rounds after n * ROUNDS and its ticks after n * TICKS.
pub const ROUNDS: i32 = 1000;
pub const TICKS: i32 = 10_000_000; // 43 hours; room for 200 matches

/// Several matches as one, in the order given. A single one stays as it is.
pub fn join(matches: Vec<Info>) -> Info {
    if matches.len() == 1 { return matches.into_iter().next().unwrap() }
    let mut all = Info::default();
    for (n, m) in matches.into_iter().enumerate() {
        let (r, t) = (n as i32 * ROUNDS, n as i32 * TICKS);
        let kill = |k: Kill| Kill { tick: k.tick + t, round: k.round + r, ..k };
        all.kills.extend(m.kills.into_iter().map(kill));
        all.rounds.extend(m.rounds.into_iter().map(|(num, rd)| (num + r, Round {
            num: rd.num + r, reset: rd.reset + t, start: rd.start + t, end: rd.end + t, my_death: rd.my_death.map(|d| d + t), alone_at: if rd.alone_at > 0 { rd.alone_at + t } else { 0 },
            kills: rd.kills.into_iter().map(kill).collect(), ..rd
        })));
        all.over.extend(m.over.into_iter().map(|o| o + t));
        all.blinds.extend(m.blinds.into_iter().map(|b| (b.0 + t, b.1 + t, b.2)));
        all.maps.extend(m.maps);
        (all.me_id, all.me_name) = (m.me_id, m.me_name);
    }
    all
}

#[derive(Clone, Debug, Serialize)]
pub struct Summary {
    pub map: String,
    pub score: String, // CT x T at the end of the match
    pub duration: f64,
    pub rounds: usize,
}

/// Chance of winning a round with `mine` against `theirs` alive: the square law of fights, where each extra gun counts
/// double. A planted bomb helps the side that planted it (`bomb`: 1 mine, -1 theirs, 0 none).
fn chance(mine: usize, theirs: usize, bomb: i32) -> f64 {
    let (a, b) = ((mine * mine) as f64 * if bomb > 0 { 1.6 } else { 1.0 }, (theirs * theirs) as f64 * if bomb < 0 { 1.6 } else { 1.0 });
    if a + b == 0.0 { 0.5 } else { a / (a + b) }
}

fn team(n: i64) -> &'static str {
    match n { 2 => "T", 3 => "CT", _ => "" }
}

fn int(v: &Variant) -> Option<i64> {
    Some(match v {
        Variant::I32(x) => *x as i64,
        Variant::U32(x) => *x as i64,
        Variant::U64(x) => *x as i64,
        Variant::F32(x) => *x as i64,
        Variant::Bool(x) => *x as i64,
        Variant::String(x) => x.parse().ok()?,
        _ => return None,
    })
}

pub struct Event<'a>(pub &'a GameEvent);

impl Event<'_> {
    pub fn opposing_teams(&self) -> bool {
        matches!((self.int("attacker_team_num"), self.int("user_team_num")), (2, 3) | (3, 2))
    }
    pub fn get(&self, name: &str) -> Option<&Variant> {
        self.0.fields.iter().find(|f| f.name == name)?.data.as_ref()
    }
    pub fn int(&self, name: &str) -> i64 {
        self.get(name).and_then(int).unwrap_or(-1)
    }
    pub fn float(&self, name: &str) -> f64 {
        match self.get(name) { Some(Variant::F32(x)) => *x as f64, _ => 0.0 }
    }
    pub fn is(&self, name: &str) -> bool {
        self.int(name) > 0
    }
    pub fn str(&self, name: &str) -> String {
        match self.get(name) {
            Some(Variant::String(s)) => s.clone(),
            Some(v) => int(v).map(|x| x.to_string()).unwrap_or_default(),
            None => String::new(),
        }
    }
}

/// A numeric column as integers.
fn ints(v: &VarVec) -> Vec<Option<i64>> {
    match v {
        VarVec::I32(x) => x.iter().map(|x| x.map(|x| x as i64)).collect(),
        VarVec::U32(x) => x.iter().map(|x| x.map(|x| x as i64)).collect(),
        VarVec::U64(x) => x.iter().map(|x| x.map(|x| x as i64)).collect(),
        VarVec::F32(x) => x.iter().map(|x| x.map(|x| x as i64)).collect(),
        VarVec::Bool(x) => x.iter().map(|x| x.map(|x| x as i64)).collect(),
        _ => vec![],
    }
}

#[derive(Default)]
pub struct Query<'a> {
    pub events: &'a [&'a str],
    pub player: &'a [&'a str],
    pub other: &'a [&'a str],
    pub ticks: Vec<i32>,
    pub flights: bool, // at `ticks`, the grenades in the air (x, y, z) instead of the players
}

/// One pass over the demo. The parser may panic on damaged files: that becomes an error, not a crash.
pub fn scan(path: &Path, q: Query) -> Res<DemoOutput> {
    let bad = |e: String| {
        t!("Could not read {} (damaged, or from an incompatible version): {e}", "Não consegui ler {} (corrompida ou de versão incompatível): {e}", path.file_name().unwrap_or_default().to_string_lossy())
    };
    let file = std::fs::File::open(path).map_err(|e| bad(err(e)))?;
    let bytes = unsafe { memmap2::Mmap::map(&file) }.map_err(|e| bad(err(e)))?;
    let own = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let (player, other) = (own(q.player), own(q.other));
    let real_player = rm_user_friendly_names(&player).map_err(|e| bad(err(e)))?;
    let real_other = rm_user_friendly_names(&other).map_err(|e| bad(err(e)))?;
    let names: AHashMap<_, _> = real_player.iter().cloned().zip(player).chain(real_other.iter().cloned().zip(other)).collect();
    let input = ParserInputs {
        real_name_to_og_name: names,
        wanted_players: vec![],
        wanted_player_props: real_player,
        wanted_other_props: real_other,
        wanted_prop_states: AHashMap::default(),
        wanted_events: own(q.events),
        parse_ents: !(q.events.is_empty() && q.ticks.is_empty()),
        wanted_ticks: q.ticks,
        parse_projectiles: q.flights,
        parse_grenades: false,
        parse_weapons: false,
        vector_props_as_lists: false,
        only_header: true,
        only_convars: false,
        huffman_lookup_table: &HUFFMAN,
        order_by_steamid: false,
        list_props: false,
        fallback_bytes: None,
    };
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| Parser::new(input, ParsingMode::Normal).parse_demo(&bytes)))
        .map_err(|_| bad(tr!("invalid data", "dados inválidos").into()))?
        .map_err(|e| bad(err(e)))
}

/// Rows of a tick query: one Vec per wanted column, in `cols` order.
pub fn rows(out: &DemoOutput, cols: &[&str]) -> Vec<Vec<Option<i64>>> {
    let data: Vec<Vec<Option<i64>>> = cols.iter().map(|c| {
        let p = out.prop_controller.prop_infos.iter().find(|p| p.prop_friendly_name == *c)?;
        out.df.get(&p.id)?.data.as_ref().map(ints)
    }).map(Option::unwrap_or_default).collect();
    let n = data.iter().map(Vec::len).max().unwrap_or(0);
    (0..n).map(|i| data.iter().map(|d| d.get(i).copied().flatten()).collect()).collect()
}

/// Whole numbers in lists, one list per row: what `rows` leaves out.
fn lists(out: &DemoOutput, col: &str) -> Vec<Vec<u32>> {
    let p = out.prop_controller.prop_infos.iter().find(|p| p.prop_friendly_name == col);
    match p.and_then(|p| out.df.get(&p.id)?.data.as_ref()) { Some(VarVec::U32Vec(x)) => x.clone(), _ => vec![] }
}

/// What the numbers of a match are counted from (stats.rs, rating.rs, report.rs), read once for all of them.
#[derive(Default)]
pub struct Match {
    pub events: Vec<GameEvent>, // in order, without the warmup
    pub map: String,
    pub people: Vec<(String, String)>, // steamid64, name
    pub freezes: Vec<i32>, // end of each freeze time
    pub rows: Vec<Vec<Option<i64>>>, // `Match::COLS` of every player, `STEP` by `STEP` in each round, and a second after the last one
    pub bags: Vec<Vec<u32>>, // what each of them carries, by the number of the item
}

impl Match {
    pub const COLS: [&str; 14] = ["tick", "steamid", "team_num", "is_alive", "current_equip_value", "mvps", "X", "Y", "user_id", "Z", "yaw", "health", "armor_value", "item_def_idx"]; // the last one: of what is in their hands
    pub const STEP: usize = TICKRATE as usize / 4;

    pub fn events(&self) -> Vec<Event<'_>> {
        self.events.iter().map(Event).collect()
    }
}

pub fn whole(path: &Path) -> Res<Match> {
    let out = scan(path, Query {
        events: &["player_hurt", "player_death", "player_blind", "weapon_fire", "rank_update", "round_start", "round_freeze_end", "round_end", "bomb_planted", "bomb_defused", "bomb_exploded",
            "flashbang_detonate", "hegrenade_detonate", "smokegrenade_detonate", "decoy_started", "inferno_startburn", "smokegrenade_expired", "inferno_expire"],
        player: &["user_id", "team_num", "active_weapon_name", "current_equip_value", "health", "X", "Y", "Z"],
        other: &["total_rounds_played", "is_warmup_period"],
        ..Default::default()
    })?;
    let people = match roster(&out) { r if r.is_empty() => players(path)?, r => r };
    let mut m = Match { map: header(&out, "map_name"), people, events: out.game_events, ..Default::default() };
    m.events.retain(|e| !Event(e).is("is_warmup_period"));
    m.events.sort_by_key(|e| e.tick);
    let of = |name| m.events.iter().filter(|e| e.name == name).map(|e| e.tick).collect::<Vec<_>>();
    let (mut freezes, ends) = (of("round_freeze_end"), of("round_end"));
    freezes.dedup();
    let Some(last) = ends.last().filter(|_| !freezes.is_empty()) else { return Ok(m) };
    let mut ticks: Vec<i32> = freezes.iter().filter_map(|f| Some((*f, *ends.iter().find(|e| *e > f)?))).flat_map(|(f, e)| (f..=e).step_by(Match::STEP)).collect();
    ticks.push(last + TICKRATE);
    let grid = scan(path, Query { player: &["team_num", "is_alive", "current_equip_value", "mvps", "X", "Y", "Z", "yaw", "health", "armor_value", "item_def_idx", "user_id", "inventory_as_ids"], ticks, ..Default::default() })?;
    (m.freezes, m.rows, m.bags) = (freezes, rows(&grid, &Match::COLS), lists(&grid, "inventory_as_ids"));
    Ok(m)
}

fn header(out: &DemoOutput, key: &str) -> String {
    out.header.as_ref().and_then(|h| h.get(key)).cloned().unwrap_or_default()
}

fn roster(out: &DemoOutput) -> Vec<(String, String)> {
    let list = if out.player_md.is_empty() { &out.roster } else { &out.player_md };
    list.iter().filter_map(|p| Some((p.steamid?.to_string(), p.name.clone().unwrap_or_default()))).collect()
}

/// Cheap info for the demo list.
pub fn summary(path: &Path) -> Res<Summary> {
    static CACHE: FileCache<Summary> = Mutex::new(Vec::new());
    cached(&CACHE, 16, path, "", || read_summary(path))
}

fn read_summary(path: &Path) -> Res<Summary> {
    let out = scan(path, Query { events: &["round_end"], ..Default::default() })?;
    let ends: Vec<i32> = out.game_events.iter().filter(|e| e.name == "round_end").map(|e| e.tick).collect();
    let last = ends.iter().copied().max().unwrap_or(0);
    let mut score = String::new();
    if last > 0 {
        let t = scan(path, Query { player: &["team_num", "team_rounds_total"], ticks: vec![last + 128], ..Default::default() })?;
        let best = |side| rows(&t, &["team_num", "team_rounds_total"]).iter()
            .filter(|r| r[0] == Some(side)).filter_map(|r| r[1]).max().unwrap_or(0);
        score = format!("{} x {}", best(3), best(2));
    }
    Ok(Summary { map: header(&out, "map_name"), score, duration: last as f64 / TICKRATE as f64, rounds: ends.len() })
}

/// [(steamid64, name)] for the player picker. A file cut before its end has no names.
pub fn players(path: &Path) -> Res<Vec<(String, String)>> {
    static CACHE: FileCache<Vec<(String, String)>> = Mutex::new(Vec::new());
    cached(&CACHE, 16, path, "", || Some(roster(&scan(path, Query::default())?)).filter(|r| !r.is_empty()).ok_or_else(|| incomplete(path)))
}

pub fn incomplete(path: &Path) -> String {
    t!("{} is incomplete or damaged. Download it again.", "{} está incompleta ou corrompida. Baixe de novo.", path.file_name().unwrap_or_default().to_string_lossy())
}

/// Full analysis from the point of view of steamid64 `me`.
pub fn parse(path: &Path, me: &str) -> Res<Info> {
    static CACHE: FileCache<Info> = Mutex::new(Vec::new());
    cached(&CACHE, 16, path, me, || analyze(path, me))
}

fn analyze(path: &Path, me: &str) -> Res<Info> {
    let out = scan(path, Query {
        events: &["player_death", "round_end", "round_freeze_end", "bomb_planted", "cs_win_panel_match", "round_start", "player_blind"],
        player: &["user_id", "team_num", "health", "current_equip_value"],
        other: &["total_rounds_played", "is_warmup_period"],
        ..Default::default()
    })?;
    let named = |n: &'static str| {
        let mut v: Vec<Event> = out.game_events.iter().filter(|e| e.name == n).map(Event).collect();
        v.sort_by_key(|e| e.0.tick);
        v
    };
    let people = match roster(&out) {
        r if r.is_empty() => players(path)?,
        r => r,
    };
    let me_name = people.iter().find(|p| p.0 == me).map(|p| p.1.clone())
        .ok_or(tr!("That player is not in this match. Choose another one from the list.", "Esse jogador não está nesta partida. Escolha outro na lista."))?;

    let mut freezes: Vec<i32> = named("round_freeze_end").iter().map(|e| e.0.tick).collect();
    freezes.dedup();
    let state = if freezes.is_empty() { vec![] } else {
        let t = scan(path, Query { player: &["team_num", "is_alive", "user_id"], ticks: freezes.clone(), ..Default::default() })?;
        rows(&t, &["tick", "steamid", "team_num", "is_alive", "user_id"])
    };

    let mut deaths = named("player_death");
    deaths.retain(|d| !d.is("is_warmup_period"));

    let resets: Vec<i32> = named("round_start").iter().map(|e| e.0.tick).collect();
    let mut rounds: BTreeMap<i32, Round> = named("round_end").iter().map(|e| {
        let num = e.int("round") as i32;
        let start = freezes.iter().copied().filter(|t| *t < e.0.tick).max().unwrap_or(0);
        let reset = resets.iter().copied().filter(|t| *t <= start).max().unwrap_or(start);
        (num, Round { num, reset, start, end: e.0.tick, winner: e.str("winner"), ..Default::default() })
    }).collect();

    let plants: Vec<i32> = named("bomb_planted").iter().map(|e| e.0.tick).collect();
    let mut facts: BTreeMap<i32, (bool, f64)> = BTreeMap::new(); // tick of a kill of mine -> (opening, swing)
    let mut wins = (0, 0); // mine, theirs
    let last = rounds.keys().max().copied().unwrap_or(0);
    let mut before = 0; // end of the round before: one that ends by a surrender in the freeze time has no start of its own
    for rd in rounds.values_mut() {
        // Who is alive, on which team, at freeze end: (steamid, team, slot).
        let start: Vec<(String, i64, i32)> = state.iter().filter_map(|r| {
            let (t, sid, side, alive, slot) = (r[0]?, r[1]? as u64, r[2]?, r[3]?, r[4]?);
            (t == rd.start as i64 && !team(side).is_empty() && alive > 0).then(|| (sid.to_string(), side, slot as i32))
        }).collect();
        let mine = start.iter().find(|p| p.0 == me);
        rd.my_slot = mine.map(|p| p.2);
        let side = mine.map(|p| p.1);

        let mut alive = start.clone();
        let mut last_seen: Vec<(i32, i32)> = vec![]; // (tick, slot) of each teammate's death
        let mut clutch = 0;
        let mut first = true;
        let count = |alive: &[(String, i64, i32)]| {
            let mine = alive.iter().filter(|p| Some(p.1) == side).count();
            (mine, alive.len() - mine)
        };
        for d in deaths.iter().filter(|d| d.0.tick >= rd.start && d.0.tick <= rd.end && d.0.tick > before) {
            let victim = d.str("user_steamid");
            if victim == me {
                rd.my_death = Some(d.0.tick);
            }
            let before = count(&alive);
            if let Some(i) = alive.iter().position(|p| p.0 == victim) {
                let p = alive.remove(i);
                if Some(p.1) == side && p.0 != me {
                    last_seen.push((d.0.tick, p.2));
                }
            }
            let after = count(&alive);
            if d.opposing_teams() && d.str("attacker_steamid") == me {
                let planted = plants.iter().any(|t| *t >= rd.start && *t <= d.0.tick);
                let bomb = if !planted { 0 } else if side == Some(2) { 1 } else { -1 };
                facts.insert(d.0.tick, (first, chance(after.0, after.1, bomb) - chance(before.0, before.1, bomb)));
            }
            if d.opposing_teams() { first = false; }
            let mates: Vec<_> = alive.iter().filter(|p| Some(p.1) == side).collect();
            if side.is_some() && clutch == 0 && mates.len() == 1 && mates[0].0 == me {
                clutch = alive.iter().filter(|p| Some(p.1) != side).count() as i32;
                rd.alone_at = d.0.tick;
            }
        }
        before = rd.end;
        rd.alone = clutch;
        if side.is_some_and(|s| team(s) == rd.winner) {
            rd.won = true;
        }
        let close = |(a, b): (i32, i32)| (a - b).abs() <= 2 && a + b >= 16;
        rd.tight = rd.num == last || close(wins);
        if rd.won { wins.0 += 1 } else { wins.1 += 1 }
        let survivor = start.iter().find(|p| Some(p.1) == side && p.0 != me && !last_seen.iter().any(|l| l.1 == p.2)).map(|p| p.2);
        rd.fallback_slot = survivor.or_else(|| outlives(&last_seen, rd.my_death));
    }

    // Teamkills and suicides are not highlights.
    let kills: Vec<Kill> = deaths.iter()
        .filter(|d| d.str("attacker_steamid") == me && d.str("user_steamid") != me
            && d.int("attacker_team_num") != d.int("user_team_num"))
        .map(|d| Kill {
            tick: d.0.tick,
            round: kill_round(&rounds, d.0.tick, d.int("total_rounds_played") as i32 + 1),
            victim: d.str("user_name"),
            victim_slot: d.int("user_user_id") as i32,
            my_slot: d.int("attacker_user_id") as i32,
            weapon: d.str("weapon"),
            headshot: d.is("headshot"),
            wallbang: d.is("penetrated"),
            thrusmoke: d.is("thrusmoke"),
            noscope: d.is("noscope"),
            attackerblind: d.is("attackerblind"),
            inair: d.is("attackerinair"),
            opening: facts.get(&d.0.tick).is_some_and(|f| f.0),
            swing: facts.get(&d.0.tick).map_or(0.0, |f| f.1),
            hp: d.int("attacker_health") as i32,
            gear: (d.int("attacker_current_equip_value") as i32, d.int("user_current_equip_value") as i32),
        }).collect();
    for k in &kills {
        if let Some(r) = rounds.get_mut(&k.round) {
            r.kills.push(k.clone());
        }
    }
    for r in rounds.values_mut() { r.clutch = r.finished() }
    // It opens the moment the last round ends, before its event.
    let over = named("cs_win_panel_match").last().and(rounds.values().last()).map(|r| r.end).into_iter().collect();
    let blinds = named("player_blind").iter().map(|e| {
        (e.0.tick, e.0.tick + (e.float("blind_duration") * TICKRATE as f64) as i32, e.int("user_user_id") as i32)
    }).collect();
    Ok(Info { maps: vec![header(&out, "map_name")], me_id: me.into(), me_name, kills, rounds, over, blinds })
}

/// The counter advances at round_end. A kill on that tick or in the seconds
/// after it still belongs to the same round, until the next round_start.
fn kill_round(rounds: &BTreeMap<i32, Round>, tick: i32, fallback: i32) -> i32 {
    // A surrender during freeze time may share the previous reset. Keep the first.
    rounds.values().filter(|r| r.reset <= tick).min_by_key(|r| tick - r.reset)
        .map_or(fallback, |r| r.num)
}

/// Of the teammates who died, (tick, slot), the last one, if still alive a second after the camera can leave me (2 s).
fn outlives(dead: &[(i32, i32)], my_death: Option<i32>) -> Option<i32> {
    dead.iter().filter(|l| my_death.is_some_and(|d| l.0 > d + 3 * TICKRATE)).max_by_key(|l| l.0).map(|l| l.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_camera_only_goes_to_a_teammate_who_is_alive() {
        let dead = [(1000, 4), (3000, 7), (2000, 5)];
        assert_eq!(outlives(&dead, Some(1500)), Some(7));
        assert_eq!(outlives(&dead, Some(2900)), None);
        assert_eq!(outlives(&dead, None), None);
    }

    #[test]
    fn a_kill_stays_in_its_round_until_the_next_reset() {
        let rounds = [(1, 10, 100), (2, 140, 220), (3, 140, 270)].map(|(num, reset, end)|
            (num, Round { num, reset, end, ..Default::default() })).into_iter().collect();
        for tick in [99, 100, 101, 139] {
            assert_eq!(kill_round(&rounds, tick, 2), 1);
        }
        assert_eq!(kill_round(&rounds, 140, 2), 2);
        assert_eq!(kill_round(&rounds, 220, 3), 2);
        assert_eq!(kill_round(&rounds, 5, 4), 4);
    }

    #[test]
    fn a_clutch_kills_everybody_left() {
        let round = |won, ticks: &[i32]| Round { won, alone: 2, alone_at: 100, end: 200, kills: ticks.iter().map(|t| Kill { tick: *t, ..Default::default() }).collect(), ..Default::default() }.finished();
        assert_eq!((round(true, &[50, 110, 120]), round(true, &[50, 110]), round(false, &[110, 120])), (2, 0, 0)); // the second one was won by the bomb
        assert_eq!((round(true, &[110, 200]), round(true, &[110, 201])), (2, 0)); // a kill after the bomb cannot win a clutch
        assert_eq!(Round { won: true, ..Default::default() }.finished(), 0);
    }
}

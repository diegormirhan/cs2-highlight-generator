//! The user's numbers: of the whole career, which Steam keeps, and of each match, counted from its demo.
//! Each of these is kept in `stats\<demo>.json`: it stays after the demo is deleted. The interface adds them up.
use crate::config::{app_dir, err, write_atomic, Res, Settings};
use crate::demo::{self, Event, TICKRATE};
use crate::{coach, history, matches, plan, rating, report, steam};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

const VERSION: u32 = 3; // changes with what is counted: older files are counted again
const TRADE: i32 = 5 * TICKRATE;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Weapon {
    pub kills: i32,
    pub headshots: i32,
    pub damage: i32,
    pub shots: i32,
    pub hits: i32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Stats {
    version: u32,
    pub player: String, // steamid64
    pub name: String,
    pub map: String,
    pub date: i64,         // ms
    pub score: (i32, i32), // mine first
    pub rounds: i32,       // the ones I played
    pub kills: i32,
    pub deaths: i32,
    pub assists: i32,
    pub headshots: i32,
    pub damage: i32,
    pub utility: i32, // damage with grenades
    pub flashed: i32, // enemies
    pub kast: i32,    // rounds with a kill, an assist, survived or traded
    pub openings: i32,
    pub opening_deaths: i32,
    pub trades: i32, // kills on who had just killed a teammate
    pub multi: [i32; 4], // 2K, 3K, 4K, ACE
    pub clutches: i32,
    pub clutches_lost: i32,
    pub wallbangs: i32,
    pub smokes: i32,
    pub shots: i32, // guns only
    pub hits: i32,
    pub head_hits: i32,
    #[serde(default)]
    pub rating: Option<f64>, // HLTV's 3.0. None: counted before it existed
    #[serde(default)]
    pub swing: f64,
    pub premier: Option<(i32, i32)>, // before and after the match
    pub weapons: BTreeMap<String, Weapon>,
}

pub fn grenade(weapon: &str) -> bool {
    ["hegrenade", "inferno", "molotov", "incgrenade", "flashbang", "smokegrenade", "decoy"].contains(&weapon)
}

pub fn gun(weapon: &str) -> bool {
    !grenade(weapon) && !weapon.contains("knife") && !["bayonet", "taser", "c4", "world", ""].contains(&weapon)
}

/// When a gun hurts, CS2 calls it by the one it was made from.
pub fn made_from(weapon: &str) -> &str {
    match weapon {
        "m4a1_silencer" => "m4a1",
        "usp_silencer" => "hkp2000",
        "cz75a" => "p250",
        "mp5sd" => "mp7",
        "revolver" => "deagle",
        w => w,
    }
}

pub fn name(e: &Event) -> String {
    let w = e.str("weapon");
    w.strip_prefix("weapon_").unwrap_or(&w).to_string()
}

pub fn count(m: &demo::Match, info: &demo::Info) -> Stats {
    let me = info.me_id.as_str();
    let mut events = m.events();
    events.retain(|e| e.0.name == "rank_update" || info.over.iter().all(|t| e.0.tick <= *t)); // leaving after the end "kills" me
    let of = |n: &'static str| events.iter().filter(move |e| e.0.name == n);
    let enemies = |e: &Event| e.int("attacker_team_num") != e.int("user_team_num");
    let mine = |e: &Event| e.str("attacker_steamid") == me && e.str("user_steamid") != me && enemies(e);

    let played: Vec<_> = info.rounds.values().filter(|r| r.my_slot.is_some()).collect();
    let mut s = Stats {
        version: VERSION,
        player: me.into(),
        name: info.me_name.clone(),
        map: plan::place(info),
        score: (played.iter().filter(|r| r.won).count() as i32, played.iter().filter(|r| !r.won).count() as i32),
        rounds: played.len() as i32,
        kills: info.kills.len() as i32,
        openings: info.kills.iter().filter(|k| k.opening).count() as i32,
        headshots: info.kills.iter().filter(|k| k.headshot).count() as i32,
        wallbangs: info.kills.iter().filter(|k| k.wallbang).count() as i32,
        smokes: info.kills.iter().filter(|k| k.thrusmoke).count() as i32,
        clutches: played.iter().filter(|r| r.clutch > 0).count() as i32,
        clutches_lost: played.iter().filter(|r| r.alone > 0 && !r.won).count() as i32,
        ..Default::default()
    };
    for r in &played {
        if r.kills.len() > 1 {
            s.multi[r.kills.len().min(5) - 2] += 1;
        }
    }
    for k in &info.kills {
        let w = s.weapons.entry(k.weapon.clone()).or_default();
        w.kills += 1;
        w.headshots += k.headshot as i32;
    }

    let deaths: Vec<&Event> = of("player_death").collect();
    s.deaths = deaths.iter().filter(|d| d.str("user_steamid") == me).count() as i32;
    let assisted = |d: &&&Event| d.str("assister_steamid") == me && d.int("assister_team_num") != d.int("user_team_num");
    s.assists = deaths.iter().filter(assisted).count() as i32;
    // `a` killed a teammate of who killed them, right after it.
    let avenges = |a: &Event, b: &Event| {
        let gap = a.0.tick - b.0.tick;
        (0..=TRADE).contains(&gap) && a.str("user_steamid") == b.str("attacker_steamid") && a.int("attacker_team_num") == b.int("user_team_num") && enemies(a) && enemies(b)
    };
    s.trades = deaths.iter().filter(|d| mine(d) && deaths.iter().any(|b| avenges(d, b))).count() as i32;
    let mut before = 0; // a surrender in the freeze time has the start of the round before it
    for r in &played {
        let here: Vec<_> = deaths.iter().filter(|d| (r.start.max(before + 1)..=r.end).contains(&d.0.tick)).collect();
        before = r.end;
        let died = here.iter().position(|d| d.str("user_steamid") == me);
        s.opening_deaths += here.iter().find(|d| d.opposing_teams()).is_some_and(|d| d.str("user_steamid") == me) as i32;
        let traded = died.is_some_and(|i| here.iter().any(|d| avenges(d, here[i])));
        s.kast += (died.is_none() || traded || r.kills.iter().any(|k| k.tick <= r.end) || here.iter().any(|d| assisted(d))) as i32;
    }

    // Damage beyond the health the victim had left doesn't count.
    let mut health: HashMap<String, i64> = HashMap::new();
    let mut bullets = HashSet::new(); // a shotgun hurts many times with one shot
    let mut fired: HashMap<String, String> = HashMap::new(); // my last shot with each kind of gun
    for e in events.iter() {
        if e.0.name == "round_freeze_end" { health.clear() } // who was hurt after the round ended is well again
        if e.0.name == "weapon_fire" && e.str("user_steamid") == me {
            let weapon = name(e);
            if gun(&weapon) {
                s.shots += 1;
                s.weapons.entry(weapon.clone()).or_default().shots += 1;
                fired.insert(made_from(&weapon).into(), weapon);
            }
        }
        if e.0.name != "player_hurt" {
            continue;
        }
        let left = health.entry(e.str("user_steamid")).or_insert(100);
        let damage = e.int("dmg_health").min(*left).max(0) as i32;
        *left = e.int("health").max(0);
        if !mine(e) {
            continue;
        }
        let weapon = name(e);
        let weapon = fired.get(&weapon).cloned().unwrap_or(weapon);
        s.damage += damage;
        if grenade(&weapon) {
            s.utility += damage;
        }
        if gun(&weapon) {
            let hit = bullets.insert(e.0.tick) as i32;
            s.hits += hit;
            s.head_hits += (hit > 0 && e.str("hitgroup") == "head") as i32;
            s.weapons.entry(weapon.clone()).or_default().hits += hit;
        }
        s.weapons.entry(weapon).or_default().damage += damage;
    }
    s.flashed = of("player_blind").filter(|e| mine(e)).count() as i32;
    s.premier = of("rank_update").find(|e| e.str("user_steamid") == me && e.int("rank_type_id") == matches::PREMIER as i64)
        .map(|e| (e.int("rank_old") as i32, e.int("rank_new") as i32)).filter(|r| r.1 > 0);
    if let Some(l) = rating::board(m).0.get(me) {
        (s.rating, s.swing) = (Some(l.rating), l.swing);
    }
    s.weapons = std::mem::take(&mut s.weapons).into_iter().map(|(w, n)| (plan::weapon_name(&w), n)).collect();
    s
}

fn folder() -> PathBuf {
    app_dir().join("stats")
}

/// The numbers of every match ever played, from the files where Steam keeps them on this PC: one names the numbers,
/// the other has the user's. Both are binary KeyValues.
#[derive(Serialize)]
pub struct Career {
    numbers: BTreeMap<String, i64>, // total_kills, total_deaths…
    weapons: BTreeMap<String, Weapon>,
}

enum Value {
    Node(BTreeMap<String, Value>),
    Text(String),
    Int(i64),
}

impl Value {
    fn at(&self, key: &str) -> Option<&Value> {
        if let Value::Node(n) = self { n.get(key) } else { None }
    }
}

fn key_values(from: &mut &[u8]) -> Option<BTreeMap<String, Value>> {
    fn bytes<'a>(from: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
        let (a, b) = from.split_at_checked(n)?;
        *from = b;
        Some(a)
    }
    fn text(from: &mut &[u8]) -> Option<String> {
        let end = from.iter().position(|b| *b == 0)?;
        let t = String::from_utf8_lossy(bytes(from, end)?).into_owned();
        bytes(from, 1)?;
        Some(t)
    }
    let mut out = BTreeMap::new();
    while let Some(kind) = bytes(from, 1) {
        if kind[0] == 8 {
            break;
        }
        let key = text(from)?;
        let value = match kind[0] {
            0 => Value::Node(key_values(from)?),
            1 => Value::Text(text(from)?),
            2 => Value::Int(i32::from_le_bytes(bytes(from, 4)?.try_into().ok()?) as i64),
            3 => Value::Int(f32::from_le_bytes(bytes(from, 4)?.try_into().ok()?) as i64),
            7 => Value::Int(i64::from_le_bytes(bytes(from, 8)?.try_into().ok()?)),
            _ => return None,
        };
        out.insert(key, value);
    }
    Some(out)
}

fn read_career(names: &[u8], mine: &[u8]) -> Option<Career> {
    let (names, mine) = (Value::Node(key_values(&mut &names[..])?), Value::Node(key_values(&mut &mine[..])?));
    let (Value::Node(names), mine) = (names.at("730")?.at("stats")?, mine.at("cache")?) else { return None };
    let numbers: BTreeMap<String, i64> = names.iter().filter_map(|(id, about)| match (about.at("name")?, mine.at(id)?.at("data")?) {
        (Value::Text(name), Value::Int(n)) if name.starts_with("total_") => Some((name.clone(), *n)),
        _ => None,
    }).collect();
    let of = |kind: &str, w: &str| numbers.get(&format!("total_{kind}_{w}")).copied().unwrap_or(0) as i32;
    // The total of shots that hit is wrong in Steam's file, so the interface adds these up.
    let weapons = numbers.keys().filter_map(|k| k.strip_prefix("total_shots_")).filter(|w| gun(w) && !["fired", "hit"].contains(w)).map(|w| {
        let name = match w { // these count the two versions together
            "m4a1" => tr!("M4A4 and M4A1-S", "M4A4 e M4A1-S").into(),
            "hkp2000" => tr!("USP-S and P2000", "USP-S e P2000").into(),
            w => plan::weapon_name(w),
        };
        (name, Weapon { kills: of("kills", w), shots: of("shots", w), hits: of("hits", w), ..Default::default() })
    }).collect();
    Some(Career { numbers, weapons })
}

fn career() -> Option<Career> {
    let dir = steam::find_steam().ok()?.join("appcache").join("stats");
    let mine = std::fs::read(dir.join(format!("UserGameStats_{}_730.bin", steam::my_account()))).ok()?;
    read_career(&std::fs::read(dir.join("UserGameStatsSchema_730.bin")).ok()?, &mine)
}

#[derive(Serialize)]
pub struct Known {
    career: Option<Career>,
    premier: Option<matches::Premier>,
    history: Vec<history::Past>, // from Steam's page
    recent: Vec<history::Past>,  // from Valve's match service
    matches: Vec<Stats>,   // oldest first
    missing: Vec<PathBuf>, // demos not counted yet
}

/// What was already counted for the account signed in to Steam.
pub fn known() -> Res<Known> {
    let me = steam::my_steamid64().ok_or(tr!("Open Steam with your account to see your numbers.", "Abra a Steam com a sua conta para ver seus números."))?;
    let mut matches = vec![];
    let mut done = HashSet::new();
    for f in std::fs::read_dir(folder()).into_iter().flatten().flatten() {
        let s = std::fs::read_to_string(f.path()).ok().and_then(|t| serde_json::from_str::<Stats>(&t).ok());
        if let Some(s) = s.filter(|s| s.version <= VERSION && s.player == me) {
            // Keep a previous result visible if its demo no longer exists.
            if s.version == VERSION && (s.rounds == 0 || s.rating.is_some() && report::ready(&f.path(), s.date, &me) && coach::done(&f.path(), &me)) {
                done.insert(f.file_name());
            }
            if s.rounds > 0 {
                matches.push(s);
            }
        }
    }
    matches.sort_by_key(|s| s.date);
    let demos = steam::find_cs2(&Settings::load().cs2_dir).map(|c| steam::list_demos(&steam::replays_dir(&c))).unwrap_or_default();
    let missing = demos.into_iter().filter(|d| !done.contains(&file(d).file_name().unwrap().to_os_string())).collect();
    Ok(Known { career: career(), premier: matches::premier(steam::my_account()), history: history::known(&me), recent: matches::recent(steam::my_account()), matches, missing })
}

fn file(demo: &Path) -> PathBuf {
    folder().join(format!("{}.json", demo.file_stem().unwrap_or_default().to_string_lossy()))
}

/// When the match was played, in ms.
pub fn date(demo: &Path) -> i64 {
    matches::info(demo, steam::my_account()).map(|m| m.date)
        .or_else(|| Some(chrono::DateTime::<chrono::Local>::from(demo.metadata().ok()?.modified().ok()?).timestamp_millis())).unwrap_or(0)
}

/// Counts one demo and keeps the result, with the report of its page. A match without the user is kept empty, so that it isn't read every time.
pub fn add(demo: &Path) -> Res<()> {
    let me = steam::my_steamid64().ok_or(tr!("Open Steam with your account to see your numbers.", "Abra a Steam com a sua conta para ver seus números."))?;
    let old = std::fs::read_to_string(file(demo)).ok().and_then(|t| serde_json::from_str::<Stats>(&t).ok());
    if old.is_some_and(|s| s.version == VERSION && s.player == me && s.rating.is_some()) && report::done(demo) && coach::done(demo, &me) { return Ok(()) }
    let there = demo::players(demo)?.iter().any(|p| p.0 == me);
    let date = date(demo);
    let mut s = if there {
        let m = demo::whole(demo)?;
        let r = report::add(&m, demo, date, Some(&me))?;
        if let Err(e) = coach::add(&m, &r, demo) { crate::log(&format!("No analysis of this match: {e}")) }
        count(&m, &demo::parse(demo, &me)?)
    } else { Stats { version: VERSION, player: me, ..Default::default() } };
    s.date = date;
    if let Some(m) = matches::info(demo, steam::my_account()).filter(|_| there) {
        s.score = m.score;
    }
    std::fs::create_dir_all(folder()).map_err(err)?;
    write_atomic(&file(demo), &serde_json::to_string(&s).map_err(err)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_numbers_steam_keeps() {
        let text = |k: &str, v: &str| [&[1], k.as_bytes(), &[0], v.as_bytes(), &[0]].concat();
        let int = |k: &str, v: i32| [&[2], k.as_bytes(), &[0], &v.to_le_bytes()[..]].concat();
        let node = |k: &str, inside: &[Vec<u8>]| [&[0], k.as_bytes(), &[0], &inside.concat()[..], &[8]].concat();
        let list = [("1", "total_kills", 900), ("2", "total_shots_ak47", 50), ("3", "total_hits_ak47", 10), ("4", "last_match_kills", 3)];
        let names = node("730", &[node("stats", &list.map(|(id, n, _)| node(id, &[text("type", "INT"), text("name", n)])))]);
        let mine = node("cache", &[int("crc", 1), node("1", &[int("data", 900)]), node("2", &[int("data", 50)]), node("3", &[int("data", 10)]), node("4", &[int("data", 3)])]);
        let c = read_career(&names, &mine).unwrap();
        assert_eq!((c.numbers["total_kills"], c.numbers.len()), (900, 3));
        assert_eq!(c.weapons["AK-47"], Weapon { shots: 50, hits: 10, ..Default::default() });
        assert!(read_career(&names[..40], &mine).is_none());
    }

    /// The same kills, deaths and score Valve wrote about the match.
    #[test]
    fn agrees_with_the_scoreboard() {
        let Ok(cs2) = steam::find_cs2("") else { return };
        let Some(me) = crate::tests::me() else { return };
        let account = steam::account(&me);
        for d in steam::list_demos(&steam::replays_dir(&cs2)) {
            let Some(m) = matches::info(&d, account) else { continue };
            let s = count(&demo::whole(&d).unwrap(), &demo::parse(&d, &me).unwrap());
            assert_eq!((s.deaths, s.score, &s.map), (m.deaths, m.score, &m.map));
            assert!((s.kills - m.kills).abs() <= 1, "{} {}", s.kills, m.kills); // Valve takes one off for killing a teammate
            assert!(s.kast <= s.rounds && s.hits <= s.shots && s.headshots <= s.kills);
            let adr = s.damage as f64 / s.rounds as f64;
            assert!((20.0..200.0).contains(&adr), "{adr}");
        }
    }
}

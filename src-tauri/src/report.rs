//! Everything about one match, for its page: the scoreboard of the ten, each round, my duels, weapons and grenades.
//! Counted from the demo and kept in `reports\`, so that the page still works after the demo is deleted. Without a demo
//! there is only the scoreboard Valve or Steam gave. What can't be known is `None`, never zero.
use crate::config::{app_dir, err, write_atomic, Res, Settings};
use crate::demo::{self, Event, Match, TICKRATE};
use crate::history::{self, Past};
use crate::rating::{self, State};
use crate::skins::{Radar, Skins};
use crate::stats::{grenade, gun, made_from, name};
use crate::{coach, matches, plan, stats, steam};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

const VERSION: u32 = 3; // changes with what is counted: a match whose demo is still here is counted again
const TRADE: i32 = 5 * TICKRATE;
const BURNS: i32 = 8 * TICKRATE; // a fire, and a little more
const BLIND: f64 = 1.1; // seconds: less than that is no flash
const SIDES: [&str; 2] = ["T", "CT"];

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Report {
    pub full: bool, // false: only a scoreboard, no demo was read
    #[serde(default)]
    pub can_download: bool,
    pub map: String,
    pub date: i64, // ms
    pub premier: Option<bool>,
    pub score: (i32, i32), // my team first
    pub me: Option<String>, // steamid64
    pub mine: Option<Mine>, // what Valve or Steam wrote
    pub players: Vec<Player>,
    pub rounds: Vec<Round>,
    pub duels: Vec<Duel>,
    pub weapons: Vec<Weapon>,
    pub body: Option<Body>,
    pub nades: Vec<Nade>,
    pub radar: Option<Radar>,
    #[serde(default)]
    pub tips: Vec<Tip>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Mine {
    pub kills: i32,
    pub deaths: i32,
    pub assists: i32,
    pub mvps: i32,
    pub hs: i32,
    pub seconds: i32,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Player {
    pub id: String,
    #[serde(default)]
    pub name: String,
    pub mine: bool, // my team
    pub me: bool,
    pub kills: i32,
    pub deaths: i32,
    pub assists: Option<i32>,
    pub adr: Option<f64>,
    pub hs: Option<f64>,
    pub kast: Option<f64>,
    pub rating: Option<f64>,
    pub swing: Option<f64>,
    pub opening: Option<(i32, i32)>, // kills, deaths
    pub trades: Option<i32>,
    pub traded: Option<i32>,         // deaths a teammate avenged
    pub clutches: Option<(i32, i32)>, // won, lost
    pub multi: [Option<i32>; 4],
    pub utility: Option<i32>, // damage to enemies
    pub flashed: Option<i32>, // enemies
    pub blind: Option<f64>,   // seconds those enemies stayed blind
    pub unused: Option<i32>,  // dollars of grenades still carried when dying
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Round {
    pub n: i32,
    pub side: String,
    pub won: bool,
    pub reason: Option<String>, // None: a surrender, or hostages
    pub equip: [i64; 2], // my team first
    pub buy: [String; 2],
    pub seconds: f64,
    pub plant: Option<f64>,
    pub bomb: Option<(i32, i32)>, // where it was planted
    pub clutch: Option<Clutch>,
    pub chance: Vec<(f64, f64)>, // second, chance of my team
    pub kills: Vec<Kill>,
    pub paths: Vec<Walk>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Clutch {
    pub by: String,
    pub against: usize,
    pub won: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Kill {
    pub t: f64,
    pub tick: i32,
    pub by: Option<String>, // None: the bomb, a fall or themselves
    pub victim: String,
    pub assist: Option<String>,
    pub weapon: String,
    pub head: bool,
    pub wall: bool,
    pub smoke: bool,
    pub blind: bool,
    pub opening: bool,
    pub trade: bool,
    pub swing: f64, // how much the chance went to the side that did not lose the player
    pub from: Option<(i32, i32)>,
    pub at: Option<(i32, i32)>,
    pub z: Option<i32>, // victim's floor, absent when the demo has no height
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Walk {
    pub id: String,
    pub at: Vec<(f64, i32, i32, i32, i32, i32)>, // second, x, y, z, where they look (degrees), health
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Duel {
    pub id: String,
    pub kills: i32,
    pub deaths: i32,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Weapon {
    pub weapon: String,
    pub name: String,
    pub kills: i32,
    pub shots: i32,
    pub hits: i32,
    pub heads: i32,
    pub damage: i32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Body {
    pub head: i32,
    pub chest: i32,
    pub stomach: i32,
    pub arms: i32,
    pub legs: i32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Nade {
    pub round: i32,
    pub t: f64, // it leaves the hand
    pub burst: f64,
    pub gone: Option<f64>, // a smoke or a fire; None: with the round, or at once
    pub kind: String,
    pub by: String,
    pub from: (i32, i32, i32),
    pub to: (i32, i32, i32),
    pub enemies: i32, // blind
    pub mates: i32,
    pub blind: f64, // seconds of those enemies, together
    pub damage: i32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Tip {
    pub id: String,
    pub kind: String, // fix | keep
    pub title: String,
    pub text: String,
    pub count: i32,
    pub cost: Option<f64>,
    pub value: String,
    pub usual: Option<String>,
    pub moments: Vec<Moment>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Moment {
    pub round: i32,
    pub tick: i32,
    pub t: f64,
    pub note: String,
    #[serde(rename = "match", default, skip_serializing_if = "Option::is_none")]
    pub matched: Option<i64>, // the date of its match, among several
}

// ---------- the counting ----------

/// The one an event talks about. Bots have no steamid; None: nobody (the world, the bomb).
pub fn who(e: &Event, role: &str) -> Option<String> {
    match e.str(&format!("{role}_steamid")).as_str() {
        "" => None,
        "0" => Some(e.int(&format!("{role}_user_id"))).filter(|n| *n >= 0).map(|n| format!("bot{n}")),
        id => Some(id.into()),
    }
}

fn place(e: &Event, role: &str) -> Option<(i32, i32)> {
    let at = |axis: &str| e.get(&format!("{role}_{axis}")).map(|_| e.float(&format!("{role}_{axis}")) as i32);
    Some((at("X")?, at("Y")?))
}

fn round2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

fn side(team: i64) -> Option<usize> {
    match team { 2 => Some(0), 3 => Some(1), _ => None }
}

/// What the grenades in a bag cost. By the number of the item.
fn price(bag: &[u32]) -> i32 {
    bag.iter().map(|item| match item { 43 => 200, 44 | 45 => 300, 46 => 400, 47 => 50, 48 => 500, _ => 0 }).sum()
}

/// From what each player holds, on average, when the freeze time ends. The first round of each half is told apart.
fn buy(value: i64, players: usize, pistol: bool) -> &'static str {
    match value / players.max(1) as i64 {
        _ if pistol => "pistol",
        ..2000 => "eco",
        2000..4000 => "force",
        _ => "full",
    }
}

fn kind(weapon: &str) -> Option<&'static str> {
    Some(match weapon {
        "smokegrenade" => "smoke",
        "flashbang" => "flash",
        "hegrenade" => "he",
        "molotov" | "incgrenade" => "molotov",
        "decoy" => "decoy",
        _ => return None,
    })
}

/// A round as it starts, with who is in it.
pub struct Start {
    pub n: i32,
    pub reset: i32, // what comes from here on belongs to it
    pub from: i32,  // the freeze time ends
    pub end: i32,
    pub who: HashMap<String, (usize, i64)>, // side, value of what they hold
}

/// Sums of one player.
#[derive(Default)]
struct Sum {
    rounds: i32,
    kills: i32,
    deaths: i32,
    assists: i32,
    heads: i32,
    damage: i32,
    utility: i32,
    kast: i32,
    opening: (i32, i32),
    trades: i32,
    traded: i32,
    clutches: (i32, i32),
    multi: [i32; 4],
    flashed: i32,
    blind: f64,
    unused: i32,
}

/// The row of a player in `Match::rows`: the same name `who` gives.
pub fn named(r: &[Option<i64>]) -> Option<String> {
    match r[1].unwrap_or(0) { 0 => Some(format!("bot{}", r[8]?)), id => Some((id as u64).to_string()) }
}

/// The rows from one tick to another.
fn between(m: &Match, from: i32, to: i32) -> std::ops::Range<usize> {
    let at = |t: i32| m.rows.partition_point(|r| r[0].unwrap_or(0) < t as i64);
    at(from)..at(to + 1)
}

pub fn starts(m: &Match, events: &[Event]) -> Vec<Start> {
    let resets: Vec<i32> = events.iter().filter(|e| e.0.name == "round_start").map(|e| e.0.tick).collect();
    // After a knife round the match starts over, from the same number: the later one stays.
    let ends: BTreeMap<i64, i32> = events.iter().filter(|e| e.0.name == "round_end").map(|e| (e.int("round"), e.0.tick)).collect();
    let mut all: Vec<Start> = ends.iter().filter_map(|(&n, &end)| {
        let from = m.freezes.iter().copied().filter(|t| *t < end).max()?;
        if ends.values().any(|e| (from..end).contains(e)) { return None } // a surrender in the freeze time: it was never played
        let reset = resets.iter().copied().filter(|t| *t <= from).max().unwrap_or(from);
        let who = m.rows[between(m, from, from)].iter().filter(|r| r[3].unwrap_or(0) > 0)
            .filter_map(|r| Some((named(r)?, (side(r[2]?)?, r[4].unwrap_or(0))))).collect();
        Some(Start { n: n as i32, reset, from, end, who })
    }).collect();
    all.sort_by_key(|s| s.from);
    all
}

/// What the grenades cost that `id` still had just before `tick`.
pub fn bag(m: &Match, id: &str, from: i32, tick: i32) -> i32 {
    let rows = between(m, from.max(tick - TICKRATE), tick - 1);
    rows.rev().find(|i| named(&m.rows[*i]).as_deref() == Some(id)).and_then(|i| m.bags.get(i)).map_or(0, |b| price(b))
}

/// Where each player went, until their death.
fn walks(m: &Match, s: &Start, died: &HashMap<String, i32>, kills: &[Kill], sec: impl Fn(i32) -> f64) -> Vec<Walk> {
    let mut all: BTreeMap<String, Vec<(f64, i32, i32, i32, i32, i32)>> = BTreeMap::new();
    for r in &m.rows[between(m, s.from, s.end)] {
        let (Some(id), Some(t), Some(x), Some(y)) = (named(r), r[0], r[6], r[7]) else { continue };
        let n = |i: usize| r[i].unwrap_or(0) as i32;
        if s.who.contains_key(&id) && died.get(&id).is_none_or(|d| t < *d as i64) {
            all.entry(id).or_default().push((sec(t as i32), x as i32, y as i32, n(9), n(10), n(11)));
        }
    }
    all.into_iter().map(|(id, mut at)| {
        let end = kills.iter().find(|k| k.victim == id && died.get(&id) == Some(&k.tick));
        let (z, yaw) = at.last().map_or((0, 0), |a| (a.3, a.4));
        at.extend(end.and_then(|k| Some((k.t, k.at?.0, k.at?.1, z, yaw, 0))));
        Walk { id, at }
    }).collect()
}

/// The grenades of a round, with the ticks when they left the hand and burst, in that order.
fn throws(n: i32, here: &[&Event], sec: impl Fn(i32) -> f64) -> Vec<(Nade, i32, i32)> {
    let mut all: Vec<(Nade, i32, Option<i32>)> = vec![];
    for e in here {
        let Some(by) = who(e, "user") else { continue };
        let (what, longest) = match e.0.name.as_str() {
            "weapon_fire" => {
                if let (Some(kind), Some((x, y))) = (kind(&name(e)), place(e, "user")) {
                    all.push((Nade { round: n, t: sec(e.0.tick), burst: 0.0, gone: None, kind: kind.into(), by, from: (x, y, e.float("user_Z") as i32), to: (0, 0, 0), enemies: 0, mates: 0, blind: 0.0, damage: 0 }, e.0.tick, None));
                }
                continue;
            }
            "flashbang_detonate" => ("flash", 3),
            "hegrenade_detonate" => ("he", 3),
            "smokegrenade_detonate" => ("smoke", 12), // these two burst when they stop
            "decoy_started" => ("decoy", 12),
            "inferno_startburn" => ("molotov", 5),
            _ => continue,
        };
        if let Some((g, _, burst)) = all.iter_mut().find(|(g, from, burst)| burst.is_none() && g.kind == what && g.by == by && e.0.tick - from <= longest * TICKRATE) {
            g.to = (e.float("x") as i32, e.float("y") as i32, e.float("z") as i32);
            g.burst = sec(e.0.tick);
            let over = match what { "smoke" => "smokegrenade_expired", "molotov" => "inferno_expire", _ => "" };
            g.gone = here.iter().find(|x| x.0.name == over && x.0.tick > e.0.tick && x.int("entityid") == e.int("entityid")).map(|x| sec(x.0.tick));
            *burst = Some(e.0.tick);
        }
    }
    all.into_iter().filter_map(|(g, from, burst)| Some((g, from, burst?))).collect() // one may never burst: a molotov in the air for too long or in a smoke, the end of the round
}

pub fn count(m: &Match, me: Option<&str>) -> Report {
    let events = m.events();
    let starts = starts(m, &events);
    // My team is who was on my side in any round, so it stays the same when the sides change or I am out for a while.
    let mut team: HashSet<&String> = starts.iter().filter_map(|s| Some((s, s.who.get(me?)?.0)))
        .flat_map(|(s, mine)| s.who.iter().filter(move |p| p.1 .0 == mine).map(|p| p.0)).collect();
    if team.is_empty() { // not in this match: the team that starts as CT comes first
        team = starts.first().into_iter().flat_map(|s| s.who.iter().filter(|p| p.1 .0 == 1).map(|p| p.0)).collect();
    }

    let mut sums: BTreeMap<String, Sum> = BTreeMap::new();
    let mut duels: BTreeMap<String, (i32, i32)> = BTreeMap::new();
    let mut weapons: BTreeMap<String, Weapon> = BTreeMap::new();
    let (mut body, mut shot) = (Body::default(), HashMap::new());
    let (mut rounds, mut nades): (Vec<Round>, Vec<Nade>) = (vec![], vec![]);
    let mut turned = false; // the sides changed once: after that it is overtime, which has no pistol round
    let over = events.iter().filter(|e| e.0.name == "round_end").map(|e| e.0.tick).max().unwrap_or(0); // leaving after it "kills"

    for (i, s) in starts.iter().enumerate() {
        let until = starts.get(i + 1).map_or(over, |next| next.reset - 1);
        let here: Vec<&Event> = events.iter().filter(|e| (s.reset..=until).contains(&e.0.tick)).collect();
        let on = |t: usize| s.who.iter().filter(move |p| p.1 .0 == t);
        let ours = usize::from(on(1).filter(|p| team.contains(p.0)).count() > on(0).filter(|p| team.contains(p.0)).count());
        let sec = |tick: i32| round2(((tick - s.from) as f64 / TICKRATE as f64).max(0.0));
        let live = |tick: i32| (s.from..=s.end).contains(&tick);
        let enemies = |a: &str, v: &str| matches!((s.who.get(a), s.who.get(v)), (Some(a), Some(v)) if a.0 != v.0);
        let last = here.iter().find(|e| e.0.name == "round_end" && e.0.tick == s.end);
        let won = usize::from(last.is_some_and(|e| e.str("winner") == "CT"));

        let mut alive: HashMap<&str, usize> = s.who.iter().map(|(p, w)| (p.as_str(), w.0)).collect();
        let left = |alive: &HashMap<&str, usize>, side| alive.values().filter(|x| **x == side).count();
        let odds = |alive: &HashMap<&str, usize>, planted| {
            let gear = [0, 1].map(|t| alive.iter().filter(|p| *p.1 == t).map(|p| s.who[*p.0].1).sum());
            let t = rating::chance(State { alive: [left(alive, 0), left(alive, 1)], gear, planted });
            if ours == 0 { t } else { 1.0 - t }
        };
        let mut chance = vec![(0.0, odds(&alive, false))];
        let (mut plant, mut kills, mut clutches): (Option<i32>, Vec<Kill>, Vec<(i32, Clutch)>) = (None, vec![], vec![]);
        let mut bomb = None;
        let mut died: HashMap<String, i32> = HashMap::new();
        let mut kast: HashSet<String> = HashSet::new();
        let mut health: HashMap<String, i64> = HashMap::new();
        let mut frags: HashMap<String, usize> = HashMap::new();
        let mut thrown = throws(s.n, &here, sec);
        let mut hits = HashSet::new(); // a shotgun hurts many times with one shot

        for e in &here {
            let (a, v) = (who(e, "attacker"), who(e, "user"));
            let duel = matches!((&a, &v), (Some(a), Some(v)) if enemies(a, v));
            let mine = duel && a.as_deref() == me;
            match (e.0.name.as_str(), v) {
                ("player_death", Some(v)) => {
                    let (t, by) = (sec(e.0.tick), a.filter(|a| *a != v));
                    let helper = who(e, "assister").filter(|h| enemies(h, &v));
                    let recent = |k: &&mut Kill| e.0.tick - k.tick <= TRADE;
                    let (mut trade, mut opening) = (false, false);
                    if let Some(by) = by.as_ref().filter(|_| duel) {
                        for k in kills.iter_mut().filter(recent).filter(|k| k.by.as_ref() == Some(&v) && enemies(&v, &k.victim)) {
                            trade = true;
                            sums.entry(k.victim.clone()).or_default().traded += 1;
                            if live(e.0.tick) && live(k.tick) { kast.insert(k.victim.clone()); }
                        }
                        opening = live(e.0.tick) && !kills.iter().any(|k| k.opening);
                        let sum = sums.entry(by.clone()).or_default();
                        sum.kills += 1;
                        sum.heads += e.is("headshot") as i32;
                        sum.trades += trade as i32;
                        sum.opening.0 += opening as i32;
                        *frags.entry(by.clone()).or_default() += 1;
                        if live(e.0.tick) { kast.insert(by.clone()); }
                        if opening { sums.entry(v.clone()).or_default().opening.1 += 1 }
                        if mine {
                            duels.entry(v.clone()).or_default().0 += 1;
                            weapons.entry(e.str("weapon")).or_default().kills += 1;
                        } else if Some(v.as_str()) == me {
                            duels.entry(by.clone()).or_default().1 += 1;
                        }
                    }
                    if let Some(h) = &helper {
                        sums.entry(h.clone()).or_default().assists += 1;
                        if live(e.0.tick) { kast.insert(h.clone()); }
                    }
                    let sum = sums.entry(v.clone()).or_default();
                    sum.deaths += 1;
                    let mut swing = 0.0;
                    if live(e.0.tick) && alive.contains_key(v.as_str()) {
                        sum.unused += bag(m, &v, s.from, e.0.tick);
                        died.insert(v.clone(), e.0.tick);
                        alive.remove(v.as_str());
                        let now = odds(&alive, plant.is_some());
                        swing = (now - chance.last().unwrap().1).abs();
                        chance.push((t, now));
                        for side in [ours, 1 - ours] {
                            let one = alive.iter().find(|p| *p.1 == side).map(|p| p.0.to_string());
                            if let Some(by) = one.filter(|p| left(&alive, side) == 1 && left(&alive, 1 - side) > 0 && !clutches.iter().any(|c| c.1.by == *p)) {
                                clutches.push((e.0.tick, Clutch { by, against: left(&alive, 1 - side), won: side == won }));
                            }
                        }
                    }
                    kills.push(Kill {
                        t, tick: e.0.tick, assist: helper, weapon: e.str("weapon"), head: e.is("headshot"), wall: e.is("penetrated"),
                        smoke: e.is("thrusmoke"), blind: e.is("attackerblind"), opening, trade, swing: (swing * 1000.0).round() / 1000.0,
                        from: by.as_ref().and_then(|_| place(e, "attacker")), at: place(e, "user"),
                        z: match e.get("user_Z") {
                            Some(parser::second_pass::variants::Variant::F32(z)) if z.is_finite() => Some(*z as i32),
                            _ => None,
                        },
                        by, victim: v,
                    });
                }
                ("player_hurt", Some(v)) => {
                    let had = health.entry(v.clone()).or_insert(100);
                    let damage = e.int("dmg_health").min(*had).max(0) as i32; // beyond the health left it doesn't count
                    *had = e.int("health").max(0);
                    let (Some(a), true) = (a, duel) else { continue };
                    let weapon = name(e);
                    let sum = sums.entry(a.clone()).or_default();
                    sum.damage += damage;
                    if grenade(&weapon) {
                        sum.utility += damage;
                        let what = if weapon == "inferno" { "molotov" } else { kind(&weapon).unwrap_or_default() };
                        // The last one; of two fires at once, the closest.
                        let could = thrown.iter_mut().rev().filter(|(g, from, burst)| g.by == a && g.kind == what && (*from..burst + BURNS).contains(&e.0.tick));
                        let far = |g: &Nade| place(e, "user").map_or(0, |p| (p.0 - g.to.0).pow(2) + (p.1 - g.to.1).pow(2));
                        if let Some((g, ..)) = could.min_by_key(|(g, ..)| if what == "molotov" { far(g) } else { 0 }) { g.damage += damage }
                    }
                    if !mine { continue }
                    let weapon = shot.get(&weapon).cloned().unwrap_or(weapon);
                    let w = weapons.entry(weapon.clone()).or_default();
                    w.damage += damage;
                    if gun(&weapon) && hits.insert(e.0.tick) {
                        w.hits += 1;
                        let part = match e.str("hitgroup").as_str() {
                            "head" => { w.heads += 1; &mut body.head }
                            "stomach" => &mut body.stomach,
                            "left_arm" | "right_arm" => &mut body.arms,
                            "left_leg" | "right_leg" => &mut body.legs,
                            _ => &mut body.chest, // and the neck, which hurts the same
                        };
                        *part += 1;
                    }
                }
                ("player_blind", Some(v)) => {
                    let (Some(a), long) = (a, e.float("blind_duration")) else { continue };
                    if long <= BLIND || a == v || !alive.contains_key(v.as_str()) || !s.who.contains_key(&a) { continue }
                    if duel {
                        let sum = sums.entry(a.clone()).or_default();
                        sum.flashed += 1;
                        sum.blind += long;
                    }
                    if let Some((g, ..)) = thrown.iter_mut().find(|(g, _, burst)| g.kind == "flash" && g.by == a && (e.0.tick - burst).abs() <= 2) {
                        if duel { g.enemies += 1; g.blind += long } else { g.mates += 1 }
                    }
                }
                ("weapon_fire", Some(v)) => {
                    let weapon = name(e);
                    if Some(v.as_str()) == me && gun(&weapon) {
                        weapons.entry(weapon.clone()).or_default().shots += 1;
                        shot.insert(made_from(&weapon).to_string(), weapon);
                    }
                }
                ("bomb_planted", _) if plant.is_none() && live(e.0.tick) => {
                    (plant, bomb) = (Some(e.0.tick), place(e, "user"));
                    chance.push((sec(e.0.tick), odds(&alive, true)));
                }
                _ => {}
            }
        }

        // Post-round kills count on the scoreboard but fall outside the replay.
        kills.retain(|k| live(k.tick));
        let ended = if won == ours { 1.0 } else { 0.0 };
        chance.push((sec(s.end), ended));
        for c in &mut chance { c.1 = (c.1 * 1000.0).round() / 1000.0 }
        // Won only by who killed everybody left, as in the video (`Round::finished`): one that the bomb won is a round like the others.
        clutches.retain(|(at, c)| !c.won || kills.iter().filter(|k| k.tick >= *at && k.by.as_ref() == Some(&c.by) && enemies(&c.by, &k.victim)).count() >= c.against);
        for (_, c) in &clutches {
            let sum = &mut sums.entry(c.by.clone()).or_default().clutches;
            if c.won { sum.0 += 1 } else { sum.1 += 1 }
        }
        for (p, n) in frags.iter().filter(|f| *f.1 > 1) {
            sums.entry(p.clone()).or_default().multi[(*n).min(5) - 2] += 1;
        }
        for p in s.who.keys() {
            let sum = sums.entry(p.clone()).or_default();
            sum.rounds += 1;
            sum.kast += (alive.contains_key(p.as_str()) || kast.contains(p)) as i32;
        }
        let was = i.checked_sub(1).map(|i| rounds[i].side.clone());
        let halftime = !turned && was.is_some_and(|w| w != SIDES[ours]);
        turned |= halftime;
        let equip = [ours, 1 - ours].map(|t| on(t).map(|p| p.1 .1).sum::<i64>());
        rounds.push(Round {
            n: s.n,
            side: SIDES[ours].into(),
            won: won == ours,
            reason: last.and_then(|e| Some(match e.str("reason").as_str() {
                "bomb_exploded" => "bomb",
                "bomb_defused" => "defuse",
                "t_killed" | "ct_killed" => "elimination",
                "time_ran_out" | "t_saved" => "time",
                _ => return None,
            }.into())),
            equip,
            buy: [(0, ours), (1, 1 - ours)].map(|(i, t)| buy(equip[i], on(t).count(), s.n == 1 || halftime).into()),
            seconds: sec(s.end),
            plant: plant.map(sec),
            bomb,
            clutch: clutches.into_iter().next().map(|c| c.1), // the first to be alone has the most against them
            chance,
            paths: walks(m, s, &died, &kills, sec),
            kills,
        });
        nades.extend(thrown.into_iter().map(|(g, ..)| Nade { blind: round2(g.blind), ..g }));
    }

    let (lines, _) = rating::board(m);
    let players = starts.iter().flat_map(|s| s.who.keys()).collect::<HashSet<_>>().into_iter().map(|id| {
        let s = sums.remove(id).unwrap_or_default();
        let line = lines.get(id);
        let per = |x: f64| round2(x / s.rounds.max(1) as f64);
        Player {
            name: m.people.iter().find(|p| p.0 == *id).map_or_else(|| "Bot".into(), |p| p.1.clone()),
            mine: team.contains(id), me: Some(id.as_str()) == me, id: id.clone(), kills: s.kills, deaths: s.deaths, assists: Some(s.assists),
            adr: Some(per(s.damage as f64)), hs: Some(round2(100.0 * s.heads as f64 / s.kills.max(1) as f64)), kast: Some(per(100.0 * s.kast as f64)),
            rating: line.map(|l| round2(l.rating)), swing: line.map(|l| round2(l.swing)), opening: Some(s.opening), trades: Some(s.trades), traded: Some(s.traded),
            clutches: Some(s.clutches), multi: s.multi.map(Some), utility: Some(s.utility), flashed: Some(s.flashed), blind: Some(round2(s.blind)), unused: Some(s.unused),
        }
    }).collect();
    let wins = rounds.iter().filter(|r| r.won).count() as i32;
    let ranked = events.iter().find(|e| e.0.name == "rank_update").map(|e| e.int("rank_type_id") == matches::PREMIER as i64);
    let here = me.filter(|id| starts.iter().any(|s| s.who.contains_key(*id)));
    let mut report = Report {
        full: true, map: plan::map_name(&m.map), premier: ranked, score: (wins, rounds.len() as i32 - wins), me: here.map(String::from), players, rounds, nades,
        duels: duels.into_iter().map(|(id, (kills, deaths))| Duel { id, kills, deaths }).collect(),
        weapons: weapons.into_iter().map(|(weapon, w)| Weapon { weapon, ..w }).collect(),
        body: here.map(|_| body), ..Default::default()
    };
    report.players.sort_by(|a, b| (!a.mine, b.rating.unwrap_or(0.0)).partial_cmp(&(!b.mine, a.rating.unwrap_or(0.0))).unwrap().then(a.id.cmp(&b.id)));
    report.weapons.sort_by_key(|w| (-w.kills, -w.damage));
    report
}

// ---------- keeping it ----------

fn folder() -> PathBuf {
    app_dir().join("reports")
}

/// Without a demo, try readable versions newest first. Never mix two players' perspectives.
fn kept(dir: &Path, demo: Option<&str>, date: Option<i64>, me: Option<&str>) -> Option<Report> {
    if demo.is_none() && date.is_none() { return None }
    let mut files: Vec<_> = std::fs::read_dir(dir).ok()?.flatten().filter_map(|f| {
        let name = f.file_name();
        let (at, rest) = name.to_str()?.strip_suffix(".json.bz2")?.split_once('_')?;
        let (stem, version) = rest.rsplit_once(".v")?;
        let version = version.parse::<u32>().ok()?;
        if version > VERSION || demo.is_some_and(|d| d != stem) || date.is_some_and(|d| at.parse().ok() != Some(d / 1000)) { return None }
        Some((version, f.path()))
    }).collect();
    files.sort_unstable();
    files.into_iter().rev().find_map(|(_, path)| read(&path, me))
}

fn file(stem: &str, date: i64) -> PathBuf {
    folder().join(format!("{}_{stem}.v{VERSION}.json.bz2", date / 1000))
}

fn stem(demo: &Path) -> String {
    demo.file_stem().unwrap_or_default().to_string_lossy().into()
}

/// Whether this version already counted it.
pub fn done(demo: &Path) -> bool {
    let Some(me) = steam::my_steamid64() else { return false };
    ready(demo, stats::date(demo), &me)
}

pub(crate) fn ready(demo: &Path, date: i64, me: &str) -> bool {
    // Cache only a successful validation, not hundreds of full replays.
    static VALID: crate::file_cache::FileCache<()> = std::sync::Mutex::new(Vec::new());
    let path = file(&stem(demo), date);
    path.is_file() && crate::file_cache::cached(&VALID, 128, &path, me,
        || read(&path, Some(me)).map(|_| ()).ok_or_else(String::new)).is_ok()
}

fn read(file: &Path, me: Option<&str>) -> Option<Report> {
    let mut text = vec![];
    bzip2::read::BzDecoder::new(std::fs::File::open(file).ok()?).read_to_end(&mut text).ok()?;
    let r: Report = serde_json::from_slice(&text).ok()?;
    (r.full && r.me.as_deref() == me).then_some(r)
}

/// Whether rounds are missing: against the score of Valve, or the report kept before. A surrender in the freeze time leaves one out.
fn cut(rounds: usize, score: Option<(i32, i32)>, before: usize) -> bool {
    rounds < before || score.is_some_and(|s| (rounds as i32) < s.0 + s.1 - 1)
}

/// Counts a match and keeps it. `date` in ms.
pub fn add(m: &Match, demo: &Path, date: i64, me: Option<&str>) -> Res<Report> {
    let r = Report { date, ..count(m, me) };
    let before = read(&file(&stem(demo), date), me).map_or(0, |r| r.rounds.len());
    if cut(r.rounds.len(), matches::info(demo, steam::my_account()).map(|p| p.score), before) { return Err(demo::incomplete(demo)) }
    let mut packed = bzip2::write::BzEncoder::new(vec![], bzip2::Compression::fast());
    packed.write_all(&serde_json::to_vec(&r).map_err(err)?).map_err(err)?;
    write_atomic(&file(&stem(demo), date), packed.finish().map_err(err)?)?;
    Ok(r)
}

fn local_demo(dir: &Path, name: &str) -> Option<PathBuf> {
    let path = dir.join(Path::new(name).file_name()?);
    (path.is_file() && path.metadata().ok()?.len() > 0).then_some(path)
}

/// The match of a demo, or the one of a date (ms) in the history.
pub fn get(demo: Option<&Path>, date: Option<i64>, skins: &Skins) -> Res<Report> {
    let own = steam::my_steamid64();
    let account = own.as_deref().map_or(0, steam::account);
    let past = demo.and_then(|d| matches::info(d, account));
    let date = date.or(past.as_ref().map(|p| p.date));
    let listed = date.and_then(|d| matches::find(d, account));
    let past = past.or(listed.as_ref().map(|l| l.1.clone()))
        .or_else(|| history::known(own.as_ref()?).into_iter().find(|p| Some(p.date / 1000) == date.map(|d| d / 1000)));
    let local = demo.is_none().then(|| {
        let name = &listed.as_ref()?.0;
        let cs2 = steam::find_cs2(&Settings::load().cs2_dir).ok()?;
        local_demo(&steam::replays_dir(&cs2), name)
    }).flatten();
    let here = demo.filter(|d| d.is_file()).or(local.as_deref());
    let saved = || kept(&folder(), demo.map(stem).or(listed.as_ref().map(|l| stem(Path::new(&l.0)))).as_deref(), date, own.as_deref());
    let mut r = match here {
        Some(d) => ofdemo(d, own.clone()).or_else(|e| saved().ok_or(e))?, // a cut file must not hide what was kept
        None => match saved() {
            Some(r) => r,
            None => brief(past.as_ref().ok_or(tr!("There is nothing about this match on this PC.", "Não há nada sobre esta partida neste PC."))?, account, own.clone()),
        },
    };
    r.tips = own.filter(|o| r.full && r.me.as_ref() == Some(o)).map_or(vec![], |o| coach::of(&o, r.date));
    if let Some(p) = &past {
        (r.date, r.premier, r.score) = (p.date, Some(p.premier), p.score);
        r.mine = Some(Mine { kills: p.kills, deaths: p.deaths, assists: p.assists, mvps: p.mvps, hs: p.hs, seconds: p.seconds });
    }
    r.can_download = here.is_none() && listed.is_some() && r.date > (chrono::Local::now() - chrono::Duration::days(matches::KEPT_DAYS)).timestamp_millis();
    label_players(&mut r.players);
    r.radar = skins.radar(&r.map).ok().flatten();
    // These are kept as the demo says them, and shown in the language of now.
    for w in &mut r.weapons { w.name = plan::weapon_name(&w.weapon) }
    for k in r.rounds.iter_mut().flat_map(|r| &mut r.kills) { k.weapon = plan::weapon_name(&k.weapon) }
    Ok(r)
}

/// Kept already, or counted now: with the numbers of the Stats tab when I am in it.
fn ofdemo(demo: &Path, own: Option<String>) -> Res<Report> {
    let people = demo::players(demo)?;
    let me = own.clone().or_else(|| Some(Settings::load().steamid)).filter(|id| people.iter().any(|p| p.0 == *id));
    let date = stats::date(demo);
    let there = || read(&file(&stem(demo), date), me.as_deref());
    let told = me != own || me.as_ref().is_none_or(|m| coach::done(demo, m)); // its tips
    if let Some(r) = there().filter(|_| told) { return Ok(r) }
    if me.is_some() && me == own {
        if let Err(e) = stats::add(demo) {
            // The report may already be complete even when saving Stats ran out of space.
            if let Some(r) = there() {
                crate::log(&format!("Report saved, but Stats failed: {e}"));
                return Ok(r)
            }
            return Err(e)
        }
        if let Some(r) = there() { return Ok(r) }
    }
    add(&demo::whole(demo)?, demo, date, me.as_deref())
}

/// Without a demo: what Valve's match service or Steam's page say about the ten.
fn brief(p: &Past, account: u32, own: Option<String>) -> Report {
    let mut players = matches::board(p.date, account);
    let page = own.as_ref().map(|o| history::board(o, p.date)).unwrap_or_default();
    complete_board(&mut players, page);
    players.sort_by_key(|x| (!x.mine, -x.kills));
    Report { map: p.map.clone(), date: p.date, me: own, players, ..Default::default() }
}

fn complete_board(players: &mut Vec<Player>, page: Vec<Player>) {
    if players.is_empty() { *players = page; return }
    for b in page.into_iter().filter(|b| !b.id.is_empty()) {
        if let Some(a) = players.iter_mut().find(|a| a.id == b.id) {
            a.assists = a.assists.or(b.assists);
            a.hs = a.hs.or(b.hs);
            if !b.name.trim().is_empty() { a.name = b.name; }
        } else {
            players.push(b);
        }
    }
}

fn label_players(players: &mut [Player]) {
    for (i, p) in players.iter_mut().enumerate() {
        if p.name.trim().is_empty() {
            p.name = format!("{} {}", tr!("Player", "Jogador"), i + 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo::Query;

    /// What the page asks for, with the files it leaves: CS2HL_DATA=<folder with historico and partidas_*> cargo test --release real_page -- --ignored --nocapture
    #[test]
    #[ignore]
    fn real_page() {
        assert!(std::env::var_os("CS2HL_DATA").is_some());
        let skins = Skins::default();
        let _ = std::fs::remove_dir_all(folder());
        let demos = steam::list_demos(&steam::replays_dir(&steam::find_cs2("").unwrap()));
        let ask = |demo: Option<&Path>, date| {
            let t = std::time::Instant::now();
            let r = get(demo, date, &skins);
            eprintln!("{:?} {:.0?}", r.as_ref().map(|r| (r.full, r.can_download, &r.map, r.score, r.premier, r.players.len(), r.players.iter().filter(|p| !p.name.is_empty()).count(), r.radar.is_some())), t.elapsed());
            r
        };
        let first = ask(Some(&demos[0]), None).unwrap();
        let again = ask(Some(&demos[0]), None).unwrap();
        assert!(first.full && !first.can_download && first.mine.is_some() && first.radar.is_some());
        assert_eq!(serde_json::to_value(&first).unwrap(), serde_json::to_value(&again).unwrap());
        let gone = demos[0].with_file_name("gone.dem"); // the demo was deleted: found by its date, or by its name
        assert_eq!(ask(None, Some(first.date)).unwrap().rounds.len(), first.rounds.len());
        std::fs::rename(file(&stem(&demos[0]), first.date), file("gone", 5000)).unwrap();
        assert_eq!(ask(Some(&gone), None).unwrap().rounds.len(), first.rounds.len());
        let t = std::time::Instant::now();
        for d in &demos { stats::add(d).unwrap(); }
        eprintln!("all {} counted in {:.1?}", demos.len(), t.elapsed());
        let t = std::time::Instant::now();
        for d in &demos { stats::add(d).unwrap(); }
        eprintln!("again in {:.1?}; {} KB kept", t.elapsed(), std::fs::read_dir(folder()).unwrap().flatten().map(|f| f.metadata().unwrap().len()).sum::<u64>() / 1024);
        let account = steam::my_account();
        let counted: Vec<i64> = demos.iter().map(|d| stats::date(d) / 1000).collect();
        let only: Vec<Past> = matches::recent(account).into_iter().filter(|p| !counted.contains(&(p.date / 1000))).collect();
        for p in only.iter().take(3).chain(only.last()) {
            let r = ask(None, Some(p.date)).unwrap();
            assert!(!r.full && r.players.len() == 10 && r.players.iter().filter(|p| p.mine).count() == 5 && r.players.iter().all(|p| p.adr.is_none() && p.multi == [None; 4]));
        }
        let old = history::known(&steam::my_steamid64().unwrap())[0].clone();
        assert_eq!(ask(None, Some(old.date)).unwrap().mine.unwrap().kills, old.kills);
        assert!(ask(None, Some(77)).is_err() && ask(None, None).is_err());
    }

    /// Every local demo against the scoreboard inside the demo itself (the ten), Valve's history and the Stats tab (me).
    /// CS2HL_DATA=<folder> cargo test --release real_reports -- --ignored --nocapture
    #[test]
    #[ignore]
    fn dump() {
        let d = std::path::PathBuf::from(std::env::var("FILE").unwrap());
        let mut r = count(&demo::whole(&d).unwrap(), crate::tests::me().as_deref());
        let skins = Skins::default();
        r.radar = skins.radar(&r.map).unwrap();
        for k in r.rounds.iter_mut().flat_map(|r| &mut r.kills) { k.weapon = plan::weapon_name(&k.weapon) }
        for w in &mut r.weapons { w.name = plan::weapon_name(&w.weapon) }
        let out = std::path::PathBuf::from(std::env::var("OUT").unwrap());
        let v = serde_json::to_value(&r).unwrap();
        for f in [v["radar"]["image"].as_str(), v["radar"]["lower"][0].as_str()].into_iter().flatten() {
            let f = f.rsplit('/').next().unwrap();
            std::fs::write(out.join(format!("{f}.png")), skins.image(&format!("radar/{f}")).unwrap()).unwrap();
        }
        let text = serde_json::to_string(&v).unwrap();
        eprintln!("{} {} KB, bomb {}, smokes gone {:?}", r.map, text.len() / 1024, r.rounds.iter().filter(|x| x.bomb.is_some()).count(), r.nades.iter().filter(|n| n.kind == "smoke" || n.kind == "molotov").map(|n| (n.kind.chars().next().unwrap(), n.gone.map(|g| (g - n.burst).round()))).take(14).collect::<Vec<_>>());
        std::fs::write(out.join("report.json"), text).unwrap();
    }

    #[test]
    #[ignore]
    fn real_reports() {
        let me = crate::tests::me().unwrap();
        let account = steam::account(&me);
        let (mut checked, mut wrong) = (0, 0);
        let mut same = |what: &str, a: i64, b: i64| { checked += 1; if a != b { wrong += 1; eprintln!("   {what}: counted {a}, Valve {b}"); } };
        for d in steam::list_demos(&steam::replays_dir(&steam::find_cs2("").unwrap())) {
            let t = std::time::Instant::now();
            let m = demo::whole(&d).unwrap();
            let read = t.elapsed();
            let r = count(&m, Some(&me));
            eprintln!("{} {:?} {} players, {} rounds, {} nades: read in {read:.0?}, all in {:.0?}, {} KB", r.map, r.score, r.players.len(), r.rounds.len(), r.nades.len(), t.elapsed(), serde_json::to_vec(&r).unwrap().len() / 1024);
            let mine = r.players.iter().find(|p| p.me).unwrap();
            let of = |id: &str| r.players.iter().find(|p| p.id == id);
            for p in &r.players {
                let kills = r.rounds.iter().flat_map(|r| &r.kills);
                let enemies = |a: &str, b: &str| of(a).map(|p| p.mine) != of(b).map(|p| p.mine);
                // The rounds leave out what came after their end; the totals are the ones checked against Valve's below.
                let late = [p.kills - kills.clone().filter(|k| k.by.as_ref() == Some(&p.id) && enemies(&p.id, &k.victim)).count() as i32, p.deaths - kills.filter(|k| k.victim == p.id).count() as i32];
                assert!(late.iter().all(|n| *n >= 0), "{late:?}");
            }
            assert!(r.rounds.iter().flat_map(|r| &r.chance).all(|c| (0.0..=1.0).contains(&c.1)));
            if let Some(p) = matches::info(&d, account) {
                same("rounds won", r.score.0 as i64, p.score.0 as i64);
                same("rounds lost", r.score.1 as i64, p.score.1 as i64);
                for (what, a, b) in [("my kills", mine.kills, p.kills), ("my deaths", mine.deaths, p.deaths), ("my assists", mine.assists.unwrap(), p.assists), ("my hs", mine.hs.unwrap() as i32, p.hs)] { same(what, a as i64, b as i64); }
                let mvps = rating::board(&m).0[&me].mvps;
                same("my mvps", mvps as i64, p.mvps as i64);
                for b in matches::board(p.date, account) {
                    let a = of(&b.id).unwrap();
                    assert_eq!((a.mine, a.me), (b.mine, b.me));
                    for (what, a, b) in [("kills", a.kills, b.kills), ("deaths", a.deaths, b.deaths), ("assists", a.assists.unwrap(), b.assists.unwrap_or_default()), ("hs", a.hs.unwrap() as i32, b.hs.unwrap_or_default() as i32)] { same(what, a as i64, b as i64); }
                }
            }
            let cols = ["steamid", "damage_total", "3k_rounds_total", "4k_rounds_total", "ace_rounds_total"];
            let over = m.rows.last().unwrap()[0].unwrap() as i32;
            for v in demo::rows(&demo::scan(&d, Query { player: &cols[1..], ticks: vec![over], ..Default::default() }).unwrap(), &cols) {
                let Some(p) = of(&(v[0].unwrap_or(0) as u64).to_string()) else { continue };
                let played = r.rounds.iter().filter(|x| x.paths.iter().any(|w| w.id == p.id)).count() as f64;
                for i in 1..4 { same(&format!("{}K", i + 2), p.multi[i].unwrap() as i64, v[i + 1].unwrap_or(0)); }
                let off = v[1].unwrap_or(0) as f64 / played - p.adr.unwrap(); // the events of the demo lost the fractions of each hit
                assert!((-0.2..2.0).contains(&off), "adr {off}");
            }
            let s = stats::count(&m, &demo::parse(&d, &me).unwrap());
            eprintln!("   me here and in the Stats tab: ADR {} {:.2} | KAST {} {:.2} | openings {:?} {:?} | trades {:?} {} | clutches {:?} {:?} | multi {:?} {:?}", mine.adr.unwrap(), s.damage as f64 / s.rounds as f64, mine.kast.unwrap(), 100.0 * s.kast as f64 / s.rounds as f64,
                mine.opening.unwrap(), (s.openings, s.opening_deaths), mine.trades.unwrap(), s.trades, mine.clutches.unwrap(), (s.clutches, s.clutches_lost), mine.multi.map(Option::unwrap), s.multi);
            let (by_nade, by_player): (i32, i32) = (r.nades.iter().map(|n| n.damage).sum(), r.players.iter().map(|p| p.utility.unwrap()).sum());
            let (blind, blinded): (i32, i32) = (r.nades.iter().map(|n| n.enemies).sum(), r.players.iter().map(|p| p.flashed.unwrap()).sum());
            eprintln!("   by grenade and by player: damage {by_nade} {by_player} | blind {blind} {blinded}");
        }
        eprintln!("{wrong} of {checked} differ");
    }

    use parser::second_pass::game_events::{EventField, GameEvent};
    use parser::second_pass::variants::Variant;

    fn event(tick: i32, name: &str, fields: &[(&str, &str)]) -> GameEvent {
        let fields = fields.iter().map(|(k, v)| EventField { name: k.to_string(), data: Some(v.parse().map(Variant::F32).ok().filter(|_| k.ends_with(['X', 'Y', 'Z', 'x', 'y']) || k.contains("duration")).unwrap_or(Variant::String(v.to_string()))) }).collect();
        GameEvent { name: name.into(), fields, tick }
    }

    fn death(tick: i32, by: &str, victim: &str, more: &[(&str, &str)]) -> GameEvent {
        event(tick, "player_death", &[more, &[("attacker_steamid", by), ("user_steamid", victim), ("user_X", "10"), ("user_Y", "-20"), ("attacker_X", "1"), ("attacker_Y", "2"), ("weapon", "ak47")]].concat())
    }

    /// Two rounds of 1 and 2 (T, then CT) against 3 and 4, with a bot (user 9) on the other side in the second.
    fn two_rounds() -> Match {
        let row = |tick: i64, id: i64, team: i64, value: i64| vec![Some(tick), Some(id), Some(team), Some(1), Some(value), Some(0), Some(5), Some(6), Some(if id == 0 { 9 } else { id }), Some(7), Some(90), Some(100)];
        let round = |tick, n: &str, reason: &str, winner: &str| event(tick, "round_end", &[("round", n), ("reason", reason), ("winner", winner)]);
        let hurt = |tick, by: &str, on: &str, damage: &str, left: &str, weapon: &str| event(tick, "player_hurt", &[("attacker_steamid", by), ("user_steamid", on), ("dmg_health", damage), ("health", left), ("user_user_id", "9"), ("weapon", weapon), ("hitgroup", "head"), ("user_X", "0"), ("user_Y", "0")]);
        let blind = |tick, by: &str, on: &str, long: &str| event(tick, "player_blind", &[("attacker_steamid", by), ("user_steamid", on), ("blind_duration", long)]);
        let mut rows = vec![];
        for (from, mine, theirs, value) in [(100, 2, 3, 800), (2000, 3, 2, 5000)] {
            for tick in [from, from + 16] { rows.extend([row(tick, 1, mine, value), row(tick, 2, mine, value), row(tick, 3, theirs, value), row(tick, 4, theirs, value)]); }
            if from == 2000 { rows.push(row(2016, 0, 2, 200)); rows.insert(rows.len() - 5, row(2000, 0, 2, 200)); }
        }
        let bags = rows.iter().map(|r| if r[0] == Some(116) && r[1] == Some(2) { vec![7, 43, 43, 45] } else { vec![] }).collect();
        Match {
            map: "de_mirage".into(), people: ["1", "2", "3", "4"].map(|p| (p.into(), format!("p{p}"))).into(), freezes: vec![100, 2000], rows, bags,
            events: vec![
                event(50, "round_start", &[]),
                event(110, "weapon_fire", &[("user_steamid", "1"), ("weapon", "weapon_flashbang"), ("user_X", "7"), ("user_Y", "8")]),
                event(150, "flashbang_detonate", &[("user_steamid", "1"), ("x", "70"), ("y", "80")]),
                blind(150, "1", "3", "2.5"), blind(150, "1", "4", "1.0"), blind(150, "1", "2", "3.0"),
                death(170, "3", "2", &[("user_Z", "-420")]),
                hurt(290, "1", "3", "80", "20", "ak47"), hurt(300, "1", "3", "80", "0", "ak47"),
                death(300, "1", "3", &[("headshot", "1"), ("assister_steamid", "2")]), // within 5 s: 2 is avenged
                event(400, "bomb_planted", &[]),
                death(500, "4", "4", &[("weapon", "world")]), // a fall
                round(500, "1", "ct_killed", "T"),
                event(600, "round_start", &[]),
                death(2100, "2", "1", &[]), // a teammate
                hurt(2110, "2", "0", "30", "70", "hegrenade"),
                death(2200, "2", "0", &[("user_user_id", "9")]), // the bot
                event(2300, "bomb_planted", &[]),
                death(2900, "", "2", &[("weapon", "planted_c4")]),
                round(2900, "2", "bomb_exploded", "T"),
                death(2910, "1", "1", &[("weapon", "world")]), // leaves after the end
            ],
        }
    }

    #[test]
    fn counts_a_match() {
        let r = count(&two_rounds(), Some("1"));
        let of = |id: &str| r.players.iter().find(|p| p.id == id).unwrap();
        let (me, mate, third, fourth, bot) = (of("1"), of("2"), of("3"), of("4"), of("bot9"));
        assert_eq!((r.score, r.rounds[0].side.as_str(), r.rounds[1].side.as_str(), r.rounds[1].won), ((1, 1), "T", "CT", false)); // the same team after the change
        assert!(me.mine && mate.mine && !third.mine && !fourth.mine && !bot.mine && bot.name == "Bot");
        assert_eq!((me.kills, me.deaths, mate.kills, mate.deaths, mate.assists, third.deaths, fourth.deaths, bot.deaths), (1, 1, 1, 2, Some(1), 1, 1, 1));
        assert_eq!((me.opening, third.opening, mate.opening), (Some((0, 0)), Some((1, 0)), Some((1, 1)))); // who dies to a teammate doesn't open the round
        assert_eq!((me.trades, mate.traded, me.clutches), (Some(1), Some(1), Some((0, 0)))); // the last enemy fell alone
        assert_eq!((me.adr, me.hs, me.kast, mate.utility), (Some(50.0), Some(100.0), Some(50.0), Some(30))); // 80 + 20 of 100, in two rounds
        assert_eq!((me.flashed, me.blind, mate.unused), (Some(1), Some(2.5), Some(700)));
        let (a, b) = (&r.rounds[0], &r.rounds[1]);
        assert_eq!((a.reason.as_deref(), b.reason.as_deref(), a.plant, a.seconds), (Some("elimination"), Some("bomb"), Some(4.69), 6.25));
        assert_eq!((a.equip, a.buy.clone(), b.equip, b.buy.clone()), ([1600, 1600], ["pistol".to_string(), "pistol".into()], [10000, 10200], ["pistol".to_string(), "pistol".into()]));
        assert_eq!((&a.clutch, &b.clutch), (&Some(Clutch { by: "4".into(), against: 1, won: false }), &Some(Clutch { by: "2".into(), against: 3, won: false })));
        assert_eq!(a.kills.iter().map(|k| (k.by.as_deref(), k.opening, k.trade)).collect::<Vec<_>>(), [(Some("3"), true, false), (Some("1"), false, true), (None, false, false)]);
        assert_eq!((b.kills.len(), b.kills[0].by.as_deref(), b.kills[2].by.is_none(), a.kills[0].at, a.kills[0].from), (3, Some("2"), true, Some((10, -20)), Some((1, 2))));
        assert_eq!((a.kills[0].z, a.kills[1].z), (Some(-420), None));
        assert!(a.chance[0].1 > 0.4 && a.chance[0].1 < 0.6 && a.chance[1].1 < a.chance[0].1 && a.chance.last() == Some(&(6.25, 1.0)) && b.chance.last().unwrap().1 == 0.0);
        assert_eq!(a.paths.iter().find(|w| w.id == "2").unwrap().at, [(0.0, 5, 6, 7, 90, 100), (0.25, 5, 6, 7, 90, 100), (1.09, 10, -20, 7, 90, 0)]); // ends where they die
        assert_eq!(r.nades, [Nade { round: 1, t: 0.16, burst: 0.78, gone: None, kind: "flash".into(), by: "1".into(), from: (7, 8, 0), to: (70, 80, 0), enemies: 1, mates: 1, blind: 2.5, damage: 0 }]);
        assert_eq!((r.duels.len(), r.duels[0].kills, r.duels[0].deaths), (1, 1, 0));
        assert_eq!((r.weapons[0].kills, r.weapons[0].hits, r.weapons[0].heads, r.weapons[0].damage, r.body.as_ref().unwrap().head), (1, 2, 2, 100, 2));
        let other = count(&two_rounds(), Some("8"));
        assert!(other.me.is_none() && other.body.is_none() && other.players.iter().filter(|p| p.mine).count() == 2);
    }

    /// The bomb may win the round with an enemy alive, or with who was alone already dead.
    #[test]
    fn a_clutch_is_won_by_killing_everybody() {
        let mut m = two_rounds();
        let i = m.events.iter().position(|e| e.tick == 500 && e.name == "player_death").unwrap();
        m.events[i] = death(500, "1", "4", &[]);
        let r = count(&m, Some("1"));
        assert_eq!((&r.rounds[0].clutch, r.players.iter().find(|p| p.me).unwrap().clutches), (&Some(Clutch { by: "1".into(), against: 2, won: true }), Some((1, 0))));
        let mine = |m: &Match| { let r = count(m, Some("1")); (r.rounds[0].won, r.players.iter().find(|p| p.me).unwrap().clutches) };
        m.events[i] = death(500, "4", "1", &[]);
        assert_eq!(mine(&m), (true, Some((0, 0))));
        m.events.remove(i);
        assert_eq!(mine(&m), (true, Some((0, 0))));
    }

    #[test]
    fn a_cut_demo_is_not_a_match() {
        assert!(cut(8, Some((13, 4)), 0) && cut(8, None, 17));
        assert!(!cut(17, Some((13, 4)), 17) && !cut(11, Some((4, 8)), 0) && !cut(8, None, 0));
    }

    /// The first part of a demo over a match already kept, and alone. CS2HL_DATA=<new folder> cargo test --release real_cut -- --ignored --nocapture
    #[test]
    #[ignore]
    fn real_cut() {
        assert!(std::env::var_os("CS2HL_DATA").is_some());
        let (skins, dir) = (Skins::default(), tempfile::tempdir().unwrap());
        for d in steam::list_demos(&steam::replays_dir(&steam::find_cs2("").unwrap())).iter().take(3) {
            let bytes = std::fs::read(d).unwrap();
            let here = dir.path().join(d.file_name().unwrap());
            let info = |p: &Path| p.with_file_name(format!("{}.info", p.file_name().unwrap().to_string_lossy()));
            if info(d).is_file() { std::fs::copy(info(d), info(&here)).unwrap(); }
            for part in [30, 50, 90, 99] {
                std::fs::write(&here, &bytes[..bytes.len() / 100 * part]).unwrap();
                assert!(get(Some(&here), None, &skins).is_err() && stats::add(&here).is_err(), "{part}%"); // alone: no half match
            }
            let whole = get(Some(d), None, &skins).unwrap();
            for part in [30, 50, 90, 99] {
                std::fs::write(&here, &bytes[..bytes.len() / 100 * part]).unwrap();
                let again = get(Some(&here), None, &skins).unwrap();
                assert_eq!((again.rounds.len(), again.score, again.tips.len(), again.me), (whole.rounds.len(), whole.score, whole.tips.len(), whole.me.clone()));
                eprintln!("{} {part}%: {} rounds kept", whole.map, again.rounds.len());
            }
            assert_eq!(get(Some(d), None, &skins).unwrap().rounds.len(), whole.rounds.len());
        }
    }

    #[test]
    fn partial_board_and_local_demo() {
        let mut players = vec![Player { id: "a".into(), hs: Some(0.0), ..Default::default() }];
        complete_board(&mut players, vec![
            Player { id: "a".into(), assists: Some(3), hs: Some(72.0), ..Default::default() },
            Player { id: "b".into(), ..Default::default() },
        ]);
        label_players(&mut players);
        assert_eq!((players.len(), players[0].assists, players[0].hs), (2, Some(3), Some(0.0)));
        assert!(!players[0].name.is_empty() && players[0].name != players[1].name);
        let dir = tempfile::tempdir().unwrap();
        let demo = dir.path().join("one.dem");
        assert!(local_demo(dir.path(), "one.dem").is_none());
        std::fs::write(&demo, b"demo").unwrap();
        assert_eq!(local_demo(dir.path(), "one.dem"), Some(demo));
    }

    #[test]
    fn saved_report_matches_identity_and_survives_broken_newer_version() {
        let dir = tempfile::tempdir().unwrap();
        let mut packed = bzip2::write::BzEncoder::new(vec![], bzip2::Compression::fast());
        let r = Report { full: true, date: 3000, me: Some("a".into()), ..Default::default() };
        serde_json::to_writer(&mut packed, &r).unwrap();
        write_atomic(&dir.path().join("3_test.v1.json.bz2"), packed.finish().unwrap()).unwrap();
        write_atomic(&dir.path().join("3_test.v2.json.bz2"), b"broken").unwrap();
        let lookup = |who| kept(dir.path(), Some("test"), Some(3000), Some(who));
        assert!(lookup("b").is_none());
        assert!(lookup("a").is_some());
        assert!(kept(dir.path(), Some("other"), Some(3000), Some("a")).is_none());
    }

    #[test]
    fn late_kill_counts_but_cannot_trade_for_kast_or_extend_replay() {
        let mut m = two_rounds();
        let i = m.events.iter().position(|e| e.tick == 300 && e.name == "player_death").unwrap();
        m.events[i].tick = 501;
        m.events.iter_mut().find(|e| e.tick == 170).unwrap().tick = 250;
        m.events.sort_by_key(|e| e.tick);
        let r = count(&m, Some("1"));
        assert_eq!(r.players.iter().find(|p| p.id == "1").unwrap().kills, 1);
        assert!(r.rounds[0].kills.iter().all(|k| k.tick <= 500));
        assert!(!r.rounds[0].kills[0].trade);
    }

    #[test]
    fn kinds_of_buy() {
        assert_eq!([1000, 9999, 10_000, 19_999, 20_000].map(|v| buy(v, 5, false)), ["eco", "eco", "force", "force", "full"]);
        assert_eq!((buy(4000, 5, true), buy(8000, 2, false)), ("pistol", "full"));
        assert_eq!(price(&[7, 43, 43, 44, 45, 46, 48, 47]), 1950);
    }
}

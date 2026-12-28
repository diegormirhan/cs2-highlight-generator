//! What I did wrong in a match and what to improve, with no AI service: measured rules over the demo, each one counted for
//! the ten players, as they are who I am compared with. Who sees whom is ours: from the eyes to six points of the body,
//! against the walls of the map (`walls::Sight`), the smokes and the flashes. In 98% of the kills that went through no wall, it finds none.
//! A mistake costs what it took from the chance of winning the round (`Kill::swing`), less what a teammate took back.
//! The counting of each match is kept in `coach\`: it stays after the demo is deleted, and the tips come from it.
use crate::cine::{self, Smoke, Track, EYE};
use crate::config::{app_dir, err, write_atomic, Res, Settings};
use crate::demo::{Event, Match, TICKRATE};
use crate::plan::WEAPONS;
use crate::report::{self, named, who, Moment, Report, Start, Tip};
use crate::stats::{gun, name};
use crate::steam;
use crate::walls::Sight;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

type V3 = [f64; 3];

const VERSION: u32 = 3; // changes with what is counted: a match whose demo is still here is counted again
const STEP: i32 = 2; // ticks between two looks at everybody
const TRADE: i32 = 5 * TICKRATE;
const REACH: f64 = 800.0; // units (15 m) from who dies to a teammate who can still avenge them: 1 death in 4 is avenged up to there, 1 in 15 beyond
const LAST: usize = 15; // matches my usual value comes from
const SLOW: f64 = 650.0; // ms from sight to the first hit: the slowest quarter of 3549 fights of everybody takes longer; the middle one takes 500
const AWAY: f64 = 5.0; // degrees from the head: closer than that, the crosshair was already there
const HURRY: f64 = 90.0; // seconds into the round: a T without the bomb planted can wait no more
const SURE: f64 = 2.0; // standard errors: with less, luck alone makes a tip

// ---------- who sees whom ----------

const WIDE: f64 = 1.333; // tangents of half of what CS2 shows in 16:9: 106 by 74 degrees
const HIGH: f64 = 0.75;
const FOG: f64 = 140.0; // radius of a smoke, and how high its middle is: hides 1% of the kills CS2 says had no smoke in the way
const FOG_UP: f64 = 60.0;
const FADE: f64 = 1.5; // seconds: a flash fades over its last 3, so with less than this left the picture is half back

/// Where everybody was in a match, and what they could see.
struct Eyes {
    tracks: HashMap<String, Track>,
    sight: Option<Arc<Sight>>, // None: a map this CS2 does not have
    smokes: Vec<Smoke>,
    blind: HashMap<String, Vec<(i32, i32)>>, // from, until
}

/// Where an aim points to, its left and its top.
fn axes(pitch: f64, yaw: f64) -> [V3; 3] {
    let ((ps, pc), (ys, yc)) = (pitch.to_radians().sin_cos(), yaw.to_radians().sin_cos());
    [[pc * yc, pc * ys, -ps], [-ys, yc, 0.0], [ps * yc, ps * ys, pc]]
}
fn dot(a: &V3, b: &V3) -> f64 { a[0] * b[0] + a[1] * b[1] + a[2] * b[2] }
fn sub(a: &V3, b: &V3) -> V3 { std::array::from_fn(|i| a[i] - b[i]) }
fn eye(p: &[f64; 5]) -> V3 { [p[0], p[1], p[2] + EYE] }
fn degrees(a: &V3, b: &V3) -> f64 { (dot(a, b) / (dot(a, a) * dot(b, b)).sqrt().max(1e-9)).clamp(-1.0, 1.0).acos().to_degrees() }

/// Head, chest, hips, knees and the two shoulders, for who looks from `from`.
fn body(from: &V3, p: &[f64; 5]) -> [V3; 6] {
    let e = eye(p);
    let (x, y) = (e[0] - from[0], e[1] - from[1]);
    let l = x.hypot(y).max(1.0);
    [(0.0, 0.0), (0.0, 16.0), (0.0, 30.0), (0.0, 46.0), (13.0, 12.0), (-13.0, 12.0)].map(|(side, down)| [e[0] - y / l * side, e[1] + x / l * side, e[2] - down])
}

impl Eyes {
    fn new(demo: &Path, m: &Match, starts: &[Start], sight: Option<Arc<Sight>>) -> Res<Eyes> {
        let slots: HashMap<i64, String> = m.rows.iter().filter_map(|r| Some((r[8]? & 0xffff, named(r)?))).collect();
        let ticks = starts.iter().flat_map(|s| (s.from..=s.end).step_by(STEP as usize)).collect();
        let tracks = cine::tracks(demo, ticks)?.into_iter().filter_map(|(s, t)| Some((slots.get(&s)?.clone(), t))).collect();
        let events = m.events();
        let gone = |e: &Event| events.iter().find(|x| x.0.name == "smokegrenade_expired" && x.int("entityid") == e.int("entityid") && x.0.tick > e.0.tick).map(|x| x.0.tick);
        let smokes = events.iter().filter(|e| e.0.name == "smokegrenade_detonate")
            .map(|e| Smoke { up: e.0.tick, gone: gone(e).unwrap_or(e.0.tick + 21 * TICKRATE), at: [e.float("x"), e.float("y"), e.float("z")] }).collect();
        let mut blind: HashMap<String, Vec<(i32, i32)>> = HashMap::new();
        for e in events.iter().filter(|e| e.0.name == "player_blind") {
            let long = ((e.float("blind_duration") - FADE).max(0.0) * f64::from(TICKRATE)) as i32;
            if let Some(v) = who(e, "user") { blind.entry(v).or_default().push((e.0.tick, e.0.tick + long)) }
        }
        Ok(Eyes { tracks, sight, smokes, blind })
    }
    fn at(&self, id: &str, tick: i32) -> Option<&[f64; 5]> {
        let (t, p) = self.tracks.get(id)?;
        let i = t.partition_point(|x| *x <= f64::from(tick)).checked_sub(1)?;
        (f64::from(tick) - t[i] < 8.0).then(|| &p[i])
    }
    fn aim(&self, id: &str, tick: i32) -> Option<V3> {
        self.at(id, tick).map(|p| axes(p[3], p[4])[0])
    }
    fn blinded(&self, id: &str, tick: i32) -> bool {
        self.blind.get(id).is_some_and(|all| all.iter().any(|b| (b.0..b.1).contains(&tick)))
    }
    fn foggy(&self, a: &V3, b: &V3, tick: i32) -> bool {
        self.smokes.iter().filter(|s| (s.up + 32..s.gone).contains(&tick)).any(|s| {
            let (way, to) = (sub(b, a), sub(&[s.at[0], s.at[1], s.at[2] + FOG_UP], a));
            let k = (dot(&way, &to) / dot(&way, &way).max(1.0)).clamp(0.0, 1.0);
            let off: V3 = std::array::from_fn(|i| to[i] - way[i] * k);
            dot(&off, &off) < FOG * FOG
        })
    }
    /// Whether some part of `v` is on the screen of `a`, with no wall, smoke or flash over it.
    fn sees(&self, a: &str, v: &str, tick: i32) -> bool {
        let (Some(sight), Some(me), Some(them)) = (&self.sight, self.at(a, tick), self.at(v, tick)) else { return false };
        if self.blinded(a, tick) { return false }
        let from = eye(me);
        let [ahead, left, up] = axes(me[3], me[4]);
        body(&from, them).iter().any(|p| {
            let d = sub(p, &from);
            let x = dot(&d, &ahead);
            x > 0.0 && dot(&d, &left).abs() < WIDE * x && dot(&d, &up).abs() < HIGH * x && !self.foggy(&from, p, tick) && sight.clear(&from, p)
        })
    }
    /// Since when `a` has had `v` in sight, without losing them for more than an eighth of a second.
    fn since(&self, a: &str, v: &str, tick: i32, from: i32) -> Option<i32> {
        const LONG: i32 = 3 * TICKRATE;
        let (mut first, mut last) = (None, tick);
        for t in (from.max(tick - LONG)..=tick).rev().step_by(STEP as usize) {
            if self.sees(a, v, t) { (first, last) = (Some(t), t) } else if last - t > TICKRATE / 8 { break }
        }
        first
    }
    /// How far the middle of the screen of `a` is from the head of `v`, in degrees.
    fn off(&self, a: &str, v: &str, tick: i32) -> Option<f64> {
        Some(degrees(&self.aim(a, tick)?, &sub(&eye(self.at(v, tick)?), &eye(self.at(a, tick)?))))
    }
    /// Units a second, over the ground.
    fn speed(&self, id: &str, tick: i32) -> Option<f64> {
        let (a, b) = (self.at(id, tick - 2 * STEP)?, self.at(id, tick)?);
        Some((b[0] - a[0]).hypot(b[1] - a[1]) * f64::from(TICKRATE) / f64::from(2 * STEP))
    }
    fn far(&self, a: &str, b: &str, tick: i32) -> Option<f64> {
        let (a, b) = (self.at(a, tick)?, self.at(b, tick)?);
        Some((a[0] - b[0]).hypot(a[1] - b[1]).hypot(2.0 * (a[2] - b[2]))) // another floor is farther than it looks
    }
}

/// The walls of the last map: the next match is often in it.
fn sight(map: &str) -> Res<Arc<Sight>> {
    let mut last = SIGHT.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, s)) = last.as_ref().filter(|l| l.0 == map) { return Ok(s.clone()) }
    let new = Arc::new(steam::find_cs2(&Settings::load().cs2_dir).and_then(|cs2| Sight::read(&cs2, map))?);
    *last = Some((map.into(), new.clone()));
    Ok(new)
}
static SIGHT: Mutex<Option<(String, Arc<Sight>)>> = Mutex::new(None);

/// Gives back the memory of the walls: CS2 is opening.
pub fn forget() {
    *SIGHT.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

// ---------- the counting ----------

/// A measure: a value for each event (a shot, a death, a flash). The value of a player is their average, or the middle one.
struct Kind {
    id: &'static str,
    unit: &'static str, // "%": each event is a yes or a no
    more: bool,         // is better
    middle: bool,
    least: u32, // events in a match for it to say something
}
const fn kind(id: &'static str, unit: &'static str, more: bool, middle: bool, least: u32) -> Kind { Kind { id, unit, more, middle, least } }
/// The first `TELL` go along with the rating of the ten in each match (rank correlation over 22 matches, from 0.2 to 0.5:
/// `real_measures`), so they can become tips; `accuracy` has no plays of its own, as its tip is the one of `spray`. The others
/// stay between -0.15 and 0.1: too rare or too even in one match to say who played well. They are only shown.
const TELL: usize = 9;
const KINDS: [Kind; 16] = [
    kind("crosshair", "°", false, true, 6),
    kind("damage_time", "ms", false, true, 6),
    kind("accuracy", "%", true, false, 40),
    kind("heads", "%", true, false, 12),
    kind("spray", "%", true, false, 25),
    kind("stopping", "%", true, false, 10),
    kind("openings", "%", true, false, 4),
    kind("trades", "%", true, false, 5),
    kind("lead", "%", false, false, 5),
    kind("alone", "%", false, false, 6),
    kind("avenged", "%", true, false, 6),
    kind("blind", "%", false, false, 6),
    kind("flashes", "", true, false, 5),
    kind("mates", "", false, false, 5),
    kind("he", "", true, false, 4),
    kind("unused", "", false, false, 6),
];

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Tally {
    n: u32,
    sum: f64,
    #[serde(default)]
    apart: u32, // the ones that say something new: the shots of a burst, or the hits of a fight, are alike
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    all: Vec<f32>, // only of the ones whose middle counts
}

impl Tally {
    fn put(&mut self, k: &Kind, x: f64, apart: bool) {
        self.n += 1;
        self.apart += apart as u32;
        self.sum += x;
        if k.middle { self.all.push((x * 10.0).round() as f32 / 10.0) }
    }
    fn join(&mut self, other: &Tally) {
        self.n += other.n;
        self.apart += other.apart;
        self.sum += other.sum;
        self.all.extend(&other.all);
    }
    fn value(&self, k: &Kind) -> Option<f64> {
        if self.n == 0 { return None }
        let scale = if k.unit == "%" { 100.0 } else { 1.0 };
        if k.middle { median(self.all.iter().map(|x| f64::from(*x)).collect()) } else { Some(scale * self.sum / f64::from(self.n)) }
    }
    /// How much the value can be off by chance: one standard error. `other`, what it is compared with, keeps a 0% or 100% of few events from looking certain.
    fn error(&self, k: &Kind, other: f64) -> f64 {
        let n = f64::from(self.apart.max(1));
        if k.unit == "%" { return [other, self.value(k).unwrap_or(0.0)].map(|p| p * (100.0 - p)).iter().fold(400.0, |a, b| b.max(a)).sqrt() / n.sqrt() }
        let mut all = self.all.clone();
        all.sort_by(f32::total_cmp);
        1.253 * f64::from(all[all.len() * 3 / 4] - all[all.len() / 4]) / 1.349 / n.sqrt()
    }
}

fn median(mut all: Vec<f64>) -> Option<f64> {
    all.sort_by(f64::total_cmp);
    let n = all.len();
    (n > 0).then(|| (all[(n - 1) / 2] + all[n / 2]) / 2.0)
}

/// A play of mine that shows a measure at its best or worst. `who`: the other one in it; `a` and `b`: what the note says.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Play {
    id: String,
    good: bool,
    round: i32,
    tick: i32,
    t: f64,
    cost: f64, // chance of winning the round it took, or gave
    who: String,
    a: f64,
    b: f64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Row {
    me: bool,
    rating: f64,
    of: BTreeMap<String, Tally>,
}

/// What is kept of a match.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Facts {
    me: String,
    date: i64, // ms
    rows: Vec<Row>,
    plays: Vec<Play>,
    #[serde(default)]
    unread: Option<String>, // the map, if its walls could not be read: it has no aim measures
}

struct Shot { tick: i32, gun: String, hit: bool, seen: bool, still: bool, low: bool, burst: usize, from: i32 } // `low`: crouched; `burst`: shots of the one it is in, which starts at `from`
struct Hurt { tick: i32, a: String, v: String, gun: String, head: bool }

fn sniper(gun: &str) -> bool { ["awp", "ssg08", "scar20", "g3sg1"].contains(&gun) }

/// How fast a rifle lets who carries it run. None: not a rifle.
fn rifle(gun: &str) -> Option<f64> {
    Some(match gun { "ak47" | "galilar" => 215.0, "m4a1" | "m4a1_silencer" => 225.0, "famas" | "aug" => 220.0, "sg556" => 210.0, _ => return None })
}

/// The shots of a round, by player.
fn shots(here: &[&Event], hurts: &[Hurt], eyes: &Eyes, sees: impl Fn(&str, i32) -> bool) -> HashMap<String, Vec<Shot>> {
    let mut all: HashMap<String, Vec<Shot>> = HashMap::new();
    for e in here.iter().filter(|e| e.0.name == "weapon_fire") {
        let (Some(p), gun_, tick) = (who(e, "user"), name(e), e.0.tick) else { continue };
        if !gun(&gun_) { continue }
        let hit = hurts.iter().any(|h| h.a == p && (tick..=tick + 1).contains(&h.tick));
        let still = rifle(&gun_).is_some_and(|max| eyes.speed(&p, tick).is_some_and(|v| v < 0.34 * max));
        let low = eyes.at(&p, tick).is_some_and(|at| e.float("user_Z") - at[2] > 4.0); // `tracks` takes the crouch off the height
        let seen = sees(&p, tick);
        all.entry(p).or_default().push(Shot { tick, gun: gun_, hit, seen, still, low, burst: 0, from: 0 });
    }
    for mine in all.values_mut() {
        let mut from = 0;
        for i in 1..=mine.len() {
            if i < mine.len() && mine[i].gun == mine[i - 1].gun && mine[i].tick - mine[i - 1].tick <= TICKRATE / 5 { continue }
            let (long, first) = (i - from, mine[from].tick);
            for s in &mut mine[from..i] { (s.burst, s.from) = (long, first) }
            from = i;
        }
    }
    all
}

fn count(m: &Match, r: &Report, eyes: &Eyes) -> Facts {
    let events = m.events();
    let me = r.me.clone().unwrap_or_default();
    let mut rows: BTreeMap<String, BTreeMap<&'static str, Tally>> = BTreeMap::new();
    let mut put = |p: &str, id: &'static str, x: f64, apart: bool| {
        let k = KINDS.iter().chain(&EXTRA).find(|k| k.id == id).unwrap();
        rows.entry(p.into()).or_default().entry(id).or_default().put(k, x, apart);
    };
    let mut plays: Vec<Play> = vec![];
    let called = |id: &str| r.players.iter().find(|p| p.id == id).map_or(String::new(), |p| p.name.clone());

    for (s, rd) in report::starts(m, &events).iter().zip(&r.rounds) {
        for p in s.who.keys() { put(p, "rounds", 1.0, true) }
        let here: Vec<&Event> = events.iter().filter(|e| (s.from..=s.end).contains(&e.0.tick)).collect();
        let sec = |tick: i32| f64::from(tick - s.from) / f64::from(TICKRATE);
        let side = |p: &str| s.who.get(p).map(|w| w.0);
        let enemies = |a: &str, v: &str| matches!((side(a), side(v)), (Some(a), Some(v)) if a != v);
        let deaths: Vec<&report::Kill> = rd.kills.iter().filter(|k| (s.from..=s.end).contains(&k.tick) && s.who.contains_key(&k.victim)).collect();
        let died: HashMap<&str, i32> = deaths.iter().rev().map(|k| (k.victim.as_str(), k.tick)).collect();
        let alive = |p: &str, t: i32| s.who.contains_key(p) && died.get(p).is_none_or(|d| t < *d);
        let mates = |p: &str, t: i32| -> Vec<&String> { s.who.keys().filter(|q| *q != p && side(q) == side(p) && alive(q, t)).collect() };
        let foes = |p: &str, t: i32| s.who.keys().filter(|q| enemies(p, q) && alive(q, t)).count();
        // Who killed `k.by` after it, in time to avenge the victim.
        let avenger = |k: &report::Kill| deaths.iter().find(|d| k.by.as_ref() == Some(&d.victim) && (k.tick..=k.tick + TRADE).contains(&d.tick) && d.by.as_ref().is_some_and(|b| enemies(b, &d.victim)));
        // What the death of the victim cost in the end.
        let lost = |k: &report::Kill| (k.swing - avenger(k).map_or(0.0, |d| d.swing)).max(0.0);
        let mut play = |id: &str, good: bool, tick: i32, cost: f64, who: &str, a: f64, b: f64| {
            plays.push(Play { id: id.into(), good, round: s.n, tick, t: (sec(tick) * 100.0).round() / 100.0, cost, who: called(who), a, b })
        };

        let hurts: Vec<Hurt> = here.iter().filter(|e| e.0.name == "player_hurt").filter_map(|e| {
            let (a, v) = (who(e, "attacker")?, who(e, "user")?);
            enemies(&a, &v).then(|| Hurt { tick: e.0.tick, gun: name(e), head: e.str("hitgroup") == "head", a, v })
        }).collect();
        // The enemy's last breath is still a shot at them.
        let shots = shots(&here, &hurts, eyes, |p, t| s.who.keys().any(|v| enemies(p, v) && alive(v, t - 1) && eyes.sees(p, v, t)));
        for (p, all) in &shots {
            let mut last = HashMap::new();
            for x in all.iter().filter(|x| x.seen && !sniper(&x.gun)) {
                let mut shot = |id: &'static str, yes: bool| put(p, id, yes as i32 as f64, last.insert(id, x.from) != Some(x.from));
                shot("accuracy", x.hit);
                if rifle(&x.gun).is_none() { continue }
                if !x.low { shot("stopping", x.still) } // crouched, nobody runs
                if x.burst >= 3 { shot("spray", x.hit) }
            }
        }

        // Fights, by their first hit.
        for (i, h) in hurts.iter().enumerate().filter(|h| gun(&h.1.gun) && !sniper(&h.1.gun)) {
            let again = hurts[..i].iter().any(|b| b.a == h.a && b.v == h.v && h.tick - b.tick < 3 * TICKRATE);
            put(&h.a, "heads", h.head as i32 as f64, !again);
            if again { continue }
            let Some(first) = eyes.since(&h.a, &h.v, h.tick, s.from).filter(|f| h.tick - f < 2 * TICKRATE) else { continue };
            let (Some(then), Some(now)) = (eyes.aim(&h.a, first), eyes.aim(&h.a, h.tick)) else { continue };
            let (turn, ms) = (degrees(&then, &now), f64::from(h.tick - first) * 1000.0 / f64::from(TICKRATE));
            put(&h.a, "crosshair", turn, true);
            if ms < 1000.0 { put(&h.a, "damage_time", ms, true) } // longer, they were waiting
            let kill = deaths.iter().find(|d| d.victim == h.v && d.by.as_ref() == Some(&h.a) && d.tick - h.tick < TICKRATE);
            if let Some(k) = kill.filter(|_| h.a == me) {
                if turn <= 4.0 { play("crosshair", true, k.tick, k.swing, &h.v, turn, 0.0) }
                if ms <= 350.0 { play("damage_time", true, k.tick, k.swing, &h.v, ms, 0.0) }
            }
        }

        let mut avenged = HashSet::new();
        for k in &deaths {
            let v = k.victim.as_str();
            let duel = k.by.as_deref().filter(|a| enemies(a, v));
            let Some(a) = duel else { continue };
            let seen = eyes.since(v, a, k.tick, s.from);
            if seen.is_some() {
                put(a, "faced", 1.0, true);
                put(v, "faced", 0.0, true);
            }
            let near = mates(v, k.tick).iter().filter_map(|q| eyes.far(q, v, k.tick)).fold(f64::INFINITY, f64::min);
            let lost = lost(k);
            put(v, "blind", eyes.blinded(v, k.tick) as i32 as f64, true);
            put(v, "unused", f64::from(report::bag(m, v, s.from, k.tick)), true);
            if near.is_finite() {
                put(v, "alone", (near > REACH) as i32 as f64, true);
                put(v, "avenged", avenger(k).is_some() as i32 as f64, true);
            }
            if k.opening {
                put(a, "openings", 1.0, true);
                put(v, "openings", 0.0, true);
                if a == me { play("openings", true, k.tick, k.swing, v, sec(k.tick), 0.0) }
            }
            // The teammates close enough to avenge this one, if nobody else did nor the round ended before.
            let by = avenger(k).and_then(|d| d.by.as_ref());
            let late = by.is_none() && s.end < k.tick + TRADE;
            let close: Vec<&String> = mates(v, k.tick).into_iter().filter(|q| !late && eyes.far(q, v, k.tick).is_some_and(|d| d <= REACH)).collect();
            for q in close.iter().copied() {
                if by.map_or(!alive(q, k.tick + TICKRATE), |b| b != q) { continue } // or who died with them
                put(q, "trades", by.is_some() as i32 as f64, true);
                if *q != me { continue }
                match avenger(k) {
                    Some(d) => if avenged.insert(d.tick) { play("trades", true, d.tick, d.swing, v, sec(d.tick) - sec(k.tick), 0.0) }, // one kill may avenge two
                    None => {
                        // Who answered some other way, or died trying, did not stand by.
                        let then = k.tick..=k.tick + TRADE;
                        let busy = deaths.iter().any(|d| then.contains(&d.tick) && (d.victim == me || d.by.as_ref() == Some(&me) && enemies(&me, &d.victim))) || hurts.iter().any(|h| then.contains(&h.tick) && h.a == me && h.v == a);
                        if !busy { play("trades", false, k.tick, k.swing / close.len() as f64, v, eyes.far(q, v, k.tick).unwrap_or(0.0), 0.0) }
                    }
                }
            }

            if a == me && gun(&k.weapon) && !sniper(&k.weapon) {
                let all: Vec<&Shot> = shots.get(&me).into_iter().flatten().filter(|x| x.seen && (k.tick - 2 * TICKRATE..=k.tick).contains(&x.tick)).collect();
                let hits = all.iter().filter(|x| x.hit).count();
                if all.len() >= 5 && all.last().is_some_and(|x| x.burst >= 5) && hits * 2 >= all.len() { play("spray", true, k.tick, k.swing, v, hits as f64, all.len() as f64) }
                if all.first().is_some_and(|x| rifle(&x.gun).is_some() && x.still) { play("stopping", true, k.tick, k.swing, v, 0.0, 0.0) }
                if k.head { play("heads", true, k.tick, k.swing, v, 0.0, 0.0) }
            }
            if v != me { continue }
            let mut died = |id: &str, a_: f64, b: f64| play(id, false, k.tick, lost, a, a_, b);
            let ct = side(v) == Some(1);
            if k.opening { died("openings", sec(k.tick), ct as i32 as f64) }
            let (ours, theirs) = (mates(v, k.tick).len() + 1, foes(v, k.tick));
            // Whose turn it is to go to the others, by the bomb and the clock, has no lead to wait on.
            let hurry = if rd.plant.is_some_and(|p| p <= sec(k.tick)) { ct } else { !ct && sec(k.tick) > HURRY };
            if ours > theirs && !rd.won && !hurry && lost > 0.0 { died("lead", ours as f64, theirs as f64) }
            // The duel itself, only with the enemy in sight and a gun in my hands that is not a sniper.
            let hand = here.iter().find(|e| e.0.name == "player_death" && e.0.tick == k.tick && who(e, "user").as_deref() == Some(v)).map_or(String::new(), |e| e.str("user_active_weapon_name"));
            if !WEAPONS.iter().any(|w| w.1 == hand && gun(w.0) && !sniper(w.0)) { continue }
            let Some(first) = seen else { continue };
            let at_them: Vec<&Shot> = shots.get(v).into_iter().flatten().filter(|x| x.seen && x.tick >= first && !sniper(&x.gun)).collect();
            let hits: Vec<&Hurt> = hurts.iter().filter(|h| h.a == v && h.v == a && h.tick >= first).collect();
            let off = eyes.off(v, a, first).unwrap_or(0.0);
            if hits.is_empty() {
                let turned = hurts.iter().any(|h| h.a == a && h.v == v && h.tick < first && first - h.tick < 3 * TICKRATE); // hit from where they were not looking
                if off >= 15.0 && !turned { died("crosshair", off, 0.0) }
                let ms = f64::from(k.tick - first) * 1000.0 / f64::from(TICKRATE);
                if ms >= SLOW && off > AWAY { died("damage_time", ms, 0.0) } // with the crosshair there, it was the shots that missed
            }
            let rifles: Vec<_> = at_them.iter().filter(|x| rifle(&x.gun).is_some()).collect();
            let moving = rifles.iter().filter(|x| !x.still).count();
            if moving * 2 > rifles.len() { died("stopping", moving as f64, rifles.len() as f64) }
            let hit = at_them.iter().filter(|x| x.hit).count();
            let far = eyes.far(v, a, k.tick).is_some_and(|d| d > REACH); // up close, a long burst is right
            if far && rifles.len() >= 5 && rifles.iter().any(|x| x.burst >= 5) && hit <= 1 { died("spray", hit as f64, rifles.len() as f64) }
            if hits.len() >= 2 && hits.iter().all(|h| !h.head) { died("heads", hits.len() as f64, 0.0) }
        }

        // The rounds a side was ahead in men, and lost.
        for t in 0..2 {
            let of = |t: usize, tick: i32| s.who.iter().filter(|p| p.1 .0 == t && alive(p.0, tick)).count();
            let ahead = deaths.iter().any(|k| of(t, k.tick + 1) > of(1 - t, k.tick + 1) && of(1 - t, k.tick + 1) > 0);
            let ours = s.who.get(&me).is_some_and(|w| w.0 == t) || !s.who.contains_key(&me) && r.players.iter().any(|p| p.mine && side(&p.id) == Some(t));
            if ahead { for p in s.who.iter().filter(|p| p.1 .0 == t) { put(p.0, "lead", (rd.won != ours) as i32 as f64, true) } }
        }

        for g in r.nades.iter().filter(|g| g.round == s.n && s.who.contains_key(&g.by)) {
            match g.kind.as_str() {
                "flash" => {
                    put(&g.by, "flashes", f64::from(g.enemies), true);
                    put(&g.by, "mates", f64::from(g.mates), true);
                }
                "he" => put(&g.by, "he", f64::from(g.damage), true),
                _ => {}
            }
        }
    }
    let rows = r.players.iter().map(|p| {
        let mut of = rows.remove(&p.id).unwrap_or_default();
        if let Some(n) = of.remove("rounds").map(|t| t.n) {
            of.insert("kpr", Tally { n, sum: f64::from(p.kills), ..Default::default() });
            if let Some(adr) = p.adr { of.insert("adr", Tally { n, sum: adr * f64::from(n), ..Default::default() }); }
        }
        Row { me: p.me, rating: p.rating.unwrap_or(0.0), of: of.into_iter().map(|(k, t)| (k.to_string(), t)).collect() }
    }).collect();
    Facts { me, date: r.date, rows, plays, unread: eyes.sight.is_none().then(|| m.map.clone()) }
}

// ---------- keeping it ----------

/// One folder for each account.
fn folder(me: &str) -> PathBuf {
    app_dir().join("coach").join(me)
}

fn file(demo: &Path, me: &str) -> PathBuf {
    folder(me).join(format!("{}.v{VERSION}.json", demo.file_stem().unwrap_or_default().to_string_lossy()))
}

fn read(file: &Path, me: &str) -> Option<Facts> {
    serde_json::from_str::<Facts>(&std::fs::read_to_string(file).ok()?).ok().filter(|f| f.me == me)
}

/// Whether this version already counted it for this account, with the walls of its map if they can be read.
pub fn done(demo: &Path, me: &str) -> bool {
    read(&file(demo, me), me).is_some_and(|f| f.unread.is_none_or(|map| sight(&map).is_err()))
}

/// Counts a match from its report and keeps it.
pub fn add(m: &Match, r: &Report, demo: &Path) -> Res<()> {
    let walls = sight(&m.map);
    if let Err(e) = &walls { crate::log(&format!("No aim measures in {}: {e}", m.map)) }
    let facts = count(m, r, &Eyes::new(demo, m, &report::starts(m, &m.events()), walls.ok())?);
    let (dir, new) = (folder(&facts.me), file(demo, &facts.me));
    std::fs::create_dir_all(&dir).map_err(err)?;
    write_atomic(&new, &serde_json::to_string(&facts).map_err(err)?)?;
    let stem = format!("{}.v", demo.file_stem().unwrap_or_default().to_string_lossy());
    for old in std::fs::read_dir(dir).into_iter().flatten().flatten().map(|f| f.path()) { // of older versions
        if old != new && old.file_name().is_some_and(|n| n.to_string_lossy().starts_with(&stem)) { let _ = std::fs::remove_file(old); }
    }
    Ok(())
}

/// My matches counted so far, oldest first.
fn known(me: &str) -> Vec<Facts> {
    let mut all: Vec<_> = std::fs::read_dir(folder(me)).into_iter().flatten().flatten().filter_map(|f| Some((f.file_name(), read(&f.path(), me)?))).collect();
    all.sort_by(|a, b| (b.1.date, &b.0).cmp(&(a.1.date, &a.0)));
    all.dedup_by_key(|f| f.1.date); // the app may have closed before an older version of it was deleted
    all.into_iter().rev().map(|f| f.1).collect()
}

// ---------- the tips ----------

/// My tally of a measure over some matches.
fn mine(of: &[Facts], id: &str) -> Tally {
    let mut all = Tally::default();
    for t in of.iter().flat_map(|f| &f.rows).filter(|r| r.me).filter_map(|r| r.of.get(id)) { all.join(t) }
    all
}

/// The value of each other player in each match, from worst to best.
fn others(of: &[Facts], k: &Kind) -> Vec<f64> {
    let mut all: Vec<f64> = of.iter().flat_map(|f| &f.rows).filter(|r| !r.me).filter_map(|r| r.of.get(k.id).filter(|t| t.n >= k.least)?.value(k)).collect();
    all.sort_by(|a, b| if k.more { a.total_cmp(b) } else { b.total_cmp(a) });
    all
}

/// My usual value: the middle one of my last matches.
fn usual(past: &[Facts], k: &Kind) -> Option<f64> {
    let last: Vec<f64> = past.iter().rev().filter_map(|f| f.rows.iter().find(|r| r.me)?.of.get(k.id).filter(|t| t.n >= k.least)?.value(k)).take(LAST).collect();
    if last.len() < 5 { return None }
    median(last)
}

/// What to say about `now`, one match or the last ones: at most 3 things to fix, the dearest first, and 2 to keep.
fn tips(now: &[Facts], past: &[Facts]) -> Vec<Tip> {
    let many = now.len() > 1;
    struct Case<'a> { k: &'a Kind, edge: f64, fix: bool, say: Said }
    let cases: Vec<Case> = KINDS[..TELL].iter().filter_map(|k| {
        let (tally, others) = (mine(now, k.id), others(now, k));
        if tally.n < k.least || others.len() < 5 { return None }
        let (value, lobby, usual, best) = (tally.value(k)?, median(others.clone())?, usual(past, k), others[(others.len() - 1) * 3 / 4]);
        // How far my value is from another one, in standard errors: above 0 it is better.
        let than = |x: f64| (value - x) * if k.more { 1.0 } else { -1.0 } / tally.error(k, x).max(1e-6);
        let mine = usual.map_or(0.0, than);
        // Clearly worse than the middle one of them; or than my usual, if not as good as them either.
        let fix = than(lobby) <= -SURE || mine <= -SURE && than(lobby) < 0.0;
        let edge = if usual.is_none() || mine >= 0.5 { than(lobby) } else { 0.0 }; // what is always so is no news
        Some(Case { k, edge, fix, say: Said { value, usual, others: lobby, best, n: tally.n, matches: now.len(), up: mine >= 1.0 } })
    }).collect();
    let mut told: HashSet<(i64, i32)> = HashSet::new();
    let plays = |k: &Kind, good: bool, told: &HashSet<(i64, i32)>| -> Vec<(i64, &Play)> {
        now.iter().flat_map(|f| f.plays.iter().map(|p| (f.date, p))).filter(|(d, p)| p.id == k.id && p.good == good && !told.contains(&(*d, p.tick))).collect()
    };
    let mut out = vec![];
    let mut left: Vec<&Case> = cases.iter().filter(|c| c.fix).collect();
    while out.len() < 3 {
        // A death already told belongs to that tip: the others count without it.
        let next = left.iter().enumerate().map(|(i, c)| { let p = plays(c.k, false, &told); (p.iter().map(|p| p.1.cost).sum::<f64>(), i, p) })
            .filter(|x| if many { x.2.len() >= 5 && x.0 >= 1.0 } else { x.2.len() >= 3 && x.0 >= 0.3 }).max_by(|a, b| a.0.total_cmp(&b.0));
        let Some((cost, i, plays)) = next else { break };
        told.extend(plays.iter().map(|(d, p)| (*d, p.tick)));
        let c = left.remove(i);
        out.push(tip(c.k, false, Some(cost), &c.say, plays));
    }
    let mut good: Vec<&Case> = cases.iter().filter(|c| !c.fix && c.edge >= if many { 2.0 } else { 1.0 }).collect();
    good.sort_by(|a, b| b.edge.total_cmp(&a.edge));
    let praise: Vec<_> = good.into_iter().filter_map(|c| {
        let plays = plays(c.k, true, &HashSet::new());
        (plays.len() >= 2).then(|| tip(c.k, true, None, &c.say, plays))
    }).take(2).collect();
    out.extend(praise);
    out
}

fn decimal(x: f64, places: usize) -> String {
    let s = format!("{x:.places$}");
    if crate::lang::pt() { s.replace('.', ",") } else { s }
}

fn shown(k: &Kind, x: f64) -> String {
    match k.unit { "%" => format!("{x:.0}%"), "ms" => format!("{x:.0} ms"), _ => format!("{}°", decimal(x, 1)) }
}

/// The numbers of a tip. `others`: the middle one of them; `best`: their best quarter; `up`: better than my usual.
struct Said { value: f64, usual: Option<f64>, others: f64, best: f64, n: u32, matches: usize, up: bool }

fn tip(k: &Kind, good: bool, cost: Option<f64>, s: &Said, mut plays: Vec<(i64, &Play)>) -> Tip {
    let count = plays.len() as i32;
    let ct = plays.iter().filter(|p| p.1.b == 1.0).count() * 2 > plays.len();
    plays.sort_by(|a, b| b.1.cost.total_cmp(&a.1.cost));
    plays.truncate(6);
    plays.sort_by_key(|p| (p.0, p.1.tick));
    let many = s.matches > 1;
    let (title, text) = words(k.id, good, count, ct);
    let (value, others, best) = (shown(k, s.value), shown(k, s.others), shown(k, s.best));
    let mut numbers = match (many, good) {
        (false, _) => t!("In this match it was {value}, over {} plays; for the others, {others}.", "Nesta partida foram {value}, em {} lances; para os outros, {others}.", s.n),
        (_, false) => t!("In your last {} matches it was {value}; for the others, {others}, and {best} for the best quarter of them.", "Nas suas últimas {} partidas foram {value}; para os outros, {others}, e {best} para o melhor quarto deles.", s.matches),
        _ => t!("In your last {} matches it was {value}; for the others, {others}.", "Nas suas últimas {} partidas foram {value}; para os outros, {others}.", s.matches),
    };
    if !good && s.up { numbers += tr!(" You are already better than before.", " Você já melhorou em relação a antes.") }
    Tip {
        id: k.id.into(), kind: if good { "keep" } else { "fix" }.into(), title, text: format!("{text} {numbers}"), count,
        cost: cost.map(|c| (c * 10.0).round() / 10.0).filter(|c| *c > 0.0), usual: s.usual.map(|u| shown(k, u)), value,
        moments: plays.into_iter().map(|(date, p)| Moment { round: p.round, tick: p.tick, t: p.t, note: note(p), matched: many.then_some(date) }).collect(),
    }
}

/// The name of a measure and what it counts.
fn about(id: &str) -> (&'static str, &'static str) {
    match id {
        "crosshair" => (tr!("Crosshair placement", "Posição da mira"), tr!("How far you turn from the moment the enemy appears to your first hit. Without snipers.", "Quanto você vira a mira desde que o inimigo aparece até o primeiro acerto. Sem snipers.")),
        "damage_time" => (tr!("Time to hit", "Tempo até acertar"), tr!("From the moment the enemy appears to your first hit. More than 1 s doesn't count.", "Desde que o inimigo aparece até o primeiro acerto. Mais de 1 s não conta.")),
        "accuracy" => (tr!("Accuracy", "Precisão"), tr!("Shots that hit, with an enemy in sight. Without snipers.", "Tiros que acertam, com um inimigo à vista. Sem snipers.")),
        "heads" => (tr!("Shots to the head", "Tiros na cabeça"), tr!("Of the shots that hit. Without snipers.", "Dos tiros que acertam. Sem snipers.")),
        "spray" => (tr!("Spray", "Spray"), tr!("Shots that hit, in rifle bursts of 3 or more with an enemy in sight.", "Tiros que acertam, em rajadas de rifle de 3 ou mais com um inimigo à vista.")),
        "stopping" => (tr!("Stopping to shoot", "Parar para atirar"), tr!("Rifle shots that leave with you slow enough for them to be precise.", "Tiros de rifle que saem com você devagar o bastante para serem precisos.")),
        "openings" => (tr!("First duel of the round", "Primeiro duelo do round"), tr!("Of the ones you were in, how many you won.", "Dos que você disputou, quantos venceu.")),
        "trades" => (tr!("Avenging teammates", "Vingar colegas"), tr!("Teammates who died up to 15 m from you, and whose killer you killed within 5 s.", "Colegas que morreram a até 15 m de você e que você vingou em até 5 s.")),
        "alone" => (tr!("Deaths alone", "Mortes sozinho"), tr!("With no teammate up to 15 m away, close enough to avenge you.", "Sem nenhum colega a até 15 m, perto o bastante para vingar você.")),
        "avenged" => (tr!("Deaths avenged", "Mortes vingadas"), tr!("A teammate killed who killed you within 5 s.", "Um colega matou quem matou você em até 5 s.")),
        "blind" => (tr!("Deaths while blind", "Mortes cego"), tr!("With the screen still white from a flash.", "Com a tela ainda branca de uma flash.")),
        "flashes" => (tr!("Enemies per flash", "Inimigos por flash"), tr!("The ones blind for more than 1.1 s.", "Os que ficam cegos por mais de 1,1 s.")),
        "mates" => (tr!("Teammates per flash", "Colegas por flash"), tr!("The ones your flashes blind for more than 1.1 s.", "Os que as suas flashes cegam por mais de 1,1 s.")),
        "he" => (tr!("Damage per HE", "Dano por HE"), tr!("Health each HE grenade takes from enemies.", "Vida que cada granada HE tira dos inimigos.")),
        "unused" => (tr!("Grenades unused", "Granadas sem usar"), tr!("What the ones you still had when dying cost, in dollars.", "Quanto custaram, em dólares, as que ainda estavam com você ao morrer.")),
        _ => (tr!("Leads lost", "Vantagens perdidas"), tr!("Rounds your team lost after having more players alive.", "Rounds que seu time perdeu depois de ter mais jogadores vivos.")),
    }
}

/// The title of a tip and what to do about it. `n`: how many plays show it; `ct`: most of the first deaths were on that side.
fn words(id: &str, good: bool, n: i32, ct: bool) -> (String, String) {
    let (title, text) = match (id, good) {
        ("crosshair", false) => (tr!("Keep your crosshair where the enemy will appear", "Deixe a mira onde o inimigo vai aparecer"), t!("In {n} lost duels the enemy showed up far from it. Before each corner, bring it to head height, at the edge they come from.", "Em {n} duelos perdidos o inimigo apareceu longe dela. Antes de cada quina, leve a mira à altura da cabeça, na beirada de onde ele sai.")),
        ("crosshair", _) => (tr!("Your crosshair was already in place", "Sua mira já estava no lugar"), t!("In {n} kills there was almost nothing to correct when the enemy appeared. Keep looking at the next corner before you get to it.", "Em {n} kills quase não houve o que corrigir quando o inimigo apareceu. Continue mirando na próxima quina antes de chegar nela.")),
        ("damage_time", false) => (tr!("Be ready to shoot before you peek", "Entre no ângulo pronto para atirar"), t!("In {n} deaths the enemy showed up away from your crosshair and stayed in sight for {} s or more, longer than most first hits take. Choose one place to look at before you show yourself.", "Em {n} mortes o inimigo apareceu fora da sua mira e ficou à vista por {} s ou mais, acima do que leva a maioria dos primeiros acertos. Escolha um lugar para olhar antes de aparecer.", decimal(SLOW / 1000.0, 2))),
        ("damage_time", _) => (tr!("You hit before they react", "Você acerta antes de eles reagirem"), t!("In {n} kills your first hit came within 350 ms of seeing the enemy. Take the duels where you know where they are.", "Em {n} kills o primeiro acerto veio em até 350 ms depois de ver o inimigo. Procure os duelos em que você sabe onde ele está.")),
        ("heads", false) => (tr!("Raise your crosshair", "Suba a mira"), t!("In {n} lost duels you hit twice or more and never the head. Start at head height, instead of climbing during the spray.", "Em {n} duelos perdidos você acertou duas vezes ou mais e nenhuma na cabeça. Comece na altura da cabeça, em vez de subir durante o spray.")),
        ("heads", _) => (tr!("Your shots go to the head", "Seus tiros vão na cabeça"), t!("{n} kills ended that way. The height of your crosshair is right: don't lower it when you run.", "{n} kills terminaram assim. A altura da sua mira está certa: não a baixe quando correr.")),
        ("spray", false) => (tr!("Shoot shorter bursts", "Atire em rajadas mais curtas"), t!("In {n} deaths you fired 5 rifle shots or more from over 15 m and hit one at most. At that distance, fire 2 or 3, let the weapon settle and start again.", "Em {n} mortes você deu 5 tiros de rifle ou mais, a mais de 15 m, e acertou no máximo um. Dessa distância, dê 2 ou 3, deixe a arma assentar e recomece.")),
        ("spray", _) => (tr!("Your spray is under control", "Seu spray está sob controle"), t!("In {n} kills, half or more of a long burst hit. It is a safe choice for you up close.", "Em {n} kills, metade ou mais de uma rajada longa acertou. De perto, é uma escolha segura para você.")),
        ("stopping", false) => (tr!("Stop before you shoot", "Pare antes de atirar"), t!("In {n} deaths most of your rifle shots left while you were still moving, when they go anywhere. Tap the opposite key and only then shoot.", "Em {n} mortes a maioria dos seus tiros de rifle saiu com você ainda andando, e andando eles perdem a precisão. Toque na tecla oposta e só então atire.")),
        ("stopping", _) => (tr!("You stop before you shoot", "Você para antes de atirar"), t!("{n} kills started with you still, which is what makes the first bullet go where you aim. Keep it as a habit.", "{n} kills começaram com você parado, e é isso que leva a primeira bala aonde você mira. Mantenha o hábito.")),
        ("openings", false) if ct => (tr!("Don't give away the first duel", "Não entregue o primeiro duelo"), t!("You were the first to die in {n} rounds, most of them as CT. Hold where a teammate can answer for you, and fall back after the first contact instead of looking again.", "Você foi o primeiro a morrer em {n} rounds, a maioria de CT. Segure onde um colega possa responder por você e recue depois do primeiro contato, em vez de olhar de novo.")),
        ("openings", false) => (tr!("Don't give away the first duel", "Não entregue o primeiro duelo"), t!("You were the first to die in {n} rounds. Go in after a flash, or with a teammate right behind you to answer.", "Você foi o primeiro a morrer em {n} rounds. Entre depois de uma flash, ou com um colega logo atrás para responder.")),
        ("openings", _) => (tr!("You open the rounds", "Você abre os rounds"), t!("You had the first kill of {n} rounds. After it, slow down: with one more player, the hurry is theirs.", "A primeira kill de {n} rounds foi sua. Depois dela, desacelere: com um a mais, a pressa é deles.")),
        ("trades", false) => (tr!("Avenge who falls beside you", "Vingue quem cai do seu lado"), t!("{n} teammates died close to you, nobody avenged them and you did not answer within 5 s. Stay a step behind who goes first, aiming where they aim.", "{n} colegas morreram perto de você, ninguém os vingou e você não respondeu em 5 s. Fique um passo atrás de quem vai primeiro, mirando onde ele mira.")),
        ("trades", _) => (tr!("You avenge your teammates", "Você vinga os colegas"), t!("{n} times you killed who had just killed a teammate. Keep staying close to who goes first.", "{n} vezes você matou quem tinha acabado de matar um colega. Continue perto de quem vai primeiro.")),
        _ => (tr!("With more players, let them come", "Com mais gente viva, espere por eles"), t!("{n} times you died with your team ahead, and the round was lost. With the advantage, hold in pairs instead of looking for another duel.", "{n} vezes você morreu com o seu time na frente, e o round foi perdido. Com a vantagem, segure em dupla em vez de procurar outro duelo.")),
    };
    (title.into(), text)
}

fn note(p: &Play) -> String {
    let (who, a, b) = (&p.who, p.a, p.b);
    match (p.id.as_str(), p.good) {
        ("crosshair", false) => t!("{who} appeared {a:.0}° from your crosshair", "{who} apareceu a {a:.0}° da sua mira"),
        ("crosshair", _) => t!("{who}, turning the aim only {}°", "{who}, virando a mira só {}°", decimal(a, 1)),
        ("damage_time", false) => t!("{who} was in sight for {} s", "{who} ficou à vista por {} s", decimal(a / 1000.0, 1)),
        ("damage_time", _) => t!("{who}, hit in {a:.0} ms", "{who}, acertado em {a:.0} ms"),
        ("heads", false) => t!("You hit {who} {a:.0} times, never in the head", "Você acertou {who} {a:.0} vezes, nenhuma na cabeça"),
        ("heads", _) => t!("{who}, in the head", "{who}, na cabeça"),
        ("spray", false) => t!("{b:.0} shots at {who}, {a:.0} hit", "{b:.0} tiros em {who}, {a:.0} acertou"),
        ("spray", _) => t!("{who}, with {a:.0} of {b:.0} shots", "{who}, com {a:.0} de {b:.0} tiros"),
        ("stopping", false) => t!("{a:.0} of {b:.0} shots at {who} while moving", "{a:.0} de {b:.0} tiros em {who} saíram andando"),
        ("stopping", _) => t!("{who}, standing still", "{who}, parado para atirar"),
        ("openings", false) => t!("{who} killed you {a:.0} s into the round", "{who} matou você aos {a:.0} s de round"),
        ("openings", _) => t!("{who}, {a:.0} s into the round", "{who}, aos {a:.0} s de round"),
        ("trades", false) => t!("{who} died {:.0} m from you", "{who} morreu a {:.0} m de você", a / 52.5), // units of the map
        ("trades", _) => t!("You avenged {who} in {} s", "Você vingou {who} em {} s", decimal(a.max(0.1), 1)),
        _ => t!("It was {a:.0} against {b:.0} before you died to {who}", "Estava {a:.0} contra {b:.0} antes de {who} matar você"),
    }
}

/// The tips of a counted match, against my matches before it. `date`: the one it was kept with, in ms.
pub fn of(me: &str, date: i64) -> Vec<Tip> {
    let all = known(me);
    all.iter().position(|f| f.date / 1000 == date / 1000).map_or(vec![], |i| tips(&all[i..=i], &all[..i]))
}

const EXTRA: [Kind; 2] = [kind("rounds", "", true, false, 1), kind("faced", "%", true, false, 1)];

#[derive(Serialize)]
struct Score { id: &'static str, value: u8, low: u8, high: u8, matches: usize }

// Between-player spread and events for half weight, from odd vs even rounds
// in 22 matches, leaving the owner out of the fit. Lower is better for negatives.
type Weight = (&'static str, f64, f64);
const AIM: &[Weight] = &[("accuracy", 0.050, 164.), ("spray", 0.045, 258.), ("heads", 0.033, 222.),
    ("stopping", 0.078, 103.), ("crosshair", -0.17, 50.), ("damage_time", -31., 59.)];
const DUELS: &[Weight] = &[("kpr", 0.239, 11.), ("adr", 22.4, 10.), ("faced", 0.114, 23.), ("openings", 0.164, 9.)];

fn edge(f: &Facts, weights: &[Weight]) -> Option<f64> {
    if f.unread.is_some() { return None }
    let mine = f.rows.iter().find(|r| r.me)?;
    let (mut sum, mut used) = (0., 0);
    for &(id, spread, half) in weights {
        let total = |row: &Row| {
            let t = row.of.get(id)?;
            if t.n == 0 { return None }
            let x = if id == "crosshair" {
                if t.all.len() != t.n as usize { return None }
                t.all.iter().map(|&v| f64::from(v).ln_1p()).sum()
            } else { t.sum };
            Some((x, f64::from(t.n)))
        };
        let Some((x, n)) = total(mine) else { continue };
        let (mut other, mut count) = (0., 0.);
        for (y, m) in f.rows.iter().filter(|r| !r.me).filter_map(total) { other += y; count += m }
        if count == 0. { continue }
        sum += (x - n * other / count) / ((n + half) * spread);
        used += 1;
    }
    (used * 2 > weights.len()).then_some(sum / weights.len() as f64)
}

fn scores(recent: &[Facts]) -> Vec<Score> {
    [("aim", AIM, 0.21), ("duels", DUELS, 0.49)].into_iter().filter_map(|(id, weights, spread)| {
        let values: Vec<_> = recent.iter().filter_map(|f| edge(f, weights)).collect();
        let matches = values.len();
        if matches < 5 { return None }
        // Standard normal CDF approximation. Local estimate, never a global rank.
        let score = |sum: f64| {
            let z = sum / (matches as f64 * spread);
            (50. * (1. + (0.79788456 * (z + 0.044715 * z.powi(3))).tanh())).round().min(99.) as u8
        };
        // Resample whole matches, keeping the same interval on refresh.
        let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
        let mut draws = [0u8; 1000];
        for d in &mut draws {
            *d = score((0..matches).map(|_| {
                seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17;
                values[seed as usize % matches]
            }).sum());
        }
        draws.sort_unstable();
        Some(Score { id, value: score(values.iter().sum()), low: draws[49], high: draws[949], matches })
    }).collect()
}

#[derive(Serialize)]
pub struct Coach {
    matches: usize,
    scores: Vec<Score>,
    since: i64, // ms
    tips: Vec<Tip>,
    measures: Vec<Measure>,
    recent: Option<Vec<Measure>>,
}

#[derive(Serialize)]
struct Measure {
    id: &'static str,
    name: &'static str,
    what: &'static str,
    unit: &'static str,
    better: &'static str,
    mine: Option<f64>,
    lobby: Option<f64>,         // the middle one of the others, each in each match
    spread: Option<(f64, f64)>, // from their worst quarter to their best one
    enough: bool,
    missing: Option<u32>,
    line: Vec<Point>,
}

#[derive(Serialize)]
struct Point { date: i64, value: f64 }

/// The Analysis tab: all my matches counted, with the tips from the last ones.
pub fn all() -> Res<Coach> {
    let me = steam::my_steamid64().ok_or(tr!("Open Steam with your account to see your numbers.", "Abra a Steam com a sua conta para ver seus números."))?;
    Ok(sum(&known(&me)))
}

fn measures(all: &[Facts]) -> Vec<Measure> {
    let round = |x: f64| (x * 100.0).round() / 100.0;
    KINDS.iter().map(|k| {
        let (tally, others, need) = (mine(all, k.id), others(all, k), k.least * 3);
        let (name, what) = about(k.id);
        let quarter = |i: usize| round(others[(others.len() - 1) * i / 4]);
        Measure {
            id: k.id, name, what, unit: k.unit, better: if k.more { "more" } else { "less" },
            mine: tally.value(k).map(round), lobby: median(others.clone()).map(round), spread: (others.len() >= 4).then(|| (quarter(1), quarter(3))),
            enough: tally.n >= need, missing: (tally.n < need).then(|| need - tally.n),
            line: all.iter().filter_map(|f| Some(Point { date: f.date, value: round(Some(mine(std::slice::from_ref(f), k.id)).filter(|t| t.n >= k.least)?.value(k)?) })).collect(),
        }
    }).collect()
}

fn sum(all: &[Facts]) -> Coach {
    let last = all.len().saturating_sub(LAST);
    let recent = (last > 0).then(|| measures(&all[last..]));
    Coach { recent, measures: measures(all), matches: all.len(), scores: scores(&all[last..]), since: all.first().map_or(0, |f| f.date), tips: tips(&all[last..], &all[..last]) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo;

    fn demos() -> Vec<PathBuf> { steam::list_demos(&steam::replays_dir(&steam::find_cs2("").unwrap())) }

    #[test]
    fn recent_brief_excludes_older_games() {
        let games: Vec<_> = (0..=LAST).map(|i| facts(i as i64, &[("accuracy", if i == 0 { 0 } else { 50 }, 100)], &[], vec![])).collect();
        let report = sum(&games);
        assert!(sum(&games[1..]).recent.is_none());
        let recent = report.recent.unwrap();
        let accuracy = recent.iter().find(|m| m.id == "accuracy").unwrap();
        assert_eq!(accuracy.mine, Some(50.));
        assert_eq!(accuracy.line.len(), LAST);
    }

    #[test]
    fn scores_need_five_matches_and_compare_with_the_same_lobby() {
        let same = [("accuracy", 20, 100), ("spray", 15, 80), ("heads", 10, 30), ("stopping", 15, 25)];
        let mut games: Vec<_> = (0..5).map(|i| facts(i, &same, &same, vec![])).collect();
        assert!(scores(&games[..4]).is_empty());
        let s = &scores(&games)[0];
        assert_eq!((s.id, s.value, s.low, s.high), ("aim", 50, 50, 50));
        games[0].rows[0].of.get_mut("accuracy").unwrap().sum = 80.;
        let s = &scores(&games)[0];
        assert!(s.value > 50 && s.low == 50 && s.high > s.value);
        games[0].unread = Some("unknown".into());
        assert!(scores(&games).is_empty());
    }

    /// Counts every local demo, and what each measure says: mine against the others, and whether in each match it goes along
    /// with the rating. CS2HL_DATA=<folder> cargo test --release real_measures -- --ignored --nocapture
    #[test]
    #[ignore]
    fn real_measures() {
        assert!(std::env::var_os("CS2HL_DATA").is_some());
        let me = crate::tests::me().unwrap();
        for d in demos().iter().filter(|d| std::env::var_os("AGAIN").is_some() || !done(d, &me)) {
            let t = std::time::Instant::now();
            let m = demo::whole(d).unwrap();
            let r = Report { date: crate::stats::date(d), ..report::count(&m, Some(&me)) };
            let read = t.elapsed();
            add(&m, &r, d).unwrap();
            eprintln!("{} report {read:.1?}, measures {:.1?}, {} KB", r.map, t.elapsed() - read, file(d, &me).metadata().unwrap().len() / 1024);
        }
        let all = known(&me);
        eprintln!("{:12} {:>5} {:>8} {:>8} {:>17} | me better in | rank with the rating, of the ten in each match", "", "n", "mine", "lobby", "worst-best 1/4");
        for (k, m) in KINDS.iter().zip(sum(&all).measures) {
            let (mut ranks, mut better, mut of) = (vec![], 0, 0);
            for f in &all {
                let v: Vec<(f64, f64)> = f.rows.iter().filter_map(|r| Some((r.of.get(k.id).filter(|t| t.n >= k.least)?.value(k)? * if k.more { 1.0 } else { -1.0 }, r.rating))).collect();
                if v.len() >= 6 { ranks.extend(rank(&v)) }
                if let (Some(a), Some(b)) = (mine(std::slice::from_ref(f), k.id).value(k), median(others(std::slice::from_ref(f), k))) { of += 1; better += ((a > b) == k.more && a != b) as i32 }
            }
            let n = ranks.len() as f64;
            let mean = ranks.iter().sum::<f64>() / n;
            let error = (ranks.iter().map(|r| (r - mean).powi(2)).sum::<f64>() / (n - 1.0) / n).sqrt();
            eprintln!("{:12} {:5} {:8.2} {:8.2} {:>17} | {better:2} of {of:2}     | {mean:+.2} +- {error:.2} in {n}", k.id, mine(&all, k.id).n, m.mine.unwrap_or(f64::NAN), m.lobby.unwrap_or(f64::NAN), format!("{:?}", m.spread.unwrap_or_default()));
        }
    }

    /// Spearman's.
    fn rank(v: &[(f64, f64)]) -> Option<f64> {
        let place = |of: &dyn Fn(&(f64, f64)) -> f64| -> Vec<f64> { v.iter().map(|x| v.iter().filter(|y| of(y) < of(x)).count() as f64 + (v.iter().filter(|y| of(y) == of(x)).count() as f64 - 1.0) / 2.0).collect() };
        let (a, b) = (place(&|x| x.0), place(&|x| x.1));
        let mean = (v.len() - 1) as f64 / 2.0;
        let of = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(x, y)| (x - mean) * (y - mean)).sum::<f64>();
        Some(of(&a, &b) / (of(&a, &a) * of(&b, &b)).sqrt()).filter(|r| r.is_finite())
    }

    #[test]
    fn what_is_in_sight() {
        let wall = |x: f64, y: [f64; 2]| [[[x, y[0], 0.0], [x, y[1], 0.0], [x, y[1], 200.0]], [[x, y[0], 0.0], [x, y[1], 200.0], [x, y[0], 200.0]]];
        let walls: Vec<[V3; 3]> = (0..40).flat_map(|i| wall(400.0 + f64::from(i) * 5.0, [f64::from(i) * 90.0 - 900.0, f64::from(i) * 90.0 - 840.0])).collect();
        let (slow, fast) = (crate::walls::Walls(walls.clone()), Sight::new(walls));
        let (mut open, mut n) = (0, 0);
        for i in 0..2000 {
            let k = f64::from(i);
            let (a, b) = ([(k * 37.0) % 380.0, (k * 91.0) % 1800.0 - 900.0, (k * 13.0) % 230.0], [610.0 + (k * 53.0) % 300.0, (k * 71.0) % 1800.0 - 900.0, (k * 29.0) % 230.0]);
            assert_eq!(slow.clear(&a, &b), fast.clear(&a, &b));
            open += fast.clear(&a, &b) as i32;
            n += 1;
        }
        assert!(open > n / 10 && open < n * 9 / 10, "{open}");

        // 1 looks along x; 2 comes from behind a wall at tick 40; 3 is behind 1.
        let stay = |p: [f64; 5]| -> Track { ((0..200).step_by(2).map(f64::from).collect(), vec![p; 100]) };
        let mut two = stay([1000.0, 0.0, 0.0, 0.0, 180.0]);
        for (t, p) in two.0.iter().zip(&mut two.1) { if *t >= 40.0 { p[1] = 300.0 } }
        let mut eyes = Eyes {
            tracks: HashMap::from([("1".into(), stay([0.0; 5])), ("2".into(), two), ("3".into(), stay([-500.0, 0.0, 0.0, 0.0, 0.0]))]),
            sight: Some(Arc::new(Sight::new(wall(500.0, [-100.0, 100.0]).to_vec()))), smokes: vec![], blind: HashMap::new(),
        };
        assert!(!eyes.sees("1", "2", 20) && eyes.sees("1", "2", 60) && !eyes.sees("1", "3", 60) && eyes.sees("3", "1", 60));
        assert_eq!((eyes.since("1", "2", 100, 0), eyes.since("1", "2", 100, 80), eyes.since("1", "2", 20, 0)), (Some(40), Some(80), None));
        assert!((eyes.off("1", "2", 60).unwrap() - 16.7).abs() < 0.1);
        eyes.blind.insert("1".into(), vec![(50, 70)]);
        assert!(!eyes.sees("1", "2", 60) && eyes.sees("1", "2", 70));
        eyes.smokes.push(Smoke { up: 60, gone: 150, at: [500.0, 150.0, 0.0] });
        assert!(eyes.sees("1", "2", 80) && !eyes.sees("1", "2", 100) && eyes.sees("1", "2", 160));
    }

    use parser::second_pass::game_events::{EventField, GameEvent};
    use parser::second_pass::variants::Variant;

    fn event(tick: i32, name: &str, fields: &[(&str, &str)]) -> GameEvent {
        GameEvent { name: name.into(), tick, fields: fields.iter().map(|(k, v)| EventField { name: k.to_string(), data: Some(Variant::String(v.to_string())) }).collect() }
    }
    fn shot(tick: i32, by: &str) -> GameEvent { event(tick, "weapon_fire", &[("user_steamid", by), ("weapon", "weapon_ak47")]) }
    fn hurt(tick: i32, by: &str, on: &str, part: &str) -> GameEvent {
        event(tick, "player_hurt", &[("attacker_steamid", by), ("user_steamid", on), ("weapon", "ak47"), ("hitgroup", part), ("dmg_health", "100"), ("health", "0")])
    }
    fn death(tick: i32, by: &str, on: &str, hand: &str) -> GameEvent {
        event(tick, "player_death", &[("attacker_steamid", by), ("user_steamid", on), ("weapon", "ak47"), ("user_active_weapon_name", hand)])
    }
    fn track(at: impl Fn(f64) -> [f64; 5]) -> Track {
        let t: Vec<f64> = (100..900).step_by(2).map(f64::from).collect();
        let p = t.iter().map(|t| at(*t)).collect();
        (t, p)
    }

    /// My plays with something wrong, in a round lost by 1 and 2 against 3 and 4. `four`: where 4 is; I look along x, with 3 far ahead.
    fn mistakes(ct: bool, four: [f64; 2], events: Vec<GameEvent>) -> Vec<String> {
        let row = |id: i64| {
            let mut r = vec![Some(100), Some(id), Some(if (id <= 2) == ct { 3 } else { 2 }), Some(1), Some(4000), Some(0), Some(0), Some(0), Some(id)];
            r.resize(Match::COLS.len(), Some(0));
            r
        };
        let mut events = [vec![event(50, "round_start", &[])], events, vec![event(900, "round_end", &[("round", "1"), ("reason", "x"), ("winner", if ct { "T" } else { "CT" })])]].concat();
        events.sort_by_key(|e| e.tick);
        let m = Match { map: "de_mirage".into(), people: ["1", "2", "3", "4"].map(|p| (p.into(), format!("p{p}"))).into(), freezes: vec![100], rows: (1..=4).map(row).collect(), bags: vec![vec![]; 4], events };
        let eyes = Eyes {
            tracks: HashMap::from([("1".to_string(), track(|_| [0.0; 5])), ("2".into(), track(|_| [-100.0, 0.0, 0.0, 0.0, 180.0])), ("3".into(), track(|_| [3000.0, 0.0, 0.0, 0.0, 180.0])),
                ("4".into(), track(|t| [four[0], if t < 400.0 { -9000.0 } else { four[1] }, 0.0, 0.0, 180.0]))]),
            sight: Some(Arc::new(Sight::new(vec![]))), smokes: vec![], blind: HashMap::new(),
        };
        let f = count(&m, &report::count(&m, Some("1")), &eyes);
        assert!(f.unread.is_none() && count(&m, &report::count(&m, Some("1")), &Eyes { sight: None, ..eyes }).unread.as_deref() == Some("de_mirage"));
        f.plays.into_iter().filter(|p| !p.good).map(|p| p.id).collect()
    }

    #[test]
    fn only_real_mistakes_are_told() {
        let has = |plays: Vec<String>, id: &str| plays.iter().any(|p| p == id);
        // 2 dies beside me: I did nothing for 5 s, or hit who did it, or killed the other one, or died.
        let fell = |then: Vec<GameEvent>| has(mistakes(false, [900.0, 400.0], [vec![death(300, "3", "2", "AK-47")], then].concat()), "trades");
        assert!(fell(vec![]) && fell(vec![hurt(700, "1", "3", "chest")]) && fell(vec![hurt(400, "1", "4", "chest")]));
        assert!(!fell(vec![hurt(400, "1", "3", "chest")]) && !fell(vec![death(500, "1", "4", "AK-47")]) && !fell(vec![death(500, "4", "1", "AK-47")]));
        // 4 shows up at tick 400 and kills me 0.9 s later: away from my crosshair, already in it, sooner, or with no gun in my hands.
        let slow = |at, tick, hand| mistakes(false, at, vec![death(tick, "4", "1", hand)]);
        assert!(has(slow([900.0, 400.0], 460, "AK-47"), "damage_time") && has(slow([900.0, 400.0], 460, "AK-47"), "crosshair"));
        assert!(!has(slow([900.0, 40.0], 460, "AK-47"), "damage_time") && !has(slow([900.0, 400.0], 436, "AK-47"), "damage_time"));
        assert_eq!(["knife_t", "C4 Explosive", "Smoke Grenade", "AWP"].map(|hand| slow([900.0, 400.0], 460, hand)), [(); 4].map(|_| vec!["openings".to_string()]));
        // 2 against 1: waiting is right, but not for a CT with the bomb planted; and a death avenged at once took nothing.
        let ahead = |ct, more: Vec<GameEvent>| has(mistakes(ct, [900.0, 400.0], [vec![death(300, "2", "3", "AK-47"), death(460, "4", "1", "AK-47")], more].concat()), "lead");
        let plant = || event(350, "bomb_planted", &[]);
        assert!(ahead(true, vec![]) && ahead(false, vec![]) && ahead(false, vec![plant()]));
        assert!(!ahead(true, vec![plant()]) && !ahead(false, vec![death(470, "2", "4", "AK-47")]));
        // 6 shots that miss: from 17 m it is a mistake, from 9 m it is how it is done.
        let spray = |x| has(mistakes(false, [x, 0.0], (0..6).map(|i| shot(410 + i * 6, "1")).chain([death(460, "4", "1", "AK-47")]).collect()), "spray");
        assert!(spray(900.0) && !spray(500.0));
    }

    /// A round of 1 and 2 against 3 and 4: 3 kills 2 beside 1, who avenges him with one shot standing still; then 4 kills 1, who
    /// runs and misses.
    #[test]
    fn counts_the_plays_of_a_round() {
        let death = |tick, by: &str, on: &str| death(tick, by, on, "AK-47");
        let row = |tick: i64, id: i64, team: i64| {
            let mut r = vec![Some(tick), Some(id), Some(team), Some(1), Some(4000), Some(0), Some(0), Some(0), Some(id)];
            r.resize(Match::COLS.len(), Some(0));
            r
        };
        let m = Match {
            map: "de_mirage".into(), people: ["1", "2", "3", "4"].map(|p| (p.into(), format!("p{p}"))).into(), freezes: vec![100], rows: vec![row(100, 1, 2), row(100, 2, 2), row(100, 3, 3), row(100, 4, 3), row(448, 1, 2)], bags: vec![vec![45]; 5],
            events: vec![event(50, "round_start", &[]), death(300, "3", "2"), shot(330, "1"), hurt(330, "1", "3", "head"), death(330, "1", "3"),
                shot(440, "1"), shot(448, "1"), shot(456, "1"), hurt(460, "4", "1", "chest"), death(460, "4", "1"), event(900, "round_end", &[("round", "1"), ("reason", "t_killed"), ("winner", "CT")])],
        };
        let eyes = Eyes {
            // 1 runs from tick 400 on; 3 and 4 are in front of him, with 4 behind a wall until tick 420.
            tracks: HashMap::from([
                ("1".to_string(), track(|t| [0.0, (t - 400.0).max(0.0) * 3.0, 0.0, 0.0, 0.0])), ("2".into(), track(|_| [100.0, 0.0, 0.0, 0.0, 0.0])),
                ("3".into(), track(|_| [900.0, 0.0, 0.0, 0.0, 180.0])), ("4".into(), track(|t| [900.0, if t < 420.0 { -5000.0 } else { 400.0 }, 0.0, 0.0, 180.0])),
            ]),
            sight: Some(Arc::new(Sight::new(vec![]))), smokes: vec![], blind: HashMap::from([("1".into(), vec![(455, 470)])]),
        };
        let f = count(&m, &report::count(&m, Some("1")), &eyes);
        let me = f.rows.iter().find(|r| r.me).unwrap();
        let of = |id: &str| me.of.get(id).map(|t| (t.n, t.sum));
        assert_eq!((of("accuracy"), of("stopping"), of("heads")), (Some((3, 1.0)), Some((3, 1.0)), Some((1, 1.0)))); // the last shot was blind
        assert_eq!(me.of["accuracy"].apart, 2); // one shot, and a burst
        assert_eq!((of("trades"), of("openings"), of("alone"), of("blind"), of("unused"), of("lead")), (Some((1, 1.0)), None, None, Some((1, 1.0)), Some((1, 300.0)), None));
        assert_eq!(f.rows.iter().filter_map(|r| r.of.get("lead")).map(|t| (t.n, t.sum)).collect::<Vec<_>>(), [(1, 0.0), (1, 0.0)]); // 3 and 4 were ahead and won
        let plays: Vec<_> = f.plays.iter().map(|p| (p.id.as_str(), p.good, p.tick, p.a, p.b)).collect();
        assert!(plays.contains(&("trades", true, 330, 0.46875, 0.0)) && plays.contains(&("stopping", true, 330, 0.0, 0.0)) && plays.contains(&("stopping", false, 460, 2.0, 2.0)), "{plays:?}");
        assert!(plays.iter().any(|p| p.0 == "crosshair" && !p.1 && p.3 > 20.0));
        assert!(f.plays.iter().all(|p| (0.0..=1.0).contains(&p.cost)));
    }

    /// A match where I had `mine` (measure, yes, of how many) and the others `theirs`.
    fn facts(date: i64, mine: &[(&str, i32, i32)], theirs: &[(&str, i32, i32)], plays: Vec<Play>) -> Facts {
        let row = |me: bool, of: &[(&str, i32, i32)]| Row { me, rating: 1.0, of: of.iter().map(|(id, yes, n)| {
            let k = KINDS.iter().find(|k| k.id == *id).unwrap();
            let mut t = Tally::default();
            for i in 0..*n { t.put(k, (i < *yes) as i32 as f64, true) }
            (id.to_string(), t)
        }).collect() };
        Facts { me: "1".into(), date, rows: std::iter::once(row(true, mine)).chain((0..9).map(|_| row(false, theirs))).collect(), plays, unread: None }
    }

    fn play(id: &str, good: bool, tick: i32, cost: f64) -> Play {
        Play { id: id.into(), good, round: 1, tick, t: 1.0, cost, who: "x".into(), a: 1.0, b: 2.0 }
    }

    #[test]
    fn a_death_feeds_one_tip() {
        let all = [("stopping", 5, 20), ("lead", 8, 10), ("openings", 0, 4), ("heads", 19, 20), ("trades", 0, 4)];
        let them = [("stopping", 16, 20), ("lead", 3, 10), ("openings", 2, 4), ("heads", 4, 20), ("trades", 3, 5)];
        let mut plays = vec![play("lead", false, 10, 0.3), play("lead", false, 20, 0.3), play("lead", false, 30, 0.2)];
        plays.extend([10, 20, 40, 50].map(|t| play("stopping", false, t, 0.25)));
        plays.extend([10, 60].map(|t| play("openings", false, t, 0.3))); // one of its two is told by another
        plays.extend([1, 2, 3].map(|t| play("heads", true, t, 0.1)));
        plays.extend([4, 5, 6].map(|t| play("trades", false, t, 0.3))); // too few for the measure
        let tips_ = tips(&[facts(1000, &all, &them, plays.clone())], &[]);
        assert_eq!(tips_.iter().map(|t| (t.id.as_str(), t.kind.as_str(), t.count, t.cost)).collect::<Vec<_>>(), [("stopping", "fix", 4, Some(1.0)), ("heads", "keep", 3, None)]);
        assert_eq!((tips_[0].value.as_str(), &tips_[0].usual, tips_[0].moments[0].matched), ("25%", &None, None));

        // A little worse than them and far below my usual is worth a tip; as good as them, it is not.
        let past: Vec<Facts> = (0..6).map(|d| facts(d, &[("stopping", 20, 20)], &them, vec![])).collect();
        let now = |yes| tips(&[facts(1000, &[("stopping", yes, 20)], &them, plays.clone())], &past);
        assert_eq!((now(15).len(), now(15)[0].usual.as_deref(), now(16).len()), (1, Some("100%"), 0));
        // Nor what luck gives: 13 of 20 against 80% is less than 2 standard errors. Of bursts all alike, neither is 5 of 20.
        let once = |mine: &[(&str, i32, i32)], alike: u32, plays: &[Play]| {
            let mut f = facts(1000, mine, &them, plays.to_vec());
            for t in f.rows[0].of.values_mut() { t.apart /= alike }
            tips(&[f], &[]).len()
        };
        let four = [10, 20, 40, 50].map(|t| play("stopping", false, t, 0.25));
        assert_eq!((once(&[("stopping", 13, 20)], 1, &four), once(&[("stopping", 5, 20)], 1, &four), once(&[("stopping", 5, 20)], 10, &four), once(&[("stopping", 5, 20)], 1, &four[..2])), (0, 1, 0, 0));
        // Over many matches the best quarter of them is only a goal: as good as their middle one, there is nothing to fix.
        let mut same: Vec<Facts> = (0..15).map(|d| facts(d, &[("stopping", 16, 20)], &them, four.to_vec())).collect();
        for f in &mut same { for i in 1..5 { f.rows[i] = facts(0, &[("stopping", 20, 20)], &[], vec![]).rows.remove(0); f.rows[i].me = false } }
        assert!(tips(&same, &[]).is_empty());
        for f in &mut same { f.rows[0] = facts(0, &[("stopping", 10, 20)], &[], vec![]).rows.remove(0) }
        assert!(tips(&same, &[])[0].text.ends_with("it was 50%; for the others, 80%, and 100% for the best quarter of them."));
        let five: Vec<Facts> = (0..5).map(|d| facts(d, &all, &them, plays.clone())).collect();
        let many = tips(&five, &[]);
        assert_eq!((many[0].count, many[0].moments.len(), many[0].moments[5].matched), (20, 6, Some(1)));
        assert!(tips(&[], &[]).is_empty() && sum(&[]).matches == 0);
        let m = &sum(&five).measures;
        let (stopping, he) = (m.iter().find(|m| m.id == "stopping").unwrap(), m.iter().find(|m| m.id == "he").unwrap());
        assert_eq!((stopping.mine, stopping.lobby, stopping.enough, stopping.line.len()), (Some(25.0), Some(80.0), true, 5));
        assert_eq!((he.mine, he.lobby, he.enough, he.missing), (None, None, false, Some(12)));
    }

    #[test]
    fn a_damaged_count_is_done_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.json");
        let good = serde_json::to_string(&facts(1000, &[], &[], vec![])).unwrap();
        for (text, ok) in [(good.as_str(), true), (&good[..good.len() / 2], false), ("", false), ("{}", false)] {
            std::fs::write(&path, text).unwrap();
            assert_eq!((read(&path, "1").is_some(), read(&path, "2").is_some()), (ok, false));
        }
    }

    /// A count that is damaged, or made while the walls could not be read, is missing until it is done again. CS2HL_DATA=<new folder> cargo test --release real_again -- --ignored --nocapture
    #[test]
    #[ignore]
    fn real_again() {
        assert!(std::env::var_os("CS2HL_DATA").is_some());
        let (me, demo) = (crate::tests::me().unwrap(), demos().remove(0));
        crate::stats::add(&demo).unwrap();
        let (path, good) = (file(&demo, &me), read(&file(&demo, &me), &me).unwrap());
        assert!(done(&demo, &me) && good.unread.is_none() && sight("no_such_map").is_err());
        let without = |map: &str| serde_json::to_string(&Facts { unread: Some(map.into()), rows: vec![], ..good.clone() }).unwrap();
        for text in ["", "{", &without(&crate::demo::whole(&demo).unwrap().map)] {
            std::fs::write(&path, text).unwrap();
            let missing = serde_json::to_value(crate::stats::known().unwrap()).unwrap()["missing"].to_string();
            assert!(!done(&demo, &me) && missing.contains(&*demo.file_stem().unwrap().to_string_lossy()));
            crate::stats::add(&demo).unwrap();
            assert!(done(&demo, &me) && read(&path, &me).unwrap().rows.iter().all(|r| r.of.contains_key("accuracy")));
        }
        std::fs::write(&path, without("no_such_map")).unwrap(); // nothing would come of another count
        assert!(done(&demo, &me));
    }

    /// How many tips the same skill in every match would give, by luck alone: each measure of mine drawn again from all my matches.
    /// CS2HL_DATA=<folder of real_measures> cargo test --release real_luck -- --ignored --nocapture
    #[test]
    #[ignore]
    fn real_luck() {
        let all = known(&crate::tests::me().unwrap());
        assert!(all.len() > 5);
        let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
        let mut draw = || { seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17; (seed >> 11) as f64 / (1u64 << 53) as f64 };
        let told = |all: &[Facts], add: f64, sums: &mut BTreeMap<(String, String), f64>| for i in 0..all.len() {
            for t in tips(&all[i..=i], &all[..i]) { *sums.entry((t.kind, t.id)).or_default() += add }
        };
        let (mut real, mut luck) = (BTreeMap::new(), BTreeMap::new());
        told(&all, 1.0, &mut real);
        let pool: Vec<Tally> = KINDS.iter().map(|k| mine(&all, k.id)).collect();
        const TIMES: usize = 300;
        for _ in 0..TIMES {
            let mut fake = all.clone();
            for row in fake.iter_mut().flat_map(|f| &mut f.rows).filter(|r| r.me) {
                for (k, pool) in KINDS.iter().zip(&pool) {
                    let Some(t) = row.of.get_mut(k.id) else { continue };
                    if k.middle { t.all = t.all.iter().map(|_| pool.all[(draw() * pool.all.len() as f64) as usize]).collect() }
                    else if k.unit == "%" { t.sum = f64::from(t.n) / f64::from(t.apart.max(1)) * f64::from((0..t.apart).filter(|_| draw() < pool.sum / f64::from(pool.n)).count() as u32) }
                }
            }
            told(&fake, 1.0 / TIMES as f64, &mut luck);
        }
        for key in real.keys().chain(luck.keys()).collect::<std::collections::BTreeSet<_>>() { eprintln!("{key:?}: {} real, {:.1} by luck", real.get(key).unwrap_or(&0.0), luck.get(key).unwrap_or(&0.0)) }
        for kind in ["fix", "keep"] {
            let sum = |of: &BTreeMap<(String, String), f64>| of.iter().filter(|x| x.0.0 == kind).map(|x| x.1).sum::<f64>();
            eprintln!("{kind}: {} real, {:.1} by luck, in {} matches", sum(&real), sum(&luck), all.len());
        }
        // Whether the error is right: how much my matches differ from each other, in errors. 1: as much as luck; more: I vary, or the error is short.
        for (k, pool) in KINDS.iter().zip(&pool).filter(|k| k.0.unit != "") {
            let Some(usual) = pool.value(k) else { continue };
            let off: Vec<f64> = all.iter().filter_map(|f| Some(mine(std::slice::from_ref(f), k.id)).filter(|t| t.n >= k.least)).map(|t| ((t.value(k).unwrap() - usual) / t.error(k, usual)).powi(2)).collect();
            eprintln!("{:12} {} events, {} apart; {:.2} in {} matches", k.id, pool.n, pool.apart, off.iter().sum::<f64>() / off.len() as f64, off.len());
        }
    }

    /// The tips of each match and of the Analysis tab, as the page gets them.
    /// CS2HL_DATA=<folder> cargo test --release real_tips -- --ignored --nocapture
    #[test]
    #[ignore]
    fn real_tips() {
        assert!(std::env::var_os("CS2HL_DATA").is_some());
        crate::lang::set(&std::env::var("LANGUAGE").unwrap_or("en".into()));
        let demos = demos();
        for d in &demos { crate::stats::add(d).unwrap() }
        let say = |tips: Vec<Tip>| for t in tips {
            eprintln!("  [{}] {} | {} | usual {:?} | cost {:?}\n      {}", t.kind, t.title, t.value, t.usual, t.cost, t.text);
            for m in t.moments { eprintln!("        R{} {:.0}s tick {}: {} {:?}", m.round, m.t, m.tick, m.note, m.matched) }
        };
        let skins = crate::skins::Skins::default();
        for d in &demos {
            let r = report::get(Some(d), None, &skins).unwrap();
            eprintln!("== {} {:?}", r.map, r.score);
            say(r.tips);
        }
        let t = std::time::Instant::now();
        let all = all().unwrap();
        eprintln!("== all {} since {} in {:.0?}; {}", all.matches, all.since, t.elapsed(), serde_json::to_string(&all.measures[0]).unwrap());
        assert_eq!(all.matches, demos.len());
        say(all.tips);
    }
}

//! The free cameras of the big effects, besides the path of `cine`: four that open a clip and end in my eyes, three
//! that show one kill again from outside.
//!
//! The dive and the return from behind the enemy go by the walls of the map itself (`walls`). The others go by the demo, which has none: what is known to be
//! empty is where somebody alive stood and where a grenade flew, in the whole match (`Space`), and the line of a shot that
//! went through nothing. They only go there, and `path` gives None when it cannot tell. What this does NOT guarantee: a body proves its own 32 units, and `SLACK` more are taken for granted, so a
//! corner or a thin prop can still brush the picture; doors, breakable glass and crates of the moment are not known; nor are
//! other players in the way.
use crate::cine::{self, angles, ease, interp, lerp, smooth, Point, Seen, Smoke, Track, AFTER, EYE};
use crate::config::{Res, Settings};
use crate::demo::{self, Kill, TICKRATE};
use crate::plan::Job;
use crate::effects::Big;
use crate::steam;
use crate::walls::{self, Walls, Way};
use parser::second_pass::variants::VarVec;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shot {
    Dive,   // comes down from the sky into my eyes, through a door or a window if I am inside
    Travel, // beside me while I run
    Dolly,  // behind me: comes closer while the picture opens, so I keep my size
    Xray,   // behind the enemy, looking to me; then through an opening into my eyes
    Orbit,  // around me at the kill
    Bullet, // from my muzzle to the victim
    Angle,  // from the side, with me and the victim in the picture
}

#[cfg(test)]
pub const ALL: [Shot; 7] = [Shot::Dive, Shot::Travel, Shot::Dolly, Shot::Xray, Shot::Orbit, Shot::Bullet, Shot::Angle];

type V3 = [f64; 3];

const BACK: i32 = 560; // ticks before the kill where the tracks begin
const FOV: f64 = 90.0;
const SLACK: f64 = 12.0; // units beside a body taken as empty too
const DOLLY: usize = 64; // ticks of the dolly zoom itself
const NEAR: f64 = 50.0; // from me, where it ends
const AHEAD: f64 = 340.0; // on its way, how far the dive looks
const BODY_ROOM: f64 = 40.0; // from the eyes of who is filmed: closer, the camera is inside
const SNIPERS: [&str; 4] = ["awp", "ssg08", "scar20", "g3sg1"];

impl Shot {
    /// Whether it comes before the first kill of a clip and ends in my eyes; the others are a replay of one kill.
    pub fn opens(self) -> bool {
        matches!(self, Shot::Dive | Shot::Travel | Shot::Dolly | Shot::Xray)
    }

    /// Ticks before the kill where it starts and where my eyes are reached; for a replay, ticks before and after the kill.
    pub fn span(self) -> (i32, i32) {
        match self {
            Shot::Dive => (314, 58), // 4 s: faster it would be a blur
            Shot::Travel => (230, 58),
            Shot::Xray => (230, 18), // join the player as they peek
            Shot::Dolly => (158, 58),
            Shot::Orbit => (24, 24),
            Shot::Bullet => (48, 24),
            Shot::Angle => (64, 32),
        }
    }
}

/// Whether the kind of round asks for it. Cheap: distance, a pre-aimed angle or a run need the demo, and `path` tells.
pub fn suits(shot: Shot, kill: &Kill, clutch: bool, rounds_kills: usize) -> bool {
    let gun = !["knife", "bayonet", "grenade", "inferno", "molotov", "flashbang", "world", "taser"].iter().any(|w| kill.weapon.contains(w));
    match shot {
        Shot::Dive | Shot::Dolly => clutch || rounds_kills >= 3,
        Shot::Orbit => clutch || rounds_kills >= 2,
        Shot::Bullet => gun && !kill.wallbang && !kill.thrusmoke,
        Shot::Xray => gun && !kill.thrusmoke,
        Shot::Travel | Shot::Angle => true,
    }
}

/// The camera of `job` (local ticks), a point per tick: from `job.start` to my eyes, or all the span of the replay.
/// None when the round does not suit it or no free place for it is known.
pub fn path(shot: Shot, demo: &Path, kills: &[i32], job: &Job) -> Option<Vec<Point>> {
    let k = if shot.opens() { job.kills.first()? } else { job.kills.last()? };
    let seen = cine::seen(demo, kills).ok()?;
    let sc = Scene::new(&seen, k)?;
    fly(shot, &sc, &*space(demo).ok()?, job.start)
}

/// A manual choice can be a stationary player or a very short shot. Keep the motion local
/// when the longer route used by the automatic editor did not fit.
pub fn requested(big: Big, demo: &Path, kills: &[i32], job: &Job) -> Option<Vec<Point>> {
    let seen = cine::seen(demo, kills).ok()?;
    let sc = Scene::new(&seen, job.kills.first()?)?;
    compact(big, &sc, &*space(demo).ok()?, job.start)
}

fn compact(big: Big, sc: &Scene, sp: &Space, start: i32) -> Option<Vec<Point>> {
    let (before, after) = big.span();
    let k = sc.kill.tick;
    let end = if big.opens() { k - after } else { k + after };
    let ticks: Vec<_> = (start.max(k - before)..=end).collect();
    if ticks.len() < 2 { return None }
    if big == Big::Bullet { return projectile(sc, &ticks, true) }
    let yaw = look(&sc.eye(k), &sc.enemy(k))[1];
    let from = |side: f64| -> Option<(Vec<(V3, V3, V3)>, Vec<f64>)> {
        ticks.iter().enumerate().map(|(i, &t)| {
            let q = ease(i as f64 / (ticks.len() - 1) as f64);
            let (me, foe) = (sc.eye(t), sc.enemy(t));
            let (center, turn, radius, target) = match big {
                Big::Dive => (me, None, 330.0 - 240.0*q, add(&me, &flat(yaw), 32.0)),
                Big::Travel => (me, Some(115.0 - 50.0*q), 100.0, me),
                Big::Dolly => (me, Some(180.0), 150.0 - 100.0*q, me),
                Big::Orbit => (me, Some(110.0 + 140.0*q), 120.0, me),
                Big::Angle => (me, Some(125.0), 130.0, lerp(me, foe, 0.25)),
                Big::Xray => (foe, Some(25.0), 75.0, me), // beside the line between us: not through his head
                Big::Path => (foe, Some(65.0 + 50.0*q), 88.0, foe),
                _ => return None,
            };
            let dir = turn.map_or([0.0, 0.0, 1.0], |turn| flat(yaw + side * turn));
            let room = match &sp.walls {
                Some(w) => w.hits(&center, &add(&center, &dir, radius)).first().map_or(radius, |h| (radius*h - 10.0).max(0.0)),
                None => sp.reach(&center, &dir, radius),
            };
            Some(((center, dir, target), room))
        }).collect::<Option<Vec<_>>>().map(|all| all.into_iter().unzip())
    };
    // From the side with more room. With a wall at both, the camera would be inside a body, where nothing of it is drawn.
    let (ways, room) = [from(-1.0)?, from(1.0)?].into_iter().max_by(|a, b| low(&a.1).total_cmp(&low(&b.1)))?;
    if low(&room) < BODY_ROOM { return None }
    let zoom: Vec<f64> = (0..ticks.len()).map(|i| if big == Big::Dolly { 38.0 + 52.0 * ease(i as f64 / (ticks.len() - 1) as f64) } else { FOV }).collect();
    // Comes closer before a wall and leaves it slowly, instead of jumping there.
    let cam: Vec<V3> = ways.iter().zip(hug(&room, 31)).map(|((c, dir, _), r)| add(c, dir, r)).collect();
    let mut ang: Vec<_> = ways.iter().zip(&cam).map(|((_, _, target), c)| look(c, target)).collect();
    if big.opens() {
        let n = (ticks.len() / 2).max(1);
        let mut out = land(sc, &ticks, &cam, &ang, &zoom, n, if big == Big::Xray { n } else { n.min(36) });
        if matches!(big, Big::Path | Big::Xray) {
            through_opening(sp.walls.as_ref()?, &mut out, n)?;
        }
        if out.iter().any(|p| sc.foggy(&p.1, p.0)) { return None }
        Some(out)
    } else {
        for i in 1..ang.len() { ang[i][1] = near(ang[i][1], ang[i-1][1]) }
        Some((0..ticks.len()).map(|i| (ticks[i], cam[i], ang[i], zoom[i])).collect())
    }
}

/// Whether there is only sky over me where the dive of `job` arrives.
pub fn outdoors(demo: &Path, kills: &[i32], job: &Job) -> bool {
    let go = || {
        let seen = cine::seen(demo, kills).ok()?;
        let sc = Scene::new(&seen, job.kills.first()?)?;
        Some(space(demo).ok()?.dive(&sc.me[sc.i(sc.kill.tick - Shot::Dive.span().1)])?.0)
    };
    go().unwrap_or(false)
}

/// What the match proves to be empty.
#[derive(Default)]
struct Space { bodies: HashMap<[i32; 2], Vec<V3>>, flights: HashMap<[i32; 2], Vec<V3>>, walls: Option<Arc<Walls>>, dives: Mutex<HashMap<[i64; 5], Arc<(bool, Vec<Way>)>>> }

const CELL: f64 = 64.0;

impl Space {
    fn new(bodies: impl Iterator<Item = V3>, flights: impl Iterator<Item = V3>, walls: Option<Arc<Walls>>) -> Space {
        fn sort(all: impl Iterator<Item = V3>) -> HashMap<[i32; 2], Vec<V3>> {
            let (mut had, mut out) = (HashSet::new(), HashMap::<_, Vec<V3>>::new());
            for p in all.filter(|p| had.insert(p.map(|x| (x / 8.0).round() as i32))) { out.entry(Space::cell(&p)).or_default().push(p) }
            out
        }
        Space { bodies: sort(bodies), flights: sort(flights), walls, dives: Mutex::default() }
    }
    fn cell(p: &V3) -> [i32; 2] {
        [(p[0] / CELL).floor() as i32, (p[1] / CELL).floor() as i32]
    }
    fn any(of: &HashMap<[i32; 2], Vec<V3>>, p: &V3, r: f64, ok: impl Fn(&V3) -> bool) -> bool {
        let (a, b) = (Space::cell(&[p[0] - r, p[1] - r, 0.0]), Space::cell(&[p[0] + r, p[1] + r, 0.0]));
        (a[0]..=b[0]).any(|x| (a[1]..=b[1]).any(|y| of.get(&[x, y]).is_some_and(|v| v.iter().any(&ok))))
    }
    /// Somebody stood there, or a grenade went by.
    fn open(&self, p: &V3) -> bool {
        let r = 16.0 + SLACK;
        Space::any(&self.bodies, p, r, |b| (p[0] - b[0]).abs() <= r && (p[1] - b[1]).abs() <= r && (4.0..=78.0).contains(&(p[2] - b[2]))) || self.crossed(p, 16.0)
    }
    /// A grenade went by at this height, up to `r` to the side.
    fn crossed(&self, p: &V3, r: f64) -> bool {
        Space::any(&self.flights, p, r, |b| (p[2] - b[2]).abs() <= 16.0 && (p[0] - b[0]).hypot(p[1] - b[1]) <= r)
    }
    /// How far from `c` towards `dir` (a unit) it is empty all the way, up to `max`.
    fn reach(&self, c: &V3, dir: &V3, max: f64) -> f64 {
        let mut far = 0.0;
        while far < max && self.open(&add(c, dir, (far + 8.0f64).min(max))) { far = (far + 8.0f64).min(max) }
        far
    }
    /// The ways from the sky to `me` (position and aim), and whether it is all sky over me. Kept: each takes a moment to find.
    fn dive(&self, me: &[f64; 5]) -> Option<Arc<(bool, Vec<Way>)>> {
        let walls = self.walls.as_ref()?;
        let key = me.map(|x| x.round() as i64);
        if let Some(d) = self.dives.lock().unwrap().get(&key) { return Some(d.clone()) }
        let near = |p: &V3| [&self.bodies, &self.flights].iter().any(|of| Space::any(of, p, 96.0, |b| (p[0] - b[0]).hypot(p[1] - b[1]) < 96.0));
        let new = Arc::new(walls::ways(walls, &up(me, EYE), &aim(me), near));
        self.dives.lock().unwrap().insert(key, new.clone());
        Some(new)
    }
}

static SPACES: Mutex<Vec<(PathBuf, Arc<Space>)>> = Mutex::new(vec![]);
static WALLS: Mutex<Vec<(String, Option<Arc<Walls>>)>> = Mutex::new(vec![]);

/// Gives back the hundreds of MB kept from the last matches: they are read again when needed.
pub fn forget() {
    SPACES.lock().unwrap_or_else(|e| e.into_inner()).clear();
    WALLS.lock().unwrap_or_else(|e| e.into_inner()).clear();
    crate::coach::forget();
}

/// Reading it takes seconds: kept for the last matches, like the tracks of `cine`.
fn space(demo: &Path) -> Res<Arc<Space>> {
    let mut last = SPACES.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(k) = last.iter().find(|k| k.0 == demo) { return Ok(k.1.clone()) }
    let new = Arc::new(read(demo)?);
    if last.len() > 9 { last.remove(0); }
    last.push((demo.into(), new.clone()));
    Ok(new)
}

fn read(demo: &Path) -> Res<Space> {
    const LONG: i32 = 3 * 3600 * TICKRATE; // longer than any match
    let points = |out: &parser::parse_demo::DemoOutput, cols: [&str; 3]| -> Vec<Option<V3>> {
        let c = cols.map(|c| {
            let p = out.prop_controller.prop_infos.iter().find(|p| p.prop_friendly_name == c);
            match p.and_then(|p| out.df.get(&p.id)?.data.as_ref()) { Some(VarVec::F32(v)) => v.clone(), _ => vec![] }
        });
        (0..c[0].len()).map(|i| Some([f64::from((*c[0].get(i)?)?), f64::from((*c[1].get(i)?)?), f64::from((*c[2].get(i)?)?)])).collect()
    };
    // At a run, two looks 8 ticks apart are one body apart.
    let players = demo::scan(demo, demo::Query { player: &["X", "Y", "Z", "is_alive"], ticks: (0..LONG).step_by(8).collect(), ..Default::default() })?;
    let alive = demo::rows(&players, &["is_alive"]); // the dead fly around as spectators
    let bodies = points(&players, ["X", "Y", "Z"]).into_iter().zip(alive).filter(|(_, a)| a[0] == Some(1)).filter_map(|(p, _)| p);
    let map = players.header.as_ref().and_then(|h| h.get("map_name")).cloned().unwrap_or_default();
    let air = demo::scan(demo, demo::Query { ticks: (0..LONG).step_by(2).collect(), flights: true, ..Default::default() })?;
    Ok(Space::new(bodies, points(&air, ["x", "y", "z"]).into_iter().flatten(), walls_of(&map)))
}

/// The walls of a map, kept for the next match in it. None: a map that is not in this CS2.
pub fn walls_of(map: &str) -> Option<Arc<Walls>> {
    let mut last = WALLS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(k) = last.iter().find(|k| k.0 == map) { return k.1.clone() }
    let new = steam::find_cs2(&Settings::load().cs2_dir).and_then(|cs2| Walls::read(&cs2, map));
    if let Err(e) = &new { crate::log(&format!("No dive in {map}: {e}")) }
    if last.len() > 2 { last.remove(0); } // up to 100 MB each
    last.push((map.into(), new.ok().map(Arc::new)));
    last[last.len() - 1].1.clone()
}

/// Me and the victim around a kill, one entry per tick from `BACK` before it to `AFTER` after it.
struct Scene<'a> { kill: &'a Kill, me: Vec<[f64; 5]>, foe: Vec<[f64; 5]>, others: Vec<Vec<[f64; 5]>>, smokes: &'a [Smoke] }

impl Scene<'_> {
    fn new<'a>(seen: &'a Seen, kill: &'a Kill) -> Option<Scene<'a>> {
        let track = |slot: i32, until: i32| -> Option<Vec<[f64; 5]>> {
            let (t, at): &Track = seen.players.get(&(slot as i64))?;
            let part = t.partition_point(|x| *x < f64::from(kill.tick - BACK - 16))..t.partition_point(|x| *x <= f64::from(until));
            let (t, mut at) = (&t[part.clone()], at[part].to_vec());
            if t.len() < 50 { return None }
            for i in 1..at.len() { at[i][4] = near(at[i][4], at[i - 1][4]) }
            let cols: [Vec<f64>; 5] = std::array::from_fn(|c| at.iter().map(|r| r[c]).collect());
            Some((kill.tick - BACK..=kill.tick + AFTER).map(|x| std::array::from_fn(|c| interp(f64::from(x), t, &cols[c]))).collect())
        };
        // Once dead, his position is that of whoever he watches.
        Some(Scene { kill, me: track(kill.my_slot, kill.tick + AFTER)?, foe: track(kill.victim_slot, kill.tick)?, others: seen.players.keys().map(|s| *s as i32).filter(|s| ![kill.my_slot, kill.victim_slot].contains(s)).filter_map(|s| track(s, kill.tick + AFTER)).collect(), smokes: &seen.smokes })
    }
    fn i(&self, t: i32) -> usize {
        (t - self.kill.tick + BACK).clamp(0, BACK + AFTER) as usize
    }
    fn eye(&self, t: i32) -> V3 { up(&self.me[self.i(t)], EYE) }
    fn enemy(&self, t: i32) -> V3 { up(&self.foe[self.i(t)], EYE) }
    /// Nobody was moved by the start of a round, a death or a teleport in between.
    fn steady(&self, from: i32, to: i32) -> bool {
        let still = |w: &[[f64; 5]]| w.windows(2).all(|w| dist(&up(&w[0], 0.0), &up(&w[1], 0.0)) < 16.0);
        still(&self.me[self.i(from)..=self.i(to)]) && still(&self.foe[self.i(from)..=self.i(to)])
    }
    /// The eyes of `who` at each tick, without the steps and the shaking.
    fn soft(&self, who: &[[f64; 5]], ticks: &[i32]) -> Vec<V3> {
        let all = smooth(&who.iter().map(|r| up(r, EYE)).collect::<Vec<_>>(), 25);
        ticks.iter().map(|t| all[self.i(*t)]).collect()
    }
    fn foggy(&self, p: &V3, t: i32) -> bool {
        self.smokes.iter().any(|s| (s.up..s.gone.min(s.up + 23 * TICKRATE)).contains(&t) && (p[0] - s.at[0]).hypot(p[1] - s.at[1]) < 190.0 && (p[2] - s.at[2]).abs() < 160.0)
    }
    /// Whether somebody else is in front of a camera at `p`. The dead are where whoever they watch is, and do not count.
    fn blocked(&self, p: &V3, t: i32) -> bool {
        const BODY: f64 = 48.0;
        let i = self.i(t);
        self.others.iter().any(|o| {
            let at = up(&o[i], EYE / 2.0);
            let watches = |who: &[[f64; 5]]| dist(&at, &up(&who[i], EYE / 2.0)) < 24.0;
            (p[0] - at[0]).hypot(p[1] - at[1]) < BODY && (p[2] - at[2]).abs() < 80.0 && !watches(&self.me) && !watches(&self.foe)
        })
    }
    fn sight_foggy(&self, a: &V3, b: &V3, t: i32) -> bool {
        steps(a, b, 60.0).any(|p| self.foggy(&p, t))
    }
}

fn up(r: &[f64; 5], z: f64) -> V3 { [r[0], r[1], r[2] + z] }
fn add(a: &V3, dir: &V3, k: f64) -> V3 { std::array::from_fn(|i| a[i] + dir[i] * k) }
fn dist(a: &V3, b: &V3) -> f64 { (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f64>().sqrt() }
fn aim(r: &[f64; 5]) -> V3 { let [p, y] = [r[3], r[4]].map(f64::to_radians); [p.cos() * y.cos(), p.cos() * y.sin(), -p.sin()] }
fn flat(yaw: f64) -> V3 { [yaw.to_radians().cos(), yaw.to_radians().sin(), 0.0] }
fn look(a: &V3, b: &V3) -> [f64; 2] { angles([b[0] - a[0], b[1] - a[1], b[2] - a[2]]) }
/// `yaw`, with the turns that bring it closest to `to`.
fn near(yaw: f64, to: f64) -> f64 { yaw + 360.0 * ((to - yaw) / 360.0).round() }
fn steps(a: &V3, b: &V3, each: f64) -> impl Iterator<Item = V3> {
    let (a, b, n) = (*a, *b, (dist(a, b) / each).ceil().max(1.0) as usize);
    (0..=n).map(move |i| lerp(a, b, i as f64 / n as f64))
}

fn fly(shot: Shot, sc: &Scene, sp: &Space, start: i32) -> Option<Vec<Point>> {
    let (before, after) = shot.span();
    let kill = sc.kill.tick;
    let (from, to) = if shot.opens() { (start, kill - after) } else { (kill - before, kill + after) };
    // The song may start the clip up to a third of the way later.
    if from < kill - BACK + 16 || (to - from) * 3 < (before - after) * 2 || !sc.steady(from, if shot.opens() { kill } else { to }) {
        return None;
    }
    let ticks: Vec<i32> = (from..=to).collect();
    let out = match shot {
        Shot::Dive => dive(sc, sp, &ticks),
        Shot::Travel => travel(sc, sp, &ticks),
        Shot::Dolly => dolly(sc, sp, &ticks),
        Shot::Xray => xray(sc, sp, &ticks),
        Shot::Orbit => orbit(sc, sp, &ticks),
        Shot::Bullet => bullet(sc, &ticks),
        Shot::Angle => angle(sc, sp, &ticks),
    }?;
    (!out.iter().any(|p| sc.foggy(&p.1, p.0) || obstructed(sc, shot, p))).then_some(out)
}

fn obstructed(sc: &Scene, shot: Shot, p: &Point) -> bool {
    // Only openers merge into the player's eyes. An orbit stays outside throughout.
    (!shot.opens() || dist(&p.1, &sc.eye(p.0)) > 60.0) && sc.blocked(&p.1, p.0)
}

/// Goes from the camera into my eyes in the last `n` ticks, still moving when it gets there, as a fall does, but never so
/// fast from far away that it seems to hit something. In the last `turn` it comes to look where I look.
fn land(sc: &Scene, ticks: &[i32], cam: &[V3], ang: &[[f64; 2]], fov: &[f64], n: usize, turn: usize) -> Vec<Point> {
    let last = ticks.len() - 1;
    let mut ang = ang.to_vec();
    for j in 1..=last { ang[j][1] = near(ang[j][1], ang[j - 1][1]) }
    let me = sc.me[sc.i(ticks[last])];
    let mine = [me[3], near(me[4], ang[last][1])];
    let end = (3.0 * n as f64 / dist(&cam[last], &sc.eye(ticks[last])).max(1.0)).min(1.5); // 3 units a tick at the most
    (0..=last).map(|j| {
        let q = |n: usize| ((j + n) as f64 - last as f64).max(0.0) / n as f64;
        let (p, a) = (q(n), ease(q(turn)));
        (ticks[j], lerp(cam[j], sc.eye(ticks[j]), (3.0 - end) * p * p + (end - 2.0) * p.powi(3)), lerp(ang[j], mine, a), fov[j] + (FOV - fov[j]) * a)
    }).collect()
}

fn dive(sc: &Scene, sp: &Space, ticks: &[i32]) -> Option<Vec<Point>> {
    const MORE: i32 = 40; // ticks before and after, for the softening not to change the ends
    let last = ticks.len() as i32 - 1;
    let me = sc.me[sc.i(ticks[last as usize])];
    let (eye, aim) = (up(&me, EYE), aim(&me));
    let ways = sp.dive(&me)?;
    let fly = |way: &Way| {
        let line = &way.line;
        let each = dist(&line[0], &line[1]);
        let long = each * (line.len() - 1) as f64;
        // past the end it goes on where I look, as if it did not stop
        let at = |x: f64| if x >= long { add(&eye, &aim, x - long) } else {
            let i = ((x / each).max(0.0) as usize).min(line.len() - 2);
            lerp(line[i], line[i + 1], x / each - i as f64)
        };
        // leaves slowly and arrives slowing down, without stopping
        let far = |j: i32| {
            const A: f64 = 0.35;
            const B: f64 = 0.45;
            let p = f64::from(j) / f64::from(last);
            long * if p < 0.0 { A * p } else if p > 1.0 { 1.0 + B * (p - 1.0) } else { (A + B - 2.0) * p.powi(3) + (3.0 - 2.0 * A - B) * p * p + A * p }
        };
        let span = -MORE..=last + MORE;
        let cam = smooth(&span.clone().map(|j| at(far(j))).collect::<Vec<_>>(), 31);
        let mut ang: Vec<[f64; 2]> = span.clone().zip(&cam).map(|(j, c)| look(c, &at(far(j) + AHEAD))).collect();
        for j in 1..ang.len() { ang[j][1] = near(ang[j][1], ang[j - 1][1]) }
        let ang = smooth(&ang, 71);
        let cut = MORE as usize..(MORE + last) as usize + 1;
        let out = land(sc, ticks, &cam[cut.clone()], &ang[cut], &vec![FOV; ticks.len()], 30, 40);
        let turn = out.windows(2).map(|w| (w[1].2[0] - w[0].2[0]).abs().max((w[1].2[1] - w[0].2[1]).abs())).fold(0.0, f64::max);
        (turn < 1.6 && out.iter().all(|p| p.2[0].abs() < 85.0 && !sc.foggy(&p.1, p.0))).then_some((turn, out))
    };
    // the first of the best ways that turns the look slowly (degrees a tick); with none, the slowest
    let mut all: Vec<_> = ways.1.iter().filter_map(fly).collect();
    let at = all.iter().position(|a| a.0 < 0.8).or_else(|| (0..all.len()).min_by(|a, b| all[*a].0.total_cmp(&all[*b].0)))?;
    Some(all.swap_remove(at).1)
}

fn travel(sc: &Scene, sp: &Space, ticks: &[i32]) -> Option<Vec<Point>> {
    let me = sc.soft(&sc.me, ticks);
    let (a, b) = (me[0], me[me.len() - 1]);
    if (b[0] - a[0]).hypot(b[1] - a[1]) < 1.6 * ticks.len() as f64 {
        return None; // not running, or running back and forth
    }
    let ahead = look(&a, &b)[1];
    let mine = sc.me[sc.i(*ticks.last()?)][4];
    // From the side that has to turn the least to look where I look at the end. Where the way beside me narrows the camera
    // comes closer in time.
    let (gap, dir, _) = [90.0, -90.0, 65.0, -65.0, 115.0, -115.0].map(|side| {
        let dir = flat(ahead + side);
        let turn = near(ahead + side + 180.0, mine) - mine;
        (me.iter().map(|c| sp.reach(c, &dir, 100.0)).collect::<Vec<_>>(), dir, turn.abs())
    }).into_iter().filter(|w| low(&w.0) >= 48.0).min_by(|a, b| a.2.total_cmp(&b.2))?;
    let gap = hug(&gap, 31);
    let cam: Vec<V3> = me.iter().zip(&gap).map(|(c, g)| add(c, &dir, *g)).collect();
    let ang: Vec<_> = me.iter().zip(&cam).map(|(m, c)| look(c, &add(m, &[0.0, 0.0, 1.0], -10.0))).collect();
    Some(land(sc, ticks, &cam, &ang, &vec![FOV; ticks.len()], 60, 60))
}

fn low(x: &[f64]) -> f64 { x.iter().copied().fold(f64::MAX, f64::min) }

/// A soft line that never goes over `x`.
fn hug(x: &[f64], n: usize) -> Vec<f64> {
    let least: Vec<[f64; 1]> = (0..x.len()).map(|i| [low(&x[i.saturating_sub(n / 2)..(i + n / 2 + 1).min(x.len())])]).collect();
    smooth(&least, n).into_iter().map(|v| v[0]).collect()
}

fn dolly(sc: &Scene, sp: &Space, ticks: &[i32]) -> Option<Vec<Point>> {
    let me = sc.soft(&sc.me, ticks);
    let yaw = sc.me[sc.i(ticks[ticks.len() - 1])][4];
    let (far, dir) = [180.0, 160.0, 200.0, 140.0, 220.0].map(|side| {
        let dir = flat(yaw + side);
        (low(&me.iter().step_by(4).chain(me.last()).map(|c| sp.reach(c, &dir, 180.0)).collect::<Vec<_>>()), dir)
    }).into_iter().max_by(|a, b| a.0.total_cmp(&b.0))?;
    if far < 2.2 * NEAR { return None } // too little to notice
    let gap: Vec<f64> = (0..ticks.len()).map(|j| far + (NEAR - far) * ease(j as f64 / DOLLY as f64)).collect();
    let cam: Vec<V3> = me.iter().zip(&gap).map(|(c, g)| add(c, &dir, *g)).collect();
    let ang: Vec<_> = me.iter().zip(&cam).map(|(m, c)| look(c, m)).collect();
    let fov: Vec<f64> = gap.iter().map(|g| 2.0 * (NEAR / g).atan().to_degrees()).collect();
    let n = (ticks.len() - 1).saturating_sub(DOLLY).max(20);
    Some(land(sc, ticks, &cam, &ang, &fov, n, n))
}

/// Whether I was already aiming where he would die while he was still somewhere else.
fn prefire(sc: &Scene) -> bool {
    let t = sc.kill.tick - 24;
    let (eye, spot) = (sc.eye(t), sc.enemy(sc.kill.tick));
    let off = |yaw: f64| (near(yaw, look(&eye, &spot)[1]) - look(&eye, &spot)[1]).abs();
    off(sc.me[sc.i(t)][4]) < 4.0 && off(look(&eye, &sc.enemy(t))[1]) > 5.0
}

fn xray(sc: &Scene, sp: &Space, ticks: &[i32]) -> Option<Vec<Point>> {
    let kill = sc.kill.tick;
    if !(sc.kill.wallbang || prefire(sc)) || !(150.0..2000.0).contains(&dist(&sc.eye(kill), &sc.enemy(kill))) {
        return None;
    }
    let foe = sc.soft(&sc.foe, ticks);
    let me = sc.soft(&sc.me, ticks);
    let mut away: Vec<[f64; 1]> = me.iter().zip(&foe).map(|(m, f)| [look(m, f)[1]]).collect();
    for j in 1..away.len() { away[j][0] = near(away[j][0], away[j - 1][0]) }
    let away = smooth(&away, 31);
    let n = ticks.len() * 3 / 5; // on the way to my eyes; until then beside him
    // Off the line between us, so it does not go through his body, but not so much that he leaves the picture.
    let mut choices = [25.0, -25.0, 35.0, -35.0].map(|side| {
        (low(&foe.iter().zip(&away).take(ticks.len() - n / 2).step_by(4).map(|(c, a)| sp.reach(c, &flat(a[0] + side), 100.0)).collect::<Vec<_>>()), side)
    });
    choices.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (gap, side) in choices {
        if gap < 60.0 { break }
        let cam: Vec<V3> = foe.iter().zip(&away).map(|(c, a)| add(c, &flat(a[0] + side), gap)).collect();
        let ang: Vec<_> = me.iter().zip(&cam).map(|(m, c)| look(c, m)).collect();
        let mut out = land(sc, ticks, &cam, &ang, &vec![FOV; ticks.len()], n, n.min(80));
        if through_opening(sp.walls.as_ref()?, &mut out, n).is_none() { continue }
        if !out.iter().any(|p| obstructed(sc, Shot::Xray, p) || sc.foggy(&p.1, p.0)) { return Some(out) }
    }
    None
}

/// Check segments, not just frames: two valid positions can be on opposite sides of a wall.
fn through_opening(walls: &Walls, out: &mut [Point], n: usize) -> Option<()> {
    let clear = |path: &[Point]| path.windows(2).all(|p| walls.clear(&p[0].1, &p[1].1));
    if clear(out) { return Some(()) }
    let last = out.len() - 1;
    let from = last - n;
    let route = walls::passage(walls, out[from].1, out[last].1, n + 1)?;
    for i in 1..n {
        let t = ease(i as f64 / n as f64) * n as f64;
        let j = (t as usize).min(n - 1);
        out[from + i].1 = lerp(route[j], route[j+1], t - j as f64);
    }
    clear(out).then_some(())
}

fn orbit(sc: &Scene, sp: &Space, ticks: &[i32]) -> Option<Vec<Point>> {
    const EACH: usize = 10; // degrees
    const TURN: f64 = 200.0;
    let me = sc.soft(&sc.me, ticks);
    let room: Vec<f64> = (0..360).step_by(EACH).map(|a| {
        let dir = flat(a as f64);
        // up to where nobody is in the way
        low(&me.iter().zip(ticks).step_by(4).map(|(c, t)| {
            let far = sp.reach(c, &dir, 110.0);
            (0..=(far / 8.0) as usize).map(|k| k as f64 * 8.0).find(|x| sc.blocked(&add(c, &dir, *x), *t)).map_or(far, |x| x - 8.0)
        }).collect::<Vec<_>>())
    }).collect();
    let all = room.len();
    // The widest arc with room, and in it the part with the victim behind me.
    let run = |a: usize| (0..all).take_while(|i| room[(a + i) % all] >= 50.0).count();
    let a = (0..all).max_by_key(|a| run(*a))?;
    let wide = if run(a) == all { 360.0 } else { run(a).saturating_sub(1) as f64 * EACH as f64 };
    if wide < 120.0 { return None }
    let turn = wide.min(TURN);
    let (first, back) = ((a * EACH) as f64, look(&sc.enemy(sc.kill.tick), &sc.eye(sc.kill.tick))[1]);
    let mid = first + if wide == 360.0 { back - first } else { (near(back, first + wide / 2.0) - first).clamp(turn / 2.0, wide - turn / 2.0) };
    let last = ticks.len() - 1;
    let yaw: Vec<f64> = (0..=last).map(|j| mid - turn / 2.0 + turn * j as f64 / last as f64).collect();
    let gap: Vec<f64> = yaw.iter().map(|y| {
        let i = (y / EACH as f64).floor() as i64;
        [i, i + 1].iter().map(|i| room[i.rem_euclid(all as i64) as usize]).fold(f64::MAX, f64::min)
    }).collect();
    let gap = hug(&gap, 9);
    Some((0..=last).map(|j| {
        let cam = add(&me[j], &flat(yaw[j]), gap[j]);
        let [pitch, _] = look(&cam, &add(&me[j], &[0.0, 0.0, 1.0], -12.0));
        (ticks[j], cam, [pitch, yaw[j] + 180.0], FOV)
    }).collect())
}

fn bullet(sc: &Scene, ticks: &[i32]) -> Option<Vec<Point>> {
    projectile(sc, ticks, false)
}

fn projectile(sc: &Scene, ticks: &[i32], manual: bool) -> Option<Vec<Point>> {
    let k = sc.kill;
    let (eye, foe) = (sc.eye(k.tick), sc.enemy(k.tick));
    let far = dist(&eye, &foe);
    // Through a wall or a smoke the line is not free; otherwise the shot itself proves it is.
    if !manual && (k.wallbang || k.thrusmoke || far < if SNIPERS.contains(&k.weapon.as_str()) { 500.0 } else { 1100.0 }) {
        return None;
    }
    let hit = add(&foe, &[0.0, 0.0, 1.0], if k.headshot { 0.0 } else { -14.0 });
    let l = dist(&eye, &hit);
    let (a, b) = (lerp(eye, hit, (45.0 / l).min(0.18)), lerp(eye, hit, 1.0 - (90.0 / l).min(0.32)));
    let n = f64::from(k.tick - ticks[0]);
    Some(ticks.iter().map(|t| {
        let q = f64::from(t - ticks[0]) / n;
        let cam = lerp(a, b, ease(q));
        // At the end it watches him fall.
        let fall = 30.0 * ease((q - 1.0) * n / f64::from(ticks[ticks.len() - 1] - k.tick));
        (*t, cam, look(&cam, &add(&hit, &[0.0, 0.0, 1.0], -fall)), FOV - 15.0 * ease(q))
    }).collect())
}

fn angle(sc: &Scene, sp: &Space, ticks: &[i32]) -> Option<Vec<Point>> {
    let kill = sc.kill.tick;
    let (me, foe) = (sc.soft(&sc.me, ticks), sc.soft(&sc.foe, ticks));
    let (eye, dead) = (sc.eye(kill), sc.enemy(kill));
    let shot: Vec<V3> = if sc.kill.wallbang { vec![] } else { steps(&eye, &dead, 16.0).collect() }; // his bullet's way is free too
    let free = |p: &V3| sp.open(p) || shot.iter().any(|s| dist(s, p) < 20.0);
    let seen = |c: &V3, b: &V3| { let all: Vec<bool> = steps(c, b, 24.0).map(|p| free(&p)).collect(); all.iter().filter(|f| **f).count() as f64 / all.len() as f64 };
    let mut best: Option<(f64, V3, V3)> = None;
    for (of, other) in [(&eye, &dead), (&dead, &eye)] {
        let yaw = look(of, other)[1];
        for side in [60.0, 80.0, 100.0, 120.0, 140.0, 155.0].iter().flat_map(|s| [*s, -*s]) {
            let dir = flat(yaw + side);
            let room = sp.reach(of, &dir, 200.0);
            for gap in [200.0, 160.0, 120.0, 90.0, 70.0].into_iter().filter(|g| *g <= room) {
                let (a, b) = (add(of, &dir, gap), add(of, &dir, gap * 0.85));
                // Both stay in the picture and none in front of the lens.
                let apart = |j: usize| { let c = lerp(a, b, j as f64 / (ticks.len() - 1) as f64); let y = look(&c, &me[j])[1]; (near(look(&c, &foe[j])[1], y) - y).abs() };
                if (0..ticks.len()).step_by(4).any(|j| apart(j) > 64.0 || dist(&a, &me[j]).min(dist(&a, &foe[j])).min(dist(&b, &me[j])).min(dist(&b, &foe[j])) < 45.0) { continue }
                let clear = seen(&a, other).min(seen(&b, other));
                if clear < 0.8 || sc.sight_foggy(&a, &eye, kill) || sc.sight_foggy(&a, &dead, kill) { continue }
                let score = clear + (apart(ticks.len() / 2) / 60.0).min(0.6) + if *of == eye { 0.1 } else { 0.0 };
                if best.as_ref().is_none_or(|b| score > b.0) && sp.walls.as_ref().is_none_or(|w| [&a, &b].iter().all(|c| w.clear(c, &eye) && w.clear(c, &dead))) { best = Some((score, a, b)) }
            }
        }
    }
    let (_, a, b) = best?;
    let last = ticks.len() - 1;
    let cam: Vec<V3> = (0..=last).map(|j| lerp(a, b, j as f64 / last as f64)).collect();
    let mut ang: Vec<[f64; 2]> = (0..=last).map(|j| {
        let (x, y) = (look(&cam[j], &me[j]), look(&cam[j], &foe[j]));
        lerp(x, [y[0], near(y[1], x[1])], 0.5)
    }).collect();
    for j in 1..=last { ang[j][1] = near(ang[j][1], ang[j - 1][1]) }
    let ang = smooth(&ang, 15);
    // Closer when both are far: as wide as the two of them, and as the one in front.
    let fov = (0..=last).map(|j| {
        let (x, y) = (look(&cam[j], &me[j])[1], look(&cam[j], &foe[j])[1]);
        ((near(x, y) - y).abs() + 26.0).max(2.0 * (55.0 / dist(&cam[j], &me[j]).min(dist(&cam[j], &foe[j]))).atan().to_degrees())
    }).fold(45.0, f64::max).min(FOV);
    Some((0..=last).map(|j| (ticks[j], cam[j], ang[j], fov)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::Kind;

    const KILL: i32 = 1000;

    /// What is wrong with a flight, if anything.
    fn wrong(shot: Shot, sc: &Scene, p: &[Point]) -> Option<String> {
        let last = p.last().unwrap();
        let far = dist(&sc.eye(sc.kill.tick), &sc.enemy(sc.kill.tick)).max(1000.0);
        let (mut step, mut jerk, mut turn, mut fov) = (0f64, 0f64, 0f64, (f64::MAX, 0f64));
        for (i, w) in p.windows(2).enumerate() {
            if w[1].0 != w[0].0 + 1 { return Some(format!("tick {} after {}", w[1].0, w[0].0)) }
            step = step.max(dist(&w[0].1, &w[1].1));
            turn = turn.max((w[1].2[1] - w[0].2[1]).abs().max((w[1].2[0] - w[0].2[0]).abs()));
            if i > 0 { jerk = jerk.max(dist(&add(&w[0].1, &w[0].1, 1.0), &add(&w[1].1, &p[i - 1].1, 1.0))) }
        }
        for x in p { fov = (fov.0.min(x.3), fov.1.max(x.3)) }
        let end = shot.opens().then(|| (dist(&last.1, &sc.eye(last.0)), (last.2[0] - sc.me[sc.i(last.0)][3]).abs() + (near(last.2[1], sc.me[sc.i(last.0)][4]) - sc.me[sc.i(last.0)][4]).abs(), (last.3 - FOV).abs()));
        let bad = step > far / 25.0 || jerk > 9.0 || turn > 8.0 || fov.0 < 25.0 || fov.1 > 110.0 || p.iter().any(|x| x.1.iter().chain(&x.2).any(|v| !v.is_finite()) || x.2[0].abs() > 89.0) || end.is_some_and(|e| e.0 > 0.01 || e.1 > 0.01 || e.2 > 0.01);
        bad.then(|| format!("step {step:.1} jerk {jerk:.1} turn {turn:.1} fov {fov:?} end {end:?}"))
    }

    fn body(x: f64, y: f64, yaw: f64) -> [f64; 5] { [x, y, 0.0, 2.0, yaw] }

    /// I run along x until 100 ticks before the kill and turn to him, 600 units to the side, who walks to the spot.
    fn scene<'a>(kill: &'a Kill, far: f64, smokes: &'a [Smoke]) -> Scene<'a> {
        let t = |i: i32| f64::from(i - BACK);
        let me = (0..=BACK + AFTER).map(|i| body(3.5 * t(i).min(-40.0), 0.0, 170.0 + 100.0 * ease((t(i) + 90.0) / 40.0))).collect();
        let foe = (0..=BACK + AFTER).map(|i| body(-140.0 + 1.5 * t(i).min(0.0), -far, 90.0)).collect();
        Scene { kill, me, foe, others: vec![], smokes }
    }

    fn wall(a: V3, b: V3, c: V3, d: V3) -> [[V3; 3]; 2] { [[a, b, c], [a, c, d]] }

    fn ground() -> Vec<[V3; 3]> {
        wall([-4000.0, -4000.0, 0.0], [4000.0, -4000.0, 0.0], [4000.0, 4000.0, 0.0], [-4000.0, 4000.0, 0.0]).into()
    }

    /// An open square, where grenades flew everywhere.
    fn square() -> Space {
        let grid = |each: i32| (-2400 / each..2400 / each).flat_map(move |x| (-2400 / each..2400 / each).map(move |y| [f64::from(x * each), f64::from(y * each)]));
        Space::new(grid(24).map(|p| [p[0], p[1], 0.0]), grid(64).flat_map(|p| (0..40).map(move |z| [p[0], p[1], f64::from(z) * 24.0])), Some(Arc::new(Walls(ground()))))
    }

    fn kill(weapon: &str) -> Kill {
        Kill { tick: KILL, weapon: weapon.into(), ..Default::default() }
    }

    fn start(shot: Shot) -> i32 { KILL - shot.span().0 }

    #[test]
    fn manual_shots_cover_short_distances() {
        let k = kill("awp");
        let sc = scene(&k, 120.0, &[]);
        let sp = square();
        for b in crate::effects::ALL.into_iter().filter(|b| b.opens() || b.shot().is_some()) {
            let path = compact(b, &sc, &sp, k.tick - b.span().0).unwrap();
            assert!(path.iter().all(|p| p.1.iter().chain(&p.2).all(|v| v.is_finite())));
            if b.opens() {
                let p = path.last().unwrap();
                assert!(dist(&p.1, &sc.eye(p.0)) < 0.01);
            }
        }
    }

    #[test]
    fn a_camera_from_far_away_does_not_stop_dead() {
        let k = kill("awp");
        let sc = scene(&k, 1500.0, &[]);
        let speed = |b: crate::effects::Big, n: usize| {
            let ticks: Vec<i32> = (KILL - b.span().0..=KILL - b.span().1).collect();
            let far = add(&sc.eye(*ticks.last().unwrap()), &[0.0, 1.0, 0.0], 1500.0);
            let p = land(&sc, &ticks, &vec![far; ticks.len()], &vec![[0.0; 2]; ticks.len()], &vec![FOV; ticks.len()], n, n);
            let l = p.len();
            (dist(&p[l - 2].1, &p[l - 1].1), p.windows(2).map(|w| dist(&w[0].1, &w[1].1)).fold(0.0, f64::max))
        };
        let (end, most) = speed(crate::effects::Big::Xray, 127);
        assert!(end < 6.0 && most < 24.0, "{end} {most}"); // it was 17.7 at the end; I may be running too
    }

    #[test]
    fn a_manual_camera_takes_the_side_without_the_wall() {
        let k = kill("awp");
        let mut sc = scene(&k, 600.0, &[]);
        for r in &mut sc.me { r[0] = -140.0 } // standing, or I would walk through the wall
        let me = sc.eye(KILL);
        let b = crate::effects::Big::Angle; // it stays: easy to tell where
        let sides = |walls: &[f64]| Space { walls: Some(Arc::new(Walls(walls.iter().flat_map(|x| wall([me[0] + x, -3000.0, -500.0], [me[0] + x, 3000.0, -500.0], [me[0] + x, 3000.0, 900.0], [me[0] + x, -3000.0, 900.0])).collect()))), dives: Mutex::default(), ..square() };
        for near in [25.0, -25.0] {
            let p = compact(b, &sc, &sides(&[near]), KILL - b.span().0).expect("the other side is free");
            assert!(p.iter().all(|p| (p.1[0] - me[0]) * near < 0.0 && dist(&p.1, &sc.eye(p.0)) > 60.0));
        }
        assert!(compact(b, &sc, &sides(&[25.0, -25.0]), KILL - b.span().0).is_none());
    }

    #[test]
    fn a_manual_camera_does_not_fly_through_smoke() {
        let k = kill("awp");
        let smoke = |sc: &Scene| Smoke { up: 0, gone: i32::MAX, at: lerp(sc.eye(KILL), sc.enemy(KILL), 0.5) };
        let clear = scene(&k, 600.0, &[]);
        let fog = [smoke(&clear)];
        let sp = Space { walls: Some(Arc::new(Walls(ground()))), dives: Mutex::default(), ..square() };
        let b = crate::effects::Big::Path;
        assert!(compact(b, &clear, &sp, KILL - b.span().0).is_some());
        assert!(compact(b, &scene(&k, 600.0, &fog), &sp, KILL - b.span().0).is_none());
    }

    #[test]
    fn the_tracking_shot_comes_from_the_side_that_turns_least() {
        let k = kill("awp");
        let sp = square();
        for look in [90.0, -90.0] {
            let mut sc = scene(&k, 600.0, &[]);
            let ticks: Vec<i32> = (start(Shot::Travel)..=KILL - 58).collect();
            let me = sc.soft(&sc.me, &ticks);
            let ahead = super::look(&me[0], &me[me.len() - 1])[1];
            for r in &mut sc.me { r[4] = ahead + look }
            let p = travel(&sc, &sp, &ticks).unwrap();
            let turn = p.windows(2).map(|w| (w[1].2[1] - w[0].2[1]).abs()).fold(0.0, f64::max);
            assert!(turn < 1.7, "{look}: {turn}");
        }
    }

    #[test]
    fn every_shot_flies_softly_and_ends_where_it_must() {
        let sp = square();
        for shot in ALL {
            let k = Kill { wallbang: shot == Shot::Xray, ..kill("awp") };
            let sc = scene(&k, 600.0, &[]);
            let p = fly(shot, &sc, &sp, start(shot)).unwrap_or_else(|| panic!("{shot:?} has no camera"));
            assert_eq!(wrong(shot, &sc, &p), None, "{shot:?}");
            let (before, after) = shot.span();
            assert_eq!((p[0].0, p[p.len() - 1].0), (KILL - before, if shot.opens() { KILL - after } else { KILL + after }), "{shot:?}");
            if shot.opens() { // the song may start the clip later
                let late = fly(shot, &sc, &sp, start(shot) + 30).unwrap_or_else(|| panic!("{shot:?} has no late camera"));
                assert_eq!((wrong(shot, &sc, &late), late[0].0), (None, start(shot) + 30), "{shot:?}");
            }
        }
    }

    #[test]
    fn nobody_stands_in_front_of_the_orbit() {
        let (sp, k) = (square(), kill("awp"));
        let mut sc = scene(&k, 600.0, &[]);
        let at = sc.me[sc.i(KILL)];
        sc.others = vec![vec![body(at[0] + 80.0, at[1], 0.0); sc.me.len()]];
        let p = fly(Shot::Orbit, &sc, &sp, start(Shot::Orbit)).expect("the other side is free");
        assert!(p.iter().all(|p| (p.1[0] - at[0] - 80.0).hypot(p.1[1] - at[1]) >= 47.0));
    }

    #[test]
    fn the_camera_takes_the_door_instead_of_jumping_the_wall() {
        let side = |a, b| wall([200.0, a, -500.0], [200.0, b, -500.0], [200.0, b, 1000.0], [200.0, a, 1000.0]);
        let walls = Walls([side(-1500.0, 80.0), side(190.0, 1500.0)].concat());
        let mut path: Vec<Point> = (0..=100).map(|i| (i, [4.0*i as f64, 0.0, 64.0], [0.0; 2], FOV)).collect();
        through_opening(&walls, &mut path, 100).unwrap();
        assert!(path.windows(2).all(|p| walls.clear(&p[0].1, &p[1].1) && dist(&p[0].1, &p[1].1) < 12.0));
        assert!(path.iter().any(|p| (p.1[0] - 200.0).abs() < 6.0 && (80.0..190.0).contains(&p.1[1])));
        assert_eq!(path[100].1, [400.0, 0.0, 64.0]);
    }

    #[test]
    fn nothing_flies_where_nobody_was() {
        let none = Space::default();
        for shot in ALL.into_iter().filter(|s| *s != Shot::Bullet) { // that one flies along the shot
            let k = Kill { wallbang: shot == Shot::Xray, ..kill("awp") };
            assert!(fly(shot, &scene(&k, 600.0, &[]), &none, start(shot)).is_none(), "{shot:?}");
        }
    }

    #[test]
    fn a_smoke_or_a_late_clip_leaves_no_camera() {
        let sp = square();
        let everywhere: Vec<Smoke> = (-12..12).flat_map(|x| (-12..12).flat_map(move |y| (0..5).map(move |z| Smoke { up: 0, gone: i32::MAX, at: [f64::from(x) * 200.0, f64::from(y) * 200.0, f64::from(z) * 200.0] }))).collect();
        for shot in ALL {
            let k = Kill { wallbang: shot == Shot::Xray, ..kill("awp") };
            assert!(fly(shot, &scene(&k, 600.0, &everywhere), &sp, start(shot)).is_none(), "{shot:?}");
            if shot.opens() { assert!(fly(shot, &scene(&k, 600.0, &[]), &sp, KILL - shot.span().1 - 40).is_none(), "{shot:?}") }
        }
    }

    #[test]
    fn the_dive_comes_in_by_the_door() {
        let k = kill("awp");
        let sc = scene(&k, 600.0, &[]);
        let ticks: Vec<i32> = (start(Shot::Dive)..=KILL - 58).collect();
        let me = sc.me[sc.i(KILL - 58)];
        // a house of 480 units around me, under a roof at 150; `door`: 100 wide, on the side of x
        let house = |door: bool| {
            let (a, b, c, d) = (me[0] - 240.0, me[0] + 240.0, me[1] - 240.0, me[1] + 240.0);
            let up = |x: f64, y: f64, x2: f64, y2: f64, from: f64| wall([x, y, from], [x2, y2, from], [x2, y2, 150.0], [x, y, 150.0]);
            let gap = if door { 50.0 } else { 0.0 };
            let mut all = ground();
            for w in [wall([a, c, 150.0], [b, c, 150.0], [b, d, 150.0], [a, d, 150.0]), up(a, c, b, c, 0.0), up(a, d, b, d, 0.0), up(a, c, a, d, 0.0),
                up(b, c, b, me[1] - gap, 0.0), up(b, me[1] + gap, b, d, 0.0), up(b, me[1] - gap, b, me[1] + gap, 110.0)] { all.extend(w) }
            Space { walls: Some(Arc::new(Walls(all))), dives: Mutex::default(), ..square() }
        };
        assert!(dive(&sc, &house(false), &ticks).is_none());
        let sp = house(true);
        assert!(!sp.dive(&me).unwrap().0 && square().dive(&me).unwrap().0);
        let p = dive(&sc, &sp, &ticks).unwrap();
        assert_eq!(wrong(Shot::Dive, &sc, &p), None);
        let inside = |p: &V3| (p[0] - me[0]).abs() < 240.0 && (p[1] - me[1]).abs() < 240.0;
        assert!(p[0].1[2] > 300.0 && p.iter().all(|p| !inside(&p.1) || p.1[2] < 150.0));
        let door = p.windows(2).find(|w| !inside(&w[0].1) && inside(&w[1].1)).unwrap()[1].1;
        assert!(door[0] > me[0] + 230.0 && (door[1] - me[1]).abs() < 50.0 && door[2] < 110.0, "{door:?}");
        assert!(p.windows(2).all(|w| w[1].1[2] < w[0].1[2] + 1.0)); // never up again
    }

    #[test]
    fn dolly_keeps_my_size() {
        let k = kill("ak47");
        let sc = scene(&k, 600.0, &[]);
        let p = fly(Shot::Dolly, &sc, &square(), start(Shot::Dolly)).unwrap();
        let ticks: Vec<i32> = p.iter().map(|p| p.0).collect();
        let me = sc.soft(&sc.me, &ticks);
        let size = |j: usize| 1.0 / (dist(&p[j].1, &me[j]) * (p[j].3.to_radians() / 2.0).tan());
        assert!((0..30).all(|j| (size(j) / size(0) - 1.0).abs() < 0.02) && p[30].3 > p[0].3 + 5.0);
    }

    #[test]
    fn bullet_arrives_with_the_shot_and_wants_distance() {
        let (k, wall, ak) = (kill("awp"), Kill { wallbang: true, ..kill("awp") }, kill("ak47"));
        let sc = scene(&k, 900.0, &[]);
        let p = fly(Shot::Bullet, &sc, &Space::default(), 0).unwrap();
        let hit = p.iter().find(|p| p.0 == KILL).unwrap();
        assert!(dist(&p[0].1, &sc.eye(KILL)) < 50.0 && dist(&hit.1, &sc.enemy(KILL)) < 95.0);
        for (k, far) in [(&k, 400.0), (&wall, 900.0), (&ak, 900.0)] { assert!(fly(Shot::Bullet, &scene(k, far, &[]), &Space::default(), 0).is_none()) }
    }

    #[test]
    fn angle_has_both_in_the_picture() {
        let k = kill("ak47");
        let sc = scene(&k, 600.0, &[]);
        for (t, c, [_, yaw], fov) in fly(Shot::Angle, &sc, &square(), 0).unwrap() {
            for who in [sc.eye(t), sc.enemy(t)] { assert!((near(look(&c, &who)[1], yaw) - yaw).abs() < fov / 2.0) }
        }
    }

    #[test]
    fn angle_sees_both_past_the_walls() {
        let k = kill("ak47");
        let sc = scene(&k, 600.0, &[]);
        let x = sc.eye(KILL)[0]; // the enemy stands at the same x
        let sp = |at: &[f64]| Space { walls: Some(Arc::new(Walls(at.iter().flat_map(|x| wall([*x, -900.0, 0.0], [*x, 300.0, 0.0], [*x, 300.0, 300.0], [*x, -900.0, 300.0])).collect()))), ..square() };
        assert!(fly(Shot::Angle, &sc, &sp(&[x - 20.0, x + 20.0]), 0).is_none());
        for side in [30.0, -30.0] {
            assert!(fly(Shot::Angle, &sc, &sp(&[x + side]), 0).unwrap().iter().all(|p| (p.1[0] - x) * side < side * side));
        }
    }

    #[test]
    fn suits_follow_the_kind_of_round() {
        let (k, wall) = (kill("ak47"), Kill { wallbang: true, ..kill("ak47") });
        assert!(suits(Shot::Dive, &k, true, 1) && suits(Shot::Dolly, &k, false, 3) && !suits(Shot::Dive, &k, false, 2));
        assert!(suits(Shot::Orbit, &k, false, 2) && !suits(Shot::Orbit, &k, false, 1));
        assert!(suits(Shot::Xray, &wall, false, 1) && !suits(Shot::Bullet, &wall, false, 1) && !suits(Shot::Bullet, &kill("knife_karambit"), false, 1));
    }

    /// Every shot over every kill of a real demo, and what cannot be flown softly:
    /// DEMO=<part of the name> cargo test --release real_cams -- --ignored --nocapture
    #[test]
    #[ignore]
    fn real_cams() {
        let code = crate::tests::local("DEMO").expect("fill in DEMO in .env");
        let demos = crate::steam::list_demos(&crate::steam::replays_dir(&crate::steam::find_cs2("").unwrap()));
        let mut bad = 0;
        for demo in demos.iter().filter(|d| code.split(',').any(|c| d.to_string_lossy().contains(c))) {
            let info = demo::parse(demo, &crate::tests::me().unwrap()).unwrap();
            let all = cine::kills(&info, 0);
            let t = std::time::Instant::now();
            let seen = cine::seen(demo, &all).unwrap();
            let tracks = t.elapsed().as_secs_f64();
            space(demo).unwrap();
            eprintln!("== {}: {} kills, tracks {tracks:.1}s, space {:.1}s", info.maps[0], all.len(), t.elapsed().as_secs_f64() - tracks);
            for shot in ALL {
                let t = std::time::Instant::now();
                let (mut fit, mut flown, mut any, mut turns) = (0, 0, 0, vec![]);
                for k in &info.kills {
                    let rd = &info.rounds[&k.round];
                    let job = Job {
                        name: String::new(), kind: Kind::Me, round: k.round, lead: 0, start: k.tick - shot.span().0, end: 0, cut: (0, 0), stop: 0, reset: 0, round_end: 0, slot: 0, switches: vec![], title: String::new(),
                        badge: String::new(), kills: vec![k.clone()], score: 0.0, impact: 0.0, slow: false, cine: None, split: false, freeze: None, before: vec![], card: None,
                    };
                    let p = path(shot, demo, &all, &job);
                    let ok = suits(shot, k, rd.clutch > 0, rd.kills.len());
                    (fit, any, flown) = (fit + ok as i32, any + p.is_some() as i32, flown + (ok && p.is_some()) as i32);
                    turns.extend(p.as_ref().filter(|_| ok).map(|p| p.windows(2).map(|w| (w[1].2[1] - w[0].2[1]).abs()).fold(0.0, f64::max)));
                    if let Some(e) = p.and_then(|p| wrong(shot, &Scene::new(&seen, k).unwrap(), &p)) { bad += 1; eprintln!("   {shot:?} R{} tick {}: {e}", k.round, k.tick) }
                }
                let manual: Vec<_> = info.kills.iter().map(|k| {
                    let (b, sc) = (crate::effects::ALL.into_iter().find(|b| b.shot() == Some(shot)).unwrap(), Scene::new(&seen, k)?);
                    let p = compact(b, &sc, &*space(demo).unwrap(), k.tick - b.span().0)?;
                    Some(p[..p.len() / 2 - 1].iter().map(|p| dist(&p.1, &sc.eye(p.0)).min(dist(&p.1, &sc.enemy(p.0)))).fold(f64::MAX, f64::min))
                }).collect();
                let inside = manual.iter().flatten().filter(|d| **d < 30.0).count();
                if shot != Shot::Bullet { bad += inside as i32 }
                eprintln!("{shot:?}: by hand {} of {}, {inside} inside a body", manual.iter().flatten().count(), manual.len());
                eprintln!("{shot:?}: suits {fit}, flies {flown} of them, {any} of all; {:.0} ms a kill; turns {turns:.1?}", t.elapsed().as_secs_f64() * 1000.0 / all.len() as f64);
            }
        }
        assert_eq!(bad, 0);
    }
}

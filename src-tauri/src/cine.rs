//! The camera path of a round: close in front of the victim, then along the line of the shot into my eyes, which it reaches
//! `ARRIVE` ticks before the kill; from there the clip is my first person.
use crate::cams;
use crate::config::Res;
use crate::demo::{self, Info, Kill, TICKRATE, TICKS};
use crate::effects::Big;
use crate::plan::Job;
use parser::second_pass::variants::VarVec;
use std::f64::consts::PI;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub const LEAD: i32 = 230; // ticks before the kill where the clip starts
pub const ARRIVE: i32 = 58; // at the latest: later if I was still stepping out of cover
pub const LEAVE: i32 = 175; // it stops following him here
const AHEAD: f64 = 48.0; // units in front of him along his own path
pub(crate) const EYE: f64 = 62.0;

/// (tick, position, [pitch, yaw], fov)
pub type Point = (i32, [f64; 3], [f64; 2], f64);

pub(crate) type Track = (Vec<f64>, Vec<[f64; 5]>); // ticks, [x, y, z, pitch, yaw]

pub(crate) const AFTER: i32 = 48; // and this many after it, for the replays of `cams`

/// Where everyone was, every other tick, in the 9 s before each kill of mine, and all the smokes of the demo.
pub(crate) struct Seen { pub players: HashMap<i64, Track>, pub smokes: Vec<Smoke> }
pub(crate) struct Smoke { pub up: i32, pub gone: i32, pub at: [f64; 3] }

/// Reading the demo takes seconds, and the page of the match asks again with each option.
pub(crate) fn seen(demo_path: &Path, kills: &[i32]) -> Res<Arc<Seen>> {
    type Kept = (PathBuf, Vec<i32>, Arc<Seen>);
    static LAST: Mutex<Vec<Kept>> = Mutex::new(vec![]);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(k) = last.iter().find(|k| k.0 == demo_path && k.1 == kills) { return Ok(k.2.clone()) }
    let new = Arc::new(read(demo_path, kills)?);
    if last.len() > 9 { last.remove(0); }
    last.push((demo_path.into(), kills.into(), new.clone()));
    Ok(new)
}

/// Where everyone was at `ticks`, by slot.
pub(crate) fn tracks(demo_path: &Path, ticks: Vec<i32>) -> Res<HashMap<i64, Track>> {
    const CROUCH: f64 = 16.0; // units my eyes go down
    let cols = ["X", "Y", "Z", "pitch", "yaw", "duck_amount"];
    let out = demo::scan(demo_path, demo::Query { player: &["X", "Y", "Z", "pitch", "yaw", "duck_amount", "user_id"], ticks, ..Default::default() })?;
    let ints = demo::rows(&out, &["tick", "user_id"]);
    let f: Vec<Vec<Option<f32>>> = cols.iter().map(|c| {
        let p = out.prop_controller.prop_infos.iter().find(|p| p.prop_friendly_name == *c);
        match p.and_then(|p| out.df.get(&p.id)?.data.as_ref()) { Some(VarVec::F32(v)) => v.clone(), _ => vec![] }
    }).collect();
    let mut players: HashMap<i64, Track> = HashMap::new();
    for (i, r) in ints.iter().enumerate() {
        let row: Option<Vec<f64>> = f[..5].iter().map(|c| c.get(i).copied().flatten().map(f64::from)).collect();
        let low = f[5].get(i).copied().flatten().map_or(0.0, f64::from).clamp(0.0, 1.0) * CROUCH;
        if let (Some(tick), Some(id), Some(row)) = (r[0], r[1], row) {
            let t = players.entry(id & 0xffff).or_default();
            if t.0.last().is_none_or(|l| *l < tick as f64) {
                t.0.push(tick as f64);
                t.1.push([row[0], row[1], row[2] - low, row[3], row[4]]); // so that the eyes are always `EYE` above it
            }
        }
    }
    Ok(players)
}

fn read(demo_path: &Path, kills: &[i32]) -> Res<Seen> {
    let ticks: Vec<i32> = kills.iter().flat_map(|k| (k - 576..=k + AFTER).filter(|t| t % 2 == 0).chain([*k])).collect::<BTreeSet<_>>().into_iter().collect();
    let players = tracks(demo_path, ticks)?;
    let grenades = demo::scan(demo_path, demo::Query { events: &["smokegrenade_detonate", "smokegrenade_expired"], ..Default::default() })?; // with the ticks the parser leaves the positions out
    let events: Vec<demo::Event> = grenades.game_events.iter().map(demo::Event).collect();
    let gone = |e: &demo::Event| events.iter().filter(|x| x.0.name == "smokegrenade_expired" && x.int("entityid") == e.int("entityid") && x.0.tick > e.0.tick).map(|x| x.0.tick).min();
    let smokes = events.iter().filter(|e| e.0.name == "smokegrenade_detonate")
        .map(|e| Smoke { up: e.0.tick, gone: gone(e).unwrap_or(i32::MAX), at: [e.float("x"), e.float("y"), e.float("z")] }).collect();
    Ok(Seen { players, smokes })
}

/// The kills of match `m`, in the ticks of its own demo.
pub fn kills(info: &Info, m: usize) -> Vec<i32> {
    let mut all: Vec<i32> = info.kills.iter().filter(|k| k.tick / TICKS == m as i32).map(|k| k.tick % TICKS).collect();
    all.sort();
    all
}

/// Whether the camera of `job` (`cine`) can be made: of an opener, wherever in its first second the song makes the clip start.
pub fn free(demos: &[PathBuf], info: &Info, job: &Job) -> bool {
    let (l, m, big) = (job.local(), job.of(), job.cine.unwrap_or(Big::Path));
    let (Some(demo), Some(k), Some(rd)) = (demos.get(m), l.kills.first(), info.rounds.get(&job.round)) else { return false };
    if big.shot().is_some_and(|s| !cams::suits(s, k, rd.clutch > 0, rd.kills.len())) { return false }
    // Flashed, my white screen covers the picture of the free camera too.
    let ((before, after), kill) = (big.span(), job.kills[0].tick);
    let until = if big.opens() { kill - after } else { kill + after };
    if big != Big::Enemy && info.blinds.iter().any(|b| b.2 == job.slot && b.0 < until && b.1 > kill - before) { return false }
    let all = kills(info, m);
    match big {
        Big::Enemy => k.wallbang || seen(demo, &all).is_ok_and(|s| flick(&s, k)),
        _ if big.opens() => [big.span().0, (big.latest() + 25).min(big.span().0)].iter().all(|lead| camera(big, demo, &all, &Job { start: k.tick - lead, ..l.clone() }).is_some()),
        _ => camera(big, demo, &all, &l).is_some(),
    }
}

/// Whether there is only sky over me where the dive of `job` ends.
pub fn outdoors(demos: &[PathBuf], info: &Info, job: &Job) -> bool {
    demos.get(job.of()).is_some_and(|d| cams::outdoors(d, &kills(info, job.of()), &job.local()))
}

/// The camera of `big` for `job` (local ticks), if it has one.
pub fn camera(big: Big, demo: &Path, kills: &[i32], job: &Job) -> Option<Vec<Point>> {
    match big.shot() {
        Some(shot) => cams::path(shot, demo, kills, job),
        None if big == Big::Path => path(demo, kills, job),
        None => None,
    }
}

/// Whether I turned fast onto the victim: more than 25 degrees in the last 0.2 s.
fn flick(seen: &Seen, k: &Kill) -> bool {
    let Some((ticks, at)) = seen.players.get(&(k.my_slot as i64)) else { return false };
    let yaw = |t: i32| at.get(ticks.partition_point(|x| *x < f64::from(t))).map(|r| r[4]);
    yaw(k.tick - 13).zip(yaw(k.tick)).is_some_and(|(a, b)| ((b - a + 540.0).rem_euclid(360.0) - 180.0).abs() > 25.0)
}

pub(crate) fn interp(x: f64, xs: &[f64], ys: &[f64]) -> f64 {
    let i = xs.partition_point(|v| *v < x);
    if i == 0 { return ys[0] }
    if i == xs.len() { return ys[ys.len() - 1] }
    let k = (x - xs[i - 1]) / (xs[i] - xs[i - 1]);
    ys[i - 1] + k * (ys[i] - ys[i - 1])
}

/// Moving average with a Hann window of `n`, the edges held.
pub(crate) fn smooth<const D: usize>(x: &[[f64; D]], n: usize) -> Vec<[f64; D]> {
    let w: Vec<f64> = (1..=n).map(|k| 0.5 - 0.5 * (2.0 * PI * k as f64 / (n + 1) as f64).cos()).collect();
    let sum: f64 = w.iter().sum();
    let p = n / 2;
    (0..x.len()).map(|i| {
        let mut o = [0.0; D];
        for (k, wk) in w.iter().enumerate() {
            let j = (i + k).saturating_sub(p).min(x.len() - 1);
            for d in 0..D { o[d] += wk * x[j][d] / sum }
        }
        o
    }).collect()
}

pub(crate) fn ease(q: f64) -> f64 { let q = q.clamp(0.0, 1.0); q * q * (3.0 - 2.0 * q) }

pub(crate) fn angles(d: [f64; 3]) -> [f64; 2] {
    [-d[2].atan2(d[0].hypot(d[1])).to_degrees(), d[1].atan2(d[0]).to_degrees()]
}

pub(crate) fn lerp<const D: usize>(a: [f64; D], b: [f64; D], k: f64) -> [f64; D] {
    std::array::from_fn(|d| a[d] + (b[d] - a[d]) * k)
}

/// The camera of `job` (local ticks) from its start to my eyes, or None when the kill is through smoke or a wall, or
/// the clip begins too late for it. `kills`: all of the match (`kills`).
pub fn path(demo_path: &Path, kills: &[i32], job: &Job) -> Option<Vec<Point>> {
    let k = job.kills.first()?;
    let (kill, start) = (k.tick, job.start);
    if k.thrusmoke || k.wallbang || start > kill - LEAVE - 16 {
        return None;
    }
    let seen = seen(demo_path, kills).ok()?;
    let track = |slot: i32| -> Option<Track> {
        let (t, at) = seen.players.get(&(slot as i64))?;
        let part = t.partition_point(|x| *x < f64::from(kill - 576))..t.partition_point(|x| *x <= f64::from(kill));
        Some((t[part.clone()].to_vec(), at[part].to_vec()))
    };
    let ((mt, m), (vt, v)) = (track(k.my_slot)?, track(k.victim_slot)?);
    let smokes: Vec<[f64; 3]> = seen.smokes.iter().filter(|s| (kill - 23 * TICKRATE..kill).contains(&s.up) && s.gone >= kill - LEAD - 16).map(|s| s.at).collect();
    if mt.len() < 50 || vt.len() < 50 {
        return None;
    }
    let col = |t: &[f64], a: &[[f64; 5]], c: usize, x: f64| interp(x, t, &a.iter().map(|r| r[c]).collect::<Vec<_>>());
    let full: Vec<f64> = (kill - 560..=kill).map(f64::from).collect();
    let en = smooth(&full.iter().map(|x| [col(&vt, &v, 0, *x), col(&vt, &v, 1, *x), col(&vt, &v, 2, *x)]).collect::<Vec<_>>(), 25);
    let mut s = vec![0.0];
    for w in en.windows(2) { s.push(s[s.len() - 1] + ((w[1][0] - w[0][0]).powi(2) + (w[1][1] - w[0][1]).powi(2) + (w[1][2] - w[0][2]).powi(2)).sqrt()) }
    let end = s[s.len() - 1];
    // He must walk forward, or the camera ends up behind him, in what is behind him.
    let at = |t: i32| en[(t - (kill - 560)).clamp(0, 560) as usize];
    let (a, b) = (at(start), at(kill - LEAVE));
    let (dx, dy, yaw) = (b[0] - a[0], b[1] - a[1], col(&vt, &v, 4, f64::from(kill - LEAVE)).to_radians());
    if dx.hypot(dy) < 50.0 || (dx * yaw.cos() + dy * yaw.sin()) / dx.hypot(dy) < 0.6 {
        return None;
    }
    // My eyes where I shot from: through the corner I was still behind, the line would cross the wall.
    let eye = |t: i32| { let x = f64::from(t); [col(&mt, &m, 0, x), col(&mt, &m, 1, x), col(&mt, &m, 2, x)] };
    let shot = eye(kill);
    let arrive = (kill - ARRIVE..kill - 16).find(|t| { let e = eye(*t); (e[0] - shot[0]).hypot(e[1] - shot[1]).hypot(e[2] - shot[2]) < 24.0 }).unwrap_or(kill - 16);
    let eye_t = f64::from(arrive);
    let eyes = [col(&mt, &m, 0, eye_t), col(&mt, &m, 1, eye_t), col(&mt, &m, 2, eye_t) + EYE];
    let death = { let d = en[en.len() - 1]; [d[0], d[1], d[2] + EYE - 4.0] };
    let l = ((eyes[0] - death[0]).powi(2) + (eyes[1] - death[1]).powi(2) + (eyes[2] - death[2]).powi(2)).sqrt();
    // The rail: his own path (where he walked, so free), then the line of the shot to my eyes.
    let rail = |u: f64| -> [f64; 3] {
        if u <= end {
            let at = |c: usize| interp(u, &s, &en.iter().map(|r| r[c]).collect::<Vec<_>>());
            [at(0), at(1), at(2) + EYE - 4.0]
        } else {
            lerp(death, eyes, ((u - end) / l).min(1.0))
        }
    };
    let ticks: Vec<i32> = (start..=arrive).collect();
    let i = (kill - LEAVE - start) as usize;
    let n = ticks.len() - 1 - i;
    let mut u: Vec<f64> = ticks.iter().map(|t| interp(f64::from(*t), &full, &s) + AHEAD).collect();
    // Leaves him at his speed and arrives softly (Hermite).
    let (a, b, v0) = (u[i], end + l, (u[i] - u[i.saturating_sub(8)]) / 8.0);
    let (m0, m1) = (v0 * n as f64, 0.25 * (b - a));
    for j in 0..=n {
        let q = j as f64 / n as f64;
        u[i + j] = (2.0 * q.powi(3) - 3.0 * q * q + 1.0) * a + (q.powi(3) - 2.0 * q * q + q) * m0 + (-2.0 * q.powi(3) + 3.0 * q * q) * b + (q.powi(3) - q * q) * m1;
    }
    let mut top = f64::MIN;
    for x in u.iter_mut() { top = top.max(x.min(b)); *x = top }
    let raw: Vec<[f64; 3]> = u.iter().map(|x| rail(*x)).collect();
    let soft = smooth(&raw, 21);
    let len = ticks.len();
    let cam: Vec<[f64; 3]> = (0..len).map(|j| lerp(soft[j], raw[j], ((j as f64 - (len as f64 - 14.0)) / 13.0).clamp(0.0, 1.0))).collect();
    // Looking at his face, then turning to where I look.
    let mut ang: Vec<[f64; 2]> = ticks.iter().zip(&cam).map(|(t, c)| {
        let x = f64::from(*t);
        angles([col(&vt, &v, 0, x) - c[0], col(&vt, &v, 1, x) - c[1], col(&vt, &v, 2, x) + EYE - 12.0 - c[2]])
    }).collect();
    for j in 1..len { ang[j][1] -= 360.0 * ((ang[j][1] - ang[j - 1][1]) / 360.0).round() }
    let mut mine = [col(&mt, &m, 3, eye_t), col(&mt, &m, 4, eye_t)];
    mine[1] += 360.0 * ((ang[len - 1][1] - mine[1]) / 360.0).round();
    let span = n as f64 * 0.75;
    for (j, a) in ang.iter_mut().enumerate() {
        let w = ((j as f64 - (len as f64 - 1.0 - span)) / span).clamp(0.0, 1.0);
        *a = lerp(*a, mine, w * w * (3.0 - 2.0 * w));
    }
    let mut ang = smooth(&ang, 41); // he may drop from a ledge or jump right in front of it
    let last = ang[len - 1];
    for (j, a) in ang[len - 24..].iter_mut().enumerate() { *a = lerp(*a, [a[0] + mine[0] - last[0], a[1] + mine[1] - last[1]], ease((j + 1) as f64 / 24.0)) }
    // A smoke the camera would fly into: grey screen.
    if cam.iter().any(|c| smokes.iter().any(|s| (c[0] - s[0]).hypot(c[1] - s[1]) < 190.0 && (c[2] - s[2]).abs() < 160.0)) {
        return None;
    }
    Some((0..len).map(|j| (ticks[j], cam[j], ang[j], 90.0 + 14.0 * (PI * ((j as f64 - i as f64) / n as f64).clamp(0.0, 1.0)).sin())).collect())
}

/// HLAE's campath file; `time`: the demo time of a tick.
pub fn xml(points: &[Point], time: impl Fn(i32) -> f64) -> String {
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<campath positionInterp=\"cubic\" rotationInterp=\"sCubic\" fovInterp=\"cubic\">\n<points>\n");
    for (j, (t, c, [pitch, yaw], fov)) in points.iter().enumerate() {
        if j % 4 != 0 && j != points.len() - 1 { continue }
        let (hp, hy) = (pitch.to_radians() / 2.0, yaw.to_radians() / 2.0);
        out += &format!(
            "<p t=\"{:.6}\" x=\"{:.4}\" y=\"{:.4}\" z=\"{:.4}\" fov=\"{fov:.3}\" rx=\"0\" ry=\"{pitch:.4}\" rz=\"{yaw:.4}\" qw=\"{:.7}\" qx=\"{:.7}\" qy=\"{:.7}\" qz=\"{:.7}\"/>\n",
            time(*t), c[0], c[1], c[2], hp.cos() * hy.cos(), -hp.sin() * hy.sin(), hp.sin() * hy.cos(), hp.cos() * hy.sin()
        );
    }
    out + "</points>\n</campath>\n"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smooth_keeps_a_line() {
        let line: Vec<[f64; 1]> = (0..40).map(|i| [i as f64]).collect();
        let s = smooth(&line, 9);
        assert!((s[20][0] - 20.0).abs() < 1e-9);
        assert_eq!(s.len(), 40);
    }

    #[test]
    fn xml_has_every_fourth_point_and_the_last() {
        let p: Vec<Point> = (0..10).map(|t| (t, [0.0; 3], [0.0, 90.0], 90.0)).collect();
        let x = xml(&p, |t| t as f64 / TICKRATE as f64);
        assert_eq!(x.matches("<p ").count(), 4); // 0, 4, 8, 9
        assert!(x.contains("qw=\"0.7071068\""));
    }

    #[test]
    fn a_flick_is_a_fast_turn() {
        // from 170 to -160 degrees: 30, through the back
        for (from, to, want) in [(170.0, -160.0, true), (10.0, 20.0, false)] {
            let ticks: Vec<f64> = (900..=1000).step_by(2).map(f64::from).collect();
            let at = ticks.iter().map(|t| [0.0, 0.0, 0.0, 0.0, if *t < 994.0 { from } else { to }]).collect();
            let seen = Seen { players: [(1, (ticks, at))].into(), smokes: vec![] };
            assert_eq!(flick(&seen, &Kill { tick: 1000, my_slot: 1, ..Default::default() }), want);
        }
    }
}

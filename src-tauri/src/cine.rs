//! The opening's camera: close in front of the victim, then along the line of the shot into my eyes, which it reaches
//! `ARRIVE` ticks before the kill; from there the clip is my first person.
use crate::config::Res;
use crate::demo::{self, TICKRATE};
use crate::plan::Job;
use parser::second_pass::variants::VarVec;
use std::f64::consts::PI;
use std::path::Path;

pub const LEAD: i32 = 230; // ticks before the kill where the video opens
pub const ARRIVE: i32 = 58; // at the latest: later if I was still stepping out of cover
const LEAVE: i32 = 175; // it stops following him here
const AHEAD: f64 = 48.0; // units in front of him along his own path
const EYE: f64 = 62.0;

/// (tick, position, [pitch, yaw], fov)
pub type Point = (i32, [f64; 3], [f64; 2], f64);

type Track = (Vec<f64>, Vec<[f64; 5]>); // ticks, [x, y, z, pitch, yaw]

/// Where my player and the victim of `kill` were, every other tick from 9 s before it, and the smokes that were up then.
fn tracks(demo_path: &Path, kill: i32, slots: [i32; 2]) -> Res<([Track; 2], Vec<[f64; 3]>)> {
    let ticks: Vec<i32> = (kill - 576..=kill).step_by(2).collect();
    let cols = ["X", "Y", "Z", "pitch", "yaw"];
    let out = demo::scan(demo_path, demo::Query { player: &["X", "Y", "Z", "pitch", "yaw", "user_id"], ticks, ..Default::default() })?;
    let grenades = demo::scan(demo_path, demo::Query { events: &["smokegrenade_detonate", "smokegrenade_expired"], ..Default::default() })?; // with the ticks the parser leaves the positions out
    let ints = demo::rows(&out, &["tick", "user_id"]);
    let f: Vec<Vec<Option<f32>>> = cols.iter().map(|c| {
        let p = out.prop_controller.prop_infos.iter().find(|p| p.prop_friendly_name == *c);
        match p.and_then(|p| out.df.get(&p.id)?.data.as_ref()) { Some(VarVec::F32(v)) => v.clone(), _ => vec![] }
    }).collect();
    let track = |slot: i32| {
        let mut t: Track = (vec![], vec![]);
        for (i, r) in ints.iter().enumerate() {
            let row: Option<Vec<f64>> = f.iter().map(|c| c.get(i).copied().flatten().map(f64::from)).collect();
            if let (Some(tick), Some(id), Some(row)) = (r[0], r[1], row) {
                if id & 0xffff == slot as i64 && t.0.last().is_none_or(|l| *l < tick as f64) {
                    t.0.push(tick as f64);
                    t.1.push([row[0], row[1], row[2], row[3], row[4]]);
                }
            }
        }
        t
    };
    let events: Vec<demo::Event> = grenades.game_events.iter().map(demo::Event).collect();
    let gone = |e: &demo::Event| events.iter().any(|x| x.0.name == "smokegrenade_expired" && x.int("entityid") == e.int("entityid") && x.0.tick > e.0.tick && x.0.tick < kill - LEAD - 16);
    let smokes = events.iter()
        .filter(|e| e.0.name == "smokegrenade_detonate" && (kill - 23 * TICKRATE..kill).contains(&e.0.tick) && !gone(e))
        .map(|e| [e.float("x"), e.float("y"), e.float("z")]).collect();
    Ok((slots.map(track), smokes))
}

fn interp(x: f64, xs: &[f64], ys: &[f64]) -> f64 {
    let i = xs.partition_point(|v| *v < x);
    if i == 0 { return ys[0] }
    if i == xs.len() { return ys[ys.len() - 1] }
    let k = (x - xs[i - 1]) / (xs[i] - xs[i - 1]);
    ys[i - 1] + k * (ys[i] - ys[i - 1])
}

/// Moving average with a Hann window of `n`, the edges held.
fn smooth<const D: usize>(x: &[[f64; D]], n: usize) -> Vec<[f64; D]> {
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

fn angles(d: [f64; 3]) -> [f64; 2] {
    [-d[2].atan2(d[0].hypot(d[1])).to_degrees(), d[1].atan2(d[0]).to_degrees()]
}

fn lerp<const D: usize>(a: [f64; D], b: [f64; D], k: f64) -> [f64; D] {
    std::array::from_fn(|d| a[d] + (b[d] - a[d]) * k)
}

/// The camera of `job` (local ticks) from its start to my eyes, or None when the kill is through smoke or a wall, or
/// the clip begins too late for it.
pub fn path(demo_path: &Path, job: &Job) -> Option<Vec<Point>> {
    let k = job.kills.first()?;
    let (kill, start) = (k.tick, job.start);
    if k.thrusmoke || k.wallbang || start > kill - LEAVE - 16 {
        return None;
    }
    let ([(mt, m), (vt, v)], smokes) = tracks(demo_path, kill, [k.my_slot, k.victim_slot]).ok()?;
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
    let mut ang = smooth(&ang, 15);
    let last = ang[len - 1];
    for (j, a) in ang[len - 8..].iter_mut().enumerate() { *a = lerp(*a, [a[0] + mine[0] - last[0], a[1] + mine[1] - last[1]], 0.1 + 0.9 * j as f64 / 7.0) }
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
}

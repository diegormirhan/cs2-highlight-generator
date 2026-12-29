//! The "1x3" over the slow moment in which a clutch begins. Its styles move, darken and tear the picture of the game itself, so
//! `post` gives that stretch of the clip frame by frame, with the weapon's matte, and puts what `play` writes in its place.

use crate::card::SECONDS;
use crate::config::{err, Res};
use crate::post::{args, cancelled, command};
use std::io::{Read, Write};
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// Changes a frame of the game, `t` seconds after the title began.
pub type Effect = Box<dyn Fn(&mut Shot, f32) + Send + Sync>;

/// The styles, by their id in the settings, in the order they take turns. `ClutchTitle.tsx` has their names and previews.
const STYLES: [(&str, fn(&Stage) -> Res<Effect>); 11] = [
    ("storm", |s| make(s, Storm, VIOLET)), ("shatter", |s| make(s, Shatter, VIOLET)), ("wire", |s| make(s, Wire, VIOLET)), ("waves", waves), ("count", |s| make(s, Count, VIOLET)),
    ("slice", |s| make(s, Slice, VIOLET)), ("negative", |s| make(s, Negative, VIOLET)), ("street", street::make), ("echo", |s| make(s, Echo, VIOLET)), ("impact", |s| make(s, Impact, VIOLET)),
    ("plasma", |s| make(s, Plasma, ICE)),
];

mod street;
mod violet;
use violet::{make, Style::*};
pub use street::Scene;

pub fn uses_map(style: &str, nth: u32) -> bool { STYLES[turn(style, nth)].0 == "street" }

/// The style of the `nth` title ever made: the chosen one, or each at its turn.
pub fn effect(style: &str, nth: u32, stage: &Stage) -> Res<Effect> {
    match style {
        "plasma_violet" => make(stage, Plasma, VIOLET),
        "plasma_gold" => make(stage, Plasma, GOLD),
        _ => STYLES[turn(style, nth)].1(stage),
    }
}

fn turn(style: &str, nth: u32) -> usize {
    let style = match style { "plasma_violet" | "plasma_gold" => "plasma", _ => style };
    STYLES.iter().position(|s| s.0 == style).unwrap_or(nth as usize % STYLES.len())
}

/// What a title is drawn for. `dir`: for the fonts.
pub struct Stage<'a> { pub ffmpeg: &'a Path, pub dir: &'a Path, pub label: &'a str, pub w: usize, pub h: usize, pub scene: Option<&'a Scene> }

const CENTER: f32 = 0.47; // of the height: the middle of the capitals
// Keep the same silhouette and let the rim move and blur with the face.
// Sample the title before the weapon matte so the gun never gets an outline.
type Color = [f32; 3];
const IVORY: Color = [252., 250., 244.];
const ICE: Color = [21., 177., 255.];
const VIOLET: Color = [174., 83., 255.];
const GOLD: Color = [255., 145., 25.];

/// Coverage just inside the stroke, using eight samples of the moving glyph.
fn interior(w: usize, h: usize, i: usize, radius: usize, sample: impl Fn(usize) -> f32) -> f32 {
    if i % w < radius || i % w + radius >= w || i / w < radius || i / w + radius >= h { return 0. }
    let d = (radius * 7 + 5) / 10;
    let mut a = sample(i - radius).min(sample(i + radius));
    for j in [i - d*w, i + d*w] { a = a.min(sample(j - d)).min(sample(j + d)); }
    a.min(sample(i - radius*w)).min(sample(i + radius*w))
}

fn lettering(mask: &[f32], w: usize, h: usize, i: usize, radius: usize, rim: Color) -> Color {
    let core = part(interior(w, h, i, radius, |j| mask[j]) / mask[i].max(0.001));
    std::array::from_fn(|c| rim[c] + (IVORY[c] - rim[c]) * core)
}

const END: f32 = SECONDS as f32;

/// The styles measure in pixels of a picture of 1280 x 720. An upright one goes by its width.
fn unit(w: usize, h: usize) -> f32 { (h as f32 / 720.0).min(w as f32 / 810.0) }

fn part(x: f32) -> f32 { x.clamp(0.0, 1.0) }
fn soft(x: f32) -> f32 { let u = part(x); u * u * (3.0 - 2.0 * u) }
fn settle(x: f32) -> f32 { 1.0 - (1.0 - part(x)).powi(4) }
/// A blow at `at` that dies out.
fn hit(t: f32, at: f32, speed: f32) -> f32 { if t >= at { (-(t - at) * speed).exp() } else { 0.0 } }
/// How much of the title is gone, in its last `d` seconds.
fn leave(t: f32, d: f32) -> f32 { soft((t - (END - d)) / d) }

pub struct Shot {
    w: usize,
    h: usize,
    px: Vec<[f32; 3]>,
    clear: Vec<f32>, // 0 where the weapon is, which stays in front
}

impl Shot {
    /// From RGBA, whose alpha is `clear`.
    fn new(w: usize, h: usize, rgba: &[u8]) -> Self {
        let (px, clear) = rgba.chunks_exact(4).map(|p| ([p[0] as f32, p[1] as f32, p[2] as f32], p[3] as f32 / 255.0)).unzip();
        Self { w, h, px, clear }
    }

    fn write(&self, rgba: &mut [u8]) {
        for (to, p) in rgba.chunks_exact_mut(4).zip(&self.px) { for c in 0..3 { to[c] = p[c] as u8 } }
    }

    /// Darker and with less color.
    fn grade(&mut self, much: f32, dark: f32, gray: f32) {
        let (light, gray) = (1.0 - dark * much, gray * much);
        for p in &mut self.px {
            let g = (p[0] + p[1] + p[2]) / 3.0 * gray;
            *p = p.map(|v| (v * (1.0 - gray) + g) * light);
        }
    }

    /// Each pixel comes from the place `from` gives for it.
    fn warp(&mut self, from: impl Fn(f32, f32) -> (f32, f32)) {
        let (w, h) = (self.w, self.h);
        let old = std::mem::replace(&mut self.px, Vec::with_capacity(w * h));
        for y in 0..h { for x in 0..w {
            let (u, v) = from(x as f32, y as f32);
            let (u, v) = (u.clamp(0.0, w as f32 - 1.001), v.clamp(0.0, h as f32 - 1.001));
            let (i, a, b) = (v as usize * w + u as usize, u.fract(), v.fract());
            let (p, q, r, s) = (old[i], old[i + 1], old[i + w], old[i + w + 1]);
            self.px.push([0, 1, 2].map(|c| (p[c] * (1.0 - a) + q[c] * a) * (1.0 - b) + (r[c] * (1.0 - a) + s[c] * a) * b));
        } }
    }

    /// The camera takes the hit: a decaying knock, not noise. `turn`: how much it also rolls.
    fn shake(&mut self, t: f32, much: f32, turn: f32) {
        if much < 0.15 { return }
        let (k, a) = (unit(self.w, self.h), t * 60.0);
        let (dx, dy) = (much * k * (a * 1.9).sin(), much * k * (a * 2.3).cos());
        let (roll, zoom) = (turn * much * (a * 1.4).sin() / 900.0, 1.0 - much * 2.4 / self.h as f32 * k); // closer, so no edge is seen
        let (c, s) = (roll.cos() * zoom, roll.sin() * zoom);
        let (cx, cy) = (self.w as f32 / 2.0, self.h as f32 / 2.0);
        self.warp(|x, y| (c * (x - cx) - s * (y - cy) + cx + dx, s * (x - cx) + c * (y - cy) + cy + dy));
    }
}

/// Its capitals and the steps of its letters, in parts of the size: FFmpeg draws them but does not say them.
struct Font { name: &'static str, bytes: &'static [u8], cap: f32, steps: [f32; 11] } // steps: 0 to 9, x

const SERIF: Font = Font {
    name: "serif-1xn.ttf", bytes: include_bytes!("../fonts/dm-serif-italic.ttf"), cap: 0.641,
    steps: [0.538, 0.384, 0.509, 0.505, 0.538, 0.494, 0.535, 0.446, 0.490, 0.529, 0.565],
};
const HEAVY: Font = Font {
    name: "anton.ttf", bytes: include_bytes!("../fonts/anton.ttf"), cap: 0.86,
    steps: [0.4941, 0.3306, 0.4941, 0.4941, 0.4941, 0.4941, 0.4941, 0.4941, 0.4941, 0.4941, 0.4590],
};

/// A letter drawn twice as fine as the picture. x, y: of its corner, from the middle of the word, in its own pixels.
struct Plate { x: f32, y: f32, w: usize, h: usize, v: Vec<u8> }

impl Plate {
    /// Only the part of `all` in use, with a pixel of nothing around it.
    fn new(all: &[u8], w: usize, x: f32, y: f32) -> Self {
        let used = || (0..all.len()).filter(|i| all[*i] > 0);
        let (x0, x1) = (used().map(|i| i % w).min().unwrap_or(1).max(1) - 1, (used().map(|i| i % w).max().unwrap_or(1) + 2).min(w));
        let (y0, y1) = (used().next().unwrap_or(w).max(w) / w - 1, (used().next_back().unwrap_or(w) / w + 2).min(all.len() / w));
        Self { x: x + x0 as f32, y: y + y0 as f32, w: x1 - x0, h: y1 - y0, v: (y0..y1).flat_map(|y| &all[y * w + x0..y * w + x1]).copied().collect() }
    }
}

struct Word { w: usize, h: usize, fill: Vec<Plate>, line: Vec<Plate> }

impl Word {
    /// `size`, `gap` between the letters and `stroke` of the outline (0: none) are in pixels of 1280 x 720.
    fn new(s: &Stage, font: &Font, size: f32, stroke: f32, gap: f32) -> Res<Self> {
        let file = s.dir.join(font.name);
        std::fs::write(&file, font.bytes).map_err(err)?;
        let letters: Vec<(char, f32)> = s.label.chars().map(|c| (c, font.steps[c.to_digit(10).unwrap_or(10) as usize])).collect();
        let wide: f32 = letters.iter().map(|l| l.1 * size).sum::<f32>() + gap * (letters.len() - 1) as f32;
        let k = unit(s.w, s.h).min(0.9 * s.w as f32 / wide); // "1x10" in an upright video
        let (size, gap) = ((size * k * 2.0) as usize, gap * k * 2.0);
        let em = size as f32;
        let (w, h, floor) = ((em * 1.1) as usize, (em * 1.25) as usize, (em * 0.975) as usize);
        let border = if stroke > 0.0 { vec![0, ((stroke * k * 2.0).round() as usize).max(1)] } else { vec![0] };
        // a frame for each letter, and for each outline. In the middle of the box (from a whole pixel), as FFmpeg cuts what leans out of its left side
        let looks = letters.iter().flat_map(|l| border.iter().map(move |b| (l.0, b))).enumerate().map(|(n, (c, b))| format!(
            "drawtext=fontfile='{}':text={c}:fontcolor=white:fontsize={size}:x=0:boxw={w}:text_align=C:y={floor}:y_align=baseline:borderw={b}:bordercolor=white:enable='eq(n,{n})'",
            file.display().to_string().replace('\\', "/").replace(':', "\\:"))).collect::<Vec<_>>();
        let all = command(s.ffmpeg)
            .args(["-v", "error", "-f", "lavfi", "-i", &format!("color=black:s={w}x{h}"), "-vf", &format!("{},format=gray", looks.join(",")), "-frames:v", &looks.len().to_string(), "-f", "rawvideo", "-"])
            .output().map_err(err)?.stdout;
        if all.len() != w * h * looks.len() { return Err(tr!("FFmpeg did not draw the clutch text.", "O FFmpeg não desenhou o texto do clutch.").into()) }
        let (mut fill, mut line, mut frames) = (vec![], vec![], all.chunks_exact(w * h));
        let mut x = -letters.iter().map(|l| l.1 * em).sum::<f32>() / 2.0 - gap * (letters.len() - 1) as f32 / 2.0;
        for (_, step) in &letters {
            let (left, top) = (x - ((w as f32 - step * em) / 2.0).floor(), font.cap * em / 2.0 - floor as f32);
            let inside = frames.next().unwrap();
            fill.push(Plate::new(inside, w, left, top));
            if border.len() > 1 { line.push(Plate::new(&frames.next().unwrap().iter().zip(inside).map(|(a, b)| a.saturating_sub(*b)).collect::<Vec<_>>(), w, left, top)) }
            x += step * em + gap;
        }
        Ok(Self { w: s.w, h: s.h, fill, line })
    }

    /// How much the letters cover each pixel, `scale` times their size and `down` pixels under their place.
    fn cover(&self, scale: f32, down: f32) -> Vec<f32> {
        let mut out = vec![0.0; self.w * self.h];
        self.add(&mut out, &self.fill, scale, down, 1.0);
        out
    }

    /// Puts `plates` in `out`, where they cover more than what is there.
    fn add(&self, out: &mut [f32], plates: &[Plate], scale: f32, down: f32, much: f32) {
        let much = much / 255.0;
        let (step, cx, cy) = (2.0 / scale, self.w as f32 / 2.0 - 0.5, self.h as f32 * CENTER + down - 0.5);
        for p in plates {
            // from a pixel of the picture to one of the plate, and the pixels that fall inside it
            let at = |v: f32, c: f32, from: f32| (v - c) * step - from - 0.5;
            let range = |c: f32, from: f32, n: usize, most: usize| ((c + (from + 0.5) / step).ceil().max(0.0) as usize, ((c + (from + n as f32 - 0.5) / step).ceil().max(0.0) as usize).min(most));
            let ((x0, x1), (y0, y1)) = (range(cx, p.x, p.w, self.w), range(cy, p.y, p.h, self.h));
            for y in y0..y1 {
                let v = at(y as f32, cy, p.y).max(0.0);
                let (iy, b) = ((v as usize).min(p.h - 2), v.fract());
                let (top, low) = (&p.v[iy * p.w..(iy + 1) * p.w], &p.v[(iy + 1) * p.w..(iy + 2) * p.w]);
                for (x, o) in (x0..).zip(&mut out[y * self.w + x0.min(x1)..y * self.w + x1]) {
                    let u = at(x as f32, cx, p.x).max(0.0);
                    let (i, a) = ((u as usize).min(p.w - 2), u.fract());
                    let row = |r: &[u8]| r[i] as f32 * (1.0 - a) + r[i + 1] as f32 * a;
                    *o = o.max((row(top) * (1.0 - b) + row(low) * b) * much);
                }
            }
        }
    }

    /// The letters as they move while the shutter is open: `n` moments of it.
    fn smear(&self, t: f32, n: usize, scale: impl Fn(f32) -> f32) -> Vec<f32> {
        let mut out = self.cover(scale(t), 0.0);
        if n == 1 { return out }
        let mut one = vec![0.0; out.len()];
        for i in 1..n {
            one.fill(0.0);
            self.add(&mut one, &self.fill, scale(t - 0.015 * i as f32 / n as f32), 0.0, 1.0);
            for (o, a) in out.iter_mut().zip(&one) { *o += a }
        }
        for o in &mut out { *o /= n as f32 }
        out
    }
}

/// `m` moved sideways by a part of a pixel too.
fn aside(m: &[f32], w: usize, by: f32) -> Vec<f32> {
    let (whole, part) = (by.floor() as i32, by - by.floor());
    m.chunks_exact(w).flat_map(|row| {
        let get = move |x: i32| usize::try_from(x).ok().and_then(|x| row.get(x)).copied().unwrap_or(0.0);
        (0..w as i32).map(move |x| get(x - whole) * (1.0 - part) + get(x - whole - 1) * part)
    }).collect()
}

/// The serif lands and its outlines leave it as rings in water, three times.
fn waves(s: &Stage) -> Res<Effect> {
    const BEATS: [f32; 3] = [0.06, 0.48, 0.90];
    let (word, k) = (Word::new(s, &SERIF, 470.0, 3.0, 0.0)?, unit(s.w, s.h));
    Ok(Box::new(move |shot, t| {
        let (gone, since) = (leave(t, 0.28), BEATS.iter().rev().find(|b| t > **b).map(|b| t - b));
        let blow = since.map_or(0.0, |s| (-s * 10.0).exp());
        shot.grade(soft(t / 0.08) * (1.0 - gone), 0.24, 0.45);
        let land = |u: f32| 1.0 + 0.7 * (-u.max(0.0) * 16.0).exp() * (u.max(0.0) * 28.0).cos();
        let scale = if t < 0.4 { land(t) } else { 1.0 + 0.05 * blow } + 0.12 * gone;
        let letters = word.smear(t, if t < 0.201 { 6 } else { 1 }, |u| if u < 0.4 { land(u) } else { scale });
        let mut rings = vec![0.0f32; shot.px.len()];
        for beat in BEATS.into_iter().filter(|b| t > *b) { for ring in 0..3 {
            let a = t - beat - ring as f32 * 0.075;
            if !(-1e-4..0.62).contains(&a) { continue } // one of them begins right on a frame
            word.add(&mut rings, &word.line, scale * (1.0 + 1.15 * settle(a / 0.9)), 0.0, (1.0 - a / 0.62).powf(1.5));
        } }
        // A glint travels along the italic edge with each outgoing wave.
        let sweep = since.unwrap_or(-1.) * 3.1 - 0.18;
        let apart = 4. * k * blow;
        let radius = (3. * k).round().max(1.) as usize;
        let shift = (apart > 0.4).then(|| [aside(&letters, shot.w, -apart), aside(&letters, shot.w, apart)]);
        for (i, p) in shot.px.iter_mut().enumerate() {
            let gain = shot.clear[i] * (1. - gone);
            if gain == 0. { continue }
            let ring = rings[i];
            let a = letters[i];
            let [red, blue] = shift.as_ref().map_or([a, a], |m| [m[0][i], m[1][i]]);
            if ring + a + red + blue == 0. { continue }
            let x = (i % shot.w) as f32 / shot.w as f32;
            let y = (i / shot.w) as f32 / shot.h as f32;
            let glint = soft(1. - (x - 0.23 * (y - CENTER) - sweep).abs() / 0.16);
            let rim = [175. + 73. * glint, 79. + 131. * glint, 255.];
            let face = lettering(&letters, shot.w, shot.h, i, radius, rim);
            for (c, coverage) in [red, a, blue].into_iter().enumerate() {
                p[c] += (rim[c] + 55. * ring - p[c]) * ring * gain;
                p[c] += (face[c] - p[c]) * coverage * gain;
            }
        }
        shot.shake(t, if t < BEATS[1] { 12.0 } else { 5.0 } * blow, 0.0);
    }))
}

// Anton outlines in 1/2048 em, simplified to within two font units.
// Keep the counters separate: the current leaves the inside of a digit first.
fn wire_paths(c: char) -> &'static [&'static [(i16, i16)]] {
    match c {
        '0' => &[&[(506,-16), (452,-14), (401,-8), (353,2), (308,15), (267,33), (229,54), (193,80), (162,109), (133,142), (108,178), (87,218), (70,262), (57,308), (48,358), (42,412), (40,469), (40,1263), (47,1380), (56,1433), (69,1482), (85,1528), (105,1570), (128,1609), (156,1644), (186,1675), (221,1701), (259,1724), (301,1743), (347,1757), (396,1768), (449,1774), (506,1776), (563,1774), (616,1768), (666,1757), (712,1743), (754,1724), (792,1701), (826,1675), (857,1644), (884,1609), (907,1570), (927,1528), (943,1482), (956,1433), (965,1380), (970,1323), (972,469), (970,412), (964,358), (955,308), (942,262), (925,218), (904,178), (879,142), (851,109), (819,80), (784,54), (746,33), (704,15), (660,2), (612,-8), (560,-14)], &[(506,308), (525,310), (542,317), (564,336), (584,374), (592,406), (593,428), (592,1327), (585,1381), (575,1416), (563,1434), (554,1440), (520,1451), (492,1451), (468,1445), (449,1434), (442,1426), (432,1406), (427,1381), (419,1312), (419,417), (428,374), (449,336), (470,317), (496,309)]],
        '1' => &[&[(243,0), (243,1356), (200,1317), (144,1286), (83,1267), (25,1260), (25,1541), (80,1554), (124,1569), (169,1590), (212,1616), (252,1648), (288,1686), (317,1729), (333,1761), (616,1761), (616,0)]],
        '2' => &[&[(62,0), (63,116), (68,179), (85,266), (113,345), (149,420), (191,491), (273,602), (442,818), (489,884), (530,954), (565,1028), (593,1107), (609,1193), (615,1286), (608,1357), (596,1392), (585,1412), (568,1426), (547,1434), (520,1437), (499,1435), (482,1427), (466,1415), (454,1398), (444,1376), (438,1349), (432,1280), (432,1065), (62,1065), (58,1166), (60,1264), (74,1388), (89,1461), (109,1528), (122,1558), (153,1612), (193,1659), (240,1698), (295,1728), (362,1750), (438,1763), (525,1767), (578,1765), (628,1759), (676,1750), (720,1736), (761,1719), (799,1698), (834,1673), (866,1644), (894,1612), (919,1576), (940,1537), (957,1495), (970,1449), (979,1400), (985,1348), (986,1255), (977,1148), (956,1051), (925,965), (887,884), (841,810), (790,738), (575,464), (527,391), (495,332), (975,332), (975,0)]],
        '3' => &[&[(484,-20), (428,-18), (375,-12), (327,-3), (283,11), (242,28), (206,49), (173,74), (145,103), (120,136), (99,172), (80,213), (66,257), (54,306), (46,358), (39,474), (39,658), (400,658), (401,439), (410,380), (423,343), (437,325), (456,313), (481,307), (511,307), (536,313), (556,327), (570,346), (575,358), (585,407), (590,450), (592,574), (590,618), (584,659), (569,716), (553,749), (543,763), (516,784), (483,797), (463,800), (408,799), (408,1115), (470,1121), (505,1131), (547,1156), (568,1179), (583,1210), (588,1227), (595,1291), (590,1356), (583,1382), (574,1403), (561,1419), (547,1431), (529,1438), (509,1440), (472,1434), (446,1416), (429,1385), (419,1347), (414,1302), (414,1233), (50,1233), (50,1353), (55,1408), (64,1458), (76,1505), (92,1547), (112,1585), (135,1620), (161,1650), (191,1676), (225,1699), (263,1719), (304,1735), (349,1747), (398,1756), (451,1761), (507,1763), (612,1756), (704,1734), (781,1697), (844,1646), (894,1580), (929,1500), (950,1405), (957,1295), (952,1204), (943,1150), (930,1102), (912,1060), (887,1024), (855,995), (815,971), (792,962), (827,943), (857,921), (893,884), (919,840), (933,807), (943,771), (957,664), (961,530), (954,406), (945,349), (933,296), (918,247), (899,202), (876,161), (850,123), (821,89), (786,60), (747,36), (704,16), (656,0), (603,-11), (546,-18)]],
        '4' => &[&[(540,-1), (540,278), (18,278), (18,553), (351,1761), (899,1761), (899,572), (993,572), (993,278), (899,278), (899,-1)], &[(332,572), (540,572), (540,1459)]],
        '5' => &[&[(506,-25), (409,-19), (322,0), (243,32), (208,52), (174,76), (144,102), (118,132), (96,166), (78,203), (64,243), (54,287), (48,334), (46,646), (412,646), (412,472), (419,393), (430,355), (443,332), (461,315), (477,308), (506,304), (532,306), (553,314), (570,326), (581,342), (592,374), (599,441), (597,840), (592,882), (585,910), (574,935), (558,954), (536,966), (508,970), (485,968), (464,961), (447,950), (433,934), (422,913), (414,888), (408,825), (85,825), (85,1761), (924,1761), (924,1431), (419,1431), (419,1183), (459,1220), (501,1245), (538,1258), (579,1264), (651,1261), (703,1252), (749,1238), (808,1206), (841,1178), (870,1146), (895,1110), (915,1069), (940,1002), (952,952), (962,900), (971,817), (976,729), (977,629), (973,517), (964,414), (950,320), (936,263), (918,211), (896,163), (868,120), (836,83), (797,50), (754,24), (703,2), (645,-13), (544,-24)]],
        '6' => &[&[(529,-16), (442,-12), (403,-7), (331,8), (270,32), (242,46), (195,82), (173,102), (137,149), (122,176), (108,204), (87,267), (65,376), (55,503), (54,1025), (58,1197), (74,1382), (86,1447), (102,1505), (134,1583), (162,1628), (195,1666), (234,1700), (280,1727), (305,1738), (362,1757), (427,1769), (500,1775), (594,1774), (672,1761), (746,1738), (813,1703), (869,1658), (915,1603), (937,1560), (945,1536), (956,1486), (959,1459), (960,1241), (621,1241), (619,1332), (611,1396), (602,1423), (589,1445), (577,1456), (562,1463), (543,1467), (519,1466), (494,1462), (473,1454), (451,1434), (441,1416), (434,1395), (428,1341), (428,988), (459,1030), (491,1056), (529,1076), (574,1088), (625,1092), (694,1088), (754,1077), (806,1059), (829,1047), (868,1018), (902,982), (929,938), (950,887), (958,859), (971,797), (980,728), (986,652), (988,569), (985,484), (977,404), (964,330), (945,262), (920,199), (905,171), (869,120), (848,97), (802,57), (775,40), (716,13), (683,2), (611,-11), (571,-15)], &[(516,308), (555,315), (574,329), (581,338), (590,360), (595,389), (602,475), (601,671), (591,725), (582,745), (570,761), (556,772), (540,779), (521,781), (499,779), (480,773), (464,763), (451,750), (441,732), (434,711), (429,685), (428,438), (434,381), (440,359), (450,340), (462,326), (478,316), (495,310)]],
        '7' => &[&[(145,1), (162,181), (179,296), (214,461), (256,617), (302,765), (353,905), (437,1119), (567,1435), (70,1435), (70,1761), (958,1761), (957,1542), (949,1462), (938,1409), (914,1328), (882,1242), (745,906), (696,765), (653,625), (600,416), (574,277), (555,139), (543,1)]],
        '8' => &[&[(506,-19), (446,-17), (391,-10), (340,1), (294,16), (251,36), (214,61), (181,90), (152,123), (127,160), (106,201), (87,246), (72,294), (61,347), (48,462), (48,706), (58,790), (70,837), (97,898), (124,932), (156,962), (196,986), (142,1017), (113,1045), (81,1096), (60,1160), (52,1208), (48,1261), (49,1392), (54,1444), (64,1493), (76,1537), (93,1578), (113,1614), (137,1647), (164,1676), (196,1700), (230,1722), (268,1740), (309,1755), (401,1775), (452,1780), (562,1780), (662,1767), (707,1755), (748,1739), (786,1720), (820,1698), (850,1672), (877,1643), (900,1609), (919,1572), (936,1530), (948,1484), (957,1434), (962,1379), (964,1290), (960,1232), (947,1154), (934,1108), (915,1068), (889,1034), (856,1006), (815,984), (877,943), (908,911), (930,875), (938,856), (955,788), (962,735), (966,675), (964,462), (951,347), (940,294), (925,246), (906,201), (885,160), (860,123), (831,90), (798,61), (761,36), (718,16), (672,1), (621,-10), (566,-17)], &[(506,1134), (528,1137), (547,1144), (563,1158), (576,1176), (586,1200), (593,1228), (598,1263), (599,1302), (596,1343), (580,1408), (568,1430), (551,1446), (519,1457), (493,1457), (470,1451), (444,1430), (432,1408), (424,1383), (414,1330), (414,1263), (426,1200), (436,1176), (449,1158), (465,1144), (484,1137)], &[(506,329), (528,331), (548,339), (564,351), (578,368), (588,390), (596,416), (602,484), (602,664), (594,731), (580,770), (568,790), (541,809), (519,814), (493,814), (470,809), (443,790), (431,770), (422,745), (412,683), (411,484), (417,416), (424,390), (435,368), (448,351), (464,339), (484,331)]],
        '9' => &[&[(503,-16), (448,-14), (396,-6), (345,6), (296,22), (250,44), (209,71), (173,102), (141,138), (115,179), (105,201), (90,249), (86,274), (82,329), (82,519), (421,519), (422,450), (427,384), (437,346), (448,322), (459,309), (473,300), (499,293), (536,295), (569,306), (585,318), (596,334), (608,365), (613,390), (614,772), (583,730), (551,705), (526,690), (498,679), (452,670), (382,669), (318,676), (262,691), (237,701), (193,726), (157,759), (126,799), (102,847), (92,873), (77,931), (66,996), (56,1108), (54,1191), (57,1276), (65,1356), (87,1465), (109,1530), (122,1561), (154,1615), (173,1640), (216,1684), (240,1703), (295,1735), (326,1747), (394,1766), (431,1771), (513,1776), (600,1772), (640,1767), (711,1752), (773,1728), (800,1714), (848,1678), (869,1658), (905,1611), (920,1584), (934,1556), (955,1493), (977,1384), (987,1257), (988,735), (984,563), (968,378), (956,313), (940,255), (908,177), (880,132), (847,94), (808,60), (762,33), (737,22), (680,3), (615,-9), (542,-15)], &[(521,979), (543,981), (562,987), (578,997), (591,1010), (601,1028), (608,1049), (613,1075), (614,1322), (608,1379), (602,1401), (592,1420), (580,1434), (564,1444), (547,1450), (526,1452), (498,1449), (476,1439), (468,1431), (456,1412), (452,1400), (443,1340), (440,1285), (440,1123), (445,1060), (460,1015), (472,999), (486,988), (502,981)]],
        'x' => &[&[(8,0), (283,806), (33,1501), (398,1501), (527,1137), (654,1501), (920,1501), (662,759), (932,0), (573,0), (421,422), (279,0)]],
        _ => &[],
    }
}

/// How FFmpeg turns the frames into RGB and back: its usual way loses a whole step of brightness.
pub const EXACT: &str = "accurate_rnd+full_chroma_int+full_chroma_inp";

/// Puts `effect` over what FFmpeg gives with `input`: RGBA frames of w x h, with the matte in the alpha (0 is the weapon).
pub fn play(ffmpeg: &Path, input: &[String], effect: &Effect, (w, h): (usize, usize), fps: u32, out: &Path, cancel: &AtomicBool) -> Res<()> {
    let log = tempfile::NamedTempFile::new().map_err(err)?;
    let mut from = command(ffmpeg).args(["-v", "error"]).args(input).args(["-f", "rawvideo", "-"])
        .stdout(Stdio::piped()).stderr(log.reopen().map_err(err)?).spawn().map_err(err)?;
    let to = command(ffmpeg).args(args!["-v", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgb0", "-s", format!("{w}x{h}"), "-r", fps, "-i", "-",
        "-vf", format!("scale=out_color_matrix=bt709:out_range=tv:flags={EXACT},format=yuv420p"), "-c:v", "libx264", "-preset", "ultrafast", "-qp", 0, out.display()])
        .stdin(Stdio::piped()).stderr(log.reopen().map_err(err)?).spawn();
    let mut to = match to { Ok(p) => p, Err(e) => { let _ = from.kill(); let _ = from.wait(); return Err(err(e)) } };
    let done = (|| -> Res<()> {
        let (mut read, mut write) = (from.stdout.take().ok_or("stdout")?, to.stdin.take().ok_or("stdin")?);
        let n = (SECONDS * fps as f64).round() as usize;
        // a frame of 4K takes some 300 MB while it is worked on
        let workers = std::thread::available_parallelism().map_or(4, |n| n.get()).min(12).min(40_000_000 / (w * h)).max(1);
        for first in (0..n).step_by(workers) {
            if cancel.load(Relaxed) { return Err(cancelled().into()) }
            let mut frames = vec![vec![0u8; w * h * 4]; workers.min(n - first)];
            for f in &mut frames { read.read_exact(f).map_err(err)? }
            std::thread::scope(|scope| for (i, f) in (first..).zip(&mut frames) {
                scope.spawn(move || {
                    let mut shot = Shot::new(w, h, f);
                    effect(&mut shot, i as f32 / fps as f32);
                    shot.write(f);
                });
            });
            for f in &frames { write.write_all(f).map_err(err)? }
        }
        Ok(())
    })();
    let _ = from.kill(); // it has nothing else to give
    let _ = from.wait();
    if done.is_err() { let _ = to.kill(); }
    let saved = to.wait().map_err(err)?.success();
    if cancel.load(Relaxed) { return Err(cancelled().into()) }
    if done.is_err() || !saved {
        let why = std::fs::read_to_string(log.path()).unwrap_or_default() + &done.err().unwrap_or_default();
        return Err(t!("FFmpeg did not write the clutch text: {}", "O FFmpeg não gravou o texto do clutch: {}", why.trim()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn styles_take_turns_unless_one_is_chosen() {
        for old in ["auto", "behind", "rise", ""] { for i in 0..=STYLES.len() { assert_eq!(turn(old, i as u32), i % STYLES.len()) } }
        assert!((0..4).all(|n| STYLES[turn("impact", n)].0 == "impact"));
    }

    #[test]
    fn different_motion_for_each_violet_title() {
        let stage = Stage { ffmpeg: Path::new(""), dir: Path::new(""), label: "1x4", w: 320, h: 180, scene: None };
        let frame = [60, 60, 60, 255].repeat(stage.w * stage.h);
        let mut seen = std::collections::HashSet::new();
        for id in ["storm", "shatter", "wire", "count", "slice", "negative", "echo", "impact", "plasma_violet"] {
            let draw = effect(id, 0, &stage).unwrap();
            let mut sample = Vec::new();
            for time in [0.15, 0.35, 0.75, 1.4] {
                let mut shot = Shot::new(stage.w, stage.h, &frame);
                draw(&mut shot, time);
                sample.extend(shot.px.into_iter().map(|p| p[1] as u8));
            }
            assert!(seen.insert(sample), "duplicate animation: {id}");
        }
    }

    #[test]
    fn plasma_colors_survive_settings_and_render_different_hues() {
        use crate::config::Settings;
        let Ok(ffmpeg) = Settings::default().ffmpeg_path() else { return };
        let dir = tempfile::tempdir().unwrap();
        let stage = Stage { ffmpeg: &ffmpeg, dir: dir.path(), label: "1x4", w: 480, h: 270, scene: None };
        for (id, strongest, weakest) in [("plasma", 2, 0), ("plasma_violet", 2, 1), ("plasma_gold", 0, 2)] {
            let s = Settings { clutch_style: id.into(), ..Settings::default() };
            let saved: Settings = serde_json::from_value(serde_json::to_value(s).unwrap()).unwrap();
            assert_eq!(saved.clutch_style, id);
            assert!((0..STYLES.len()).all(|n| !uses_map(id, n as u32)));
            let draw = effect(&saved.clutch_style, 7, &stage).unwrap();
            let mut shot = Shot::new(stage.w, stage.h, &[0, 0, 0, 255].repeat(stage.w * stage.h));
            draw(&mut shot, 0.8);
            let face = shot.px.iter().filter(|p| p.iter().all(|v| *v > 230.)).count();
            let rim = shot.px.iter().filter(|p| p[strongest] - p[weakest] > 55.).count();
            assert!(face > stage.w * stage.h / 20 && rim > stage.w * stage.h / 100 && face > rim, "{id}: {face} {rim}");
        }
    }

    /// Every style, in every shape and with every number: the word fits, the weapon stays in front, and the picture is back at the end.
    #[test]
    fn the_word_fits_and_the_weapon_stays_in_front() {
        let Ok(ffmpeg) = crate::config::Settings::default().ffmpeg_path() else { return };
        let dir = tempfile::tempdir().unwrap();
        for (w, h) in [(640, 360), (270, 480)] { for label in ["1x1", "1x5", "1x10"] {
            let stage = Stage { ffmpeg: &ffmpeg, dir: dir.path(), label, w, h, scene: None };
            for (font, size) in [(&SERIF, 470.0), (&HEAVY, 560.0)] {
                let word = Word::new(&stage, font, size, 3.0, 0.0).unwrap();
                assert_eq!((word.fill.len(), word.line.len()), (label.len(), label.len()));
                let all = word.cover(1.0, 0.0);
                assert!(all.iter().sum::<f32>() > (w * h) as f32 * 0.03);
                assert!((0..h).all(|y| all[y * w] == 0.0 && all[y * w + w - 1] == 0.0) && all[..w].iter().all(|a| *a == 0.0), "{label} {w}x{h} is cut");
            }
            // the weapon is the left half
            let frame: Vec<u8> = (0..w * h).flat_map(|i| [48, 48, 48, if i % w < w / 2 { 0 } else { 255 }]).collect();
            for (id, make) in STYLES {
                let effect = make(&stage).unwrap();
                let bright = |t: f32| {
                    let mut shot = Shot::new(w, h, &frame);
                    effect(&mut shot, t);
                    [0, w / 2].map(|x| (0..w * h).filter(|i| i % w >= x && i % w < x + w / 2 - 8 && shot.px[*i].iter().any(|&v| v > 150.0)).count())
                };
                let [left, right] = bright(0.8);
                assert!(left == 0 && right > w * h / 100, "{id} {label} {w}x{h}: {left} {right}");
                assert!(bright(END - 0.001)[1] == 0, "{id} stays");
                // a white skin is still a weapon
                let white: Vec<u8> = frame.chunks_exact(4).flat_map(|p| if p[3] == 0 { [200, 200, 200, 0] } else { [48, 48, 48, 255] }).collect();
                let mut shot = Shot::new(w, h, &white);
                effect(&mut shot, 0.8);
                let over = (0..w * h).filter(|i| i % w < w / 2 - 8 && shot.px[*i].iter().any(|&v| v > 225.0)).count();
                assert_eq!(over, 0, "{id} {label} {w}x{h}: over a white weapon");
            }
        } }
    }
}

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
    ("storm", storm), ("shatter", shatter), ("wire", wire), ("waves", waves), ("count", count),
    ("slice", slice), ("negative", negative), ("street", street::make), ("echo", echo), ("impact", impact),
    ("plasma", |s| plasma(s, ICE)),
];

mod street;
pub use street::Scene;

pub fn uses_map(style: &str, nth: u32) -> bool { STYLES[turn(style, nth)].0 == "street" }

/// The style of the `nth` title ever made: the chosen one, or each at its turn.
pub fn effect(style: &str, nth: u32, stage: &Stage) -> Res<Effect> {
    match style {
        "plasma_violet" => plasma(stage, VIOLET),
        "plasma_gold" => plasma(stage, GOLD),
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
const ROSE: Color = [255., 66., 119.];
const MINT: Color = [12., 213., 171.];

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

    /// Paints what `cover` covers, behind the weapon.
    fn paint(&mut self, cover: &[f32], much: f32, rim: Color) {
        let radius = (6. * unit(self.w, self.h)).round().max(1.) as usize;
        for (i, p) in self.px.iter_mut().enumerate() {
            let a = cover[i] * self.clear[i] * much;
            if a <= 0.0 { continue }
            let color = lettering(cover, self.w, self.h, i, radius, rim);
            for c in 0..3 { p[c] += (color[c] - p[c]) * a }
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
        shot.paint(&rings, 0.85 * (1.0 - gone), MINT);
        let apart = since.map_or(0.0, |s| 9.0 * k * (-s * 15.0).exp()); // the colors, right after each beat
        if apart > 0.4 {
            for (c, by) in [(0, -apart), (1, 0.0), (2, apart)] {
                let shifted = aside(&letters, shot.w, by);
                let radius = (6. * k).round().max(1.) as usize;
                for (i, p) in shot.px.iter_mut().enumerate() {
                    if shifted[i] <= 0. { continue }
                    let v = lettering(&shifted, shot.w, shot.h, i, radius, MINT)[c];
                    p[c] += (v - p[c]) * shifted[i] * shot.clear[i] * (1.0 - gone);
                }
            }
        } else { shot.paint(&letters, 1.0 - gone, MINT) }
        shot.shake(t, if t < BEATS[1] { 12.0 } else { 5.0 } * blow, 0.0);
    }))
}

/// What tears the picture in each frame in black and white, of 60 a second: from which part of the height, how tall, how far.
const TEARS: [(i32, [(f32, f32, f32); 5]); 11] = [
    (3, [(0.8115, 21.0, 29.0), (0.0856, 16.0, -37.0), (0.1794, 6.0, -14.0), (0.2368, 13.0, 9.0), (0.1813, 14.0, -19.0)]),
    (4, [(0.7264, 25.0, 37.0), (0.9430, 5.0, -4.0), (0.8813, 17.0, -18.0), (0.5113, 12.0, 10.0), (0.9404, 21.0, 6.0)]),
    (5, [(0.6707, 15.0, 10.0), (0.8050, 10.0, 38.0), (0.0226, 5.0, -18.0), (0.8079, 12.0, 5.0), (0.4688, 12.0, -30.0)]),
    (8, [(0.7195, 11.0, 11.0), (0.3269, 21.0, 11.0), (0.2345, 23.0, -37.0), (0.9872, 12.0, 5.0), (0.1760, 13.0, -9.0)]),
    (9, [(0.4215, 17.0, 13.0), (0.8702, 21.0, 11.0), (0.9610, 19.0, 33.0), (0.2868, 24.0, 34.0), (0.1143, 22.0, 17.0)]),
    (13, [(0.8959, 21.0, 35.0), (0.8647, 9.0, -27.0), (0.8197, 5.0, 23.0), (0.8553, 24.0, 8.0), (0.0695, 17.0, 23.0)]),
    (14, [(0.1502, 19.0, -13.0), (0.8309, 22.0, -13.0), (0.6533, 18.0, -26.0), (0.3609, 16.0, -35.0), (0.0886, 20.0, -33.0)]),
    (37, [(0.1595, 5.0, 32.0), (0.7041, 19.0, -18.0), (0.6327, 11.0, 24.0), (0.6616, 13.0, 35.0), (0.2617, 25.0, -23.0)]),
    (38, [(0.2494, 19.0, -2.0), (0.4857, 17.0, -32.0), (0.3229, 24.0, -27.0), (0.2497, 4.0, 4.0), (0.3900, 22.0, 16.0)]),
    (62, [(0.4476, 21.0, -22.0), (0.6093, 10.0, -31.0), (0.5670, 19.0, 4.0), (0.7477, 24.0, -23.0), (0.8043, 15.0, 34.0)]),
    (63, [(0.4556, 8.0, 5.0), (0.5600, 15.0, -22.0), (0.9180, 8.0, 12.0), (0.9922, 7.0, -16.0), (0.9302, 12.0, -30.0)]),
];

/// Inside heavy letters the place is its own negative, and the whole picture turns black and white and tears with each beat.
fn negative(s: &Stage) -> Res<Effect> {
    const START: f32 = 0.05;
    let (word, k) = (Word::new(s, &HEAVY, 560.0, 0.0, 4.0)?, unit(s.w, s.h));
    Ok(Box::new(move |shot, t| {
        let gone = leave(t, 0.12);
        let tears = TEARS.iter().find(|x| x.0 == (t * 60.0).round() as i32);
        let hard: Vec<f32> = shot.px.iter().map(|p| (((p[0] + p[1] + p[2]) / 3.0 - 95.0) * 3.2 + 95.0).clamp(0.0, 255.0)).collect();
        if tears.is_none() { shot.grade(soft(t / 0.06) * (1.0 - gone), 0.20, 0.5) }
        if t < START { return }
        let blows = [hit(t, START, 9.0), hit(t, 0.62, 12.0), hit(t, 1.04, 12.0)];
        let letters = word.cover(1.0 + 0.10 * blows[0] + 0.05 * (blows[1] + blows[2]) + 0.03 * t, 10.0 * k);
        let radius = (6. * k).round().max(1.) as usize;
        for (i, (((p, hard), m), clear)) in shot.px.iter_mut().zip(hard).zip(&letters).zip(&shot.clear).enumerate() {
            let (a, inside) = (m * clear * (1.0 - gone), 255.0 - hard);
            let (out, inside) = if tears.is_some() { ([hard * 0.92; 3], inside) } else { (*p, 228.0 + 0.10 * inside) };
            if a <= 0. { *p = out; continue }
            let color = lettering(&letters, shot.w, shot.h, i, radius, ROSE);
            *p = std::array::from_fn(|c| out[c] + (inside * color[c] / 250. - out[c]) * a);
        }
        for (y, tall, by) in tears.iter().flat_map(|x| x.1) {
            let y = (y * shot.h as f32) as usize;
            for row in shot.px.chunks_exact_mut(shot.w).skip(y).take((tall * k) as usize) { row.rotate_right(((by * k) as i32).rem_euclid(shot.w as i32) as usize) }
        }
        shot.shake(t, 10.0 * blows[0] + 6.0 * (blows[1] + blows[2]), 0.0);
    }))
}

/// Heavy letters fall on the screen, and the blow travels through the air: it bends the place.
fn impact(s: &Stage) -> Res<Effect> {
    const LAND: f32 = 0.1001; // just after a frame: the blow is seen from the next one on
    const EXIT: f32 = 0.16;
    let (word, k) = (Word::new(s, &HEAVY, 430.0, 0.0, 10.0)?, unit(s.w, s.h));
    Ok(Box::new(move |shot, t| {
        let gone = leave(t, EXIT);
        shot.grade(soft(t / 0.08) * (1.0 - gone), 0.24, 0.45);
        let reach = (t - LAND) * 1500.0 * k;
        if t > LAND && reach < shot.w as f32 {
            let (cx, cy, much) = (shot.w as f32 / 2.0, shot.h as f32 * CENTER, 26.0 * k * hit(t, LAND, 2.6));
            shot.warp(|x, y| {
                let (dx, dy) = (x - cx, y - cy);
                let d = (dx * dx + dy * dy).sqrt() + 1.0;
                let e = (-((d - reach) / (46.0 * k)).powi(2)).exp() * much;
                (x - dx / d * e, y - dy / d * e)
            });
        }
        let away = 1.0 + 1.6 * part((t - (END - EXIT)) / EXIT).powi(3);
        let letters = word.smear(t, if t < LAND + 0.03 || gone > 0.0 { 10 } else { 3 }, |u| away * if u < LAND {
            1.0 + 2.6 * (1.0 - part(u / LAND)).powf(1.4)
        } else { 1.0 + 0.055 * (-(u - LAND) * 13.0).exp() * ((u - LAND) * 52.0).cos() + 0.02 * u });
        shot.paint(&letters, part(t / 0.03) * (1.0 - gone), GOLD);
        shot.shake(t, 17.0 * hit(t, LAND, 8.5), 1.0);
    }))
}

/// The opponent count grows on each beat. The last number flies in, leans
/// against the 1x, then the 1 swings back and knocks the group off screen.
fn count(s: &Stage) -> Res<Effect> {
    const LAND: f32 = 0.56;
    const PUSH: f32 = 0.94;
    const BACK: f32 = 1.20;
    const OUT: f32 = 1.46;
    const KNOCK: [(f32,f32,f32,f32);7] = [
        (-9.,5.,0.4,0.03),(13.,-6.,-0.7,0.045),(-17.,9.,1.,0.06),(-40.,12.,-1.7,0.12),
        (-20.,4.,-0.6,0.03),(-16.,-5.,0.6,0.025),(38.,-8.,1.6,0.07),
    ];
    // Accumulate a rotated exposure only inside the projected plate.
    fn expose(word: &Word, out: &mut [f32], x: f32, y: f32, scale: f32, roll: f32, weight: f32) {
        let (sn,c) = roll.sin_cos();
        let (cx,cy) = (word.w as f32 * 0.5 + x - 0.5, word.h as f32 * CENTER + y - 0.5);
        let step = 2.0 / scale;
        for p in &word.fill {
            let (a,b) = (p.w as f32 * 0.5,p.h as f32 * 0.5);
            let (u,v) = (p.x+a,p.y+b);
            let bounds = |mid:f32, reach:f32, end:usize| ((mid-reach/step).max(0.) as usize, ((mid+reach/step).ceil() as usize).min(end));
            let (x0,x1) = bounds(cx+(c*u-sn*v)/step,c.abs()*a+sn.abs()*b,word.w);
            let (y0,y1) = bounds(cy+(sn*u+c*v)/step,sn.abs()*a+c.abs()*b,word.h);
            for row in y0..y1 {
                let dy = (row as f32-cy)*step;
                for col in x0..x1 {
                    let dx = (col as f32-cx)*step;
                    let (u,v) = (c*dx+sn*dy-p.x-0.5,c*dy-sn*dx-p.y-0.5);
                    if u<0. || v<0. || u >= (p.w-1) as f32 || v >= (p.h-1) as f32 { continue }
                    let i = v as usize*p.w+u as usize;
                    let line = |j:usize| p.v[j] as f32*(1.-u.fract()) + p.v[j+1] as f32*u.fract();
                    out[row*word.w+col] += (line(i)*(1.-v.fract())+line(i+p.w)*v.fract()).floor()*weight;
                }
            }
        }
    }

    let total = s.label.strip_prefix("1x").and_then(|n| n.parse::<usize>().ok()).unwrap_or(1).clamp(1,10);
    let last = total-1;
    let k = unit(s.w,s.h);
    let fit = (s.w as f32*0.9 / (k*if total==10 {1100.} else {755.})).min(1.);
    let draw = |label:&str, size:f32| Word::new(&Stage{label,..*s},&SERIF,size*fit,0.,0.);
    let (one,ex) = (draw("1",340.)?,draw("x",340.)?);
    let mut digits = Vec::new();
    let mut beats = Vec::new();
    let mut rest = Vec::new();
    for n in 0..total {
        let phase = if last==0 {3.} else {3.*n as f32/last as f32};
        let j = (phase as usize).min(2);
        let interp = |a:[f32;4]| a[j]+(a[j+1]-a[j])*(phase-j as f32);
        let size = interp([340.,470.,630.,830.]);
        let label = (n+1).to_string();
        digits.push(draw(&label,size)?);
        let (a,b) = (340.*SERIF.steps[1],340.*SERIF.steps[10]);
        let width = label.bytes().map(|c|SERIF.steps[(c-b'0') as usize]).sum::<f32>()*size;
        let tuck = interp([0.,0.,0.012,0.022])*size;
        let left = -(a+b+width-tuck)/2.;
        rest.push(([left+a/2.,left+a+b/2.,left+a+b-tuck+width/2.].map(|x|x*fit*k),interp([-36.,-28.,-16.,0.])*fit*k));
        beats.push((if last==0 {0.05} else {interp([0.05,0.25,0.41,LAND])},KNOCK[phase.round() as usize]));
    }
    beats.extend([PUSH,BACK,OUT].into_iter().zip(KNOCK[4..].iter().copied()));
    Ok(Box::new(move |shot,t| {
        let (w,h) = (shot.w as f32,shot.h as f32);
        let dark = beats[..total].iter().enumerate().map(|(i,(at,_))| {
            let weight = if last==0 {1.} else if i==0 {0.5} else if total==4 && i==last {0.16} else if total==4 {0.17} else {0.5/last as f32};
            weight*part((t-at)/0.03)
        }).sum::<f32>()*(1.-soft((t-OUT)/0.16));
        shot.grade(dark,0.36,0.6);
        let end = t>=OUT-0.07;
        let samples = if end {36} else if beats.iter().any(|(at,_)| (-0.04..0.09).contains(&(t-at))) {26} else {6};
        let lo = beats[1..total].iter().map(|b|b.0).chain([OUT]).filter(|at|*at<=t).last().unwrap_or(-9.);
        let mut mask = vec![0f32;shot.px.len()];
        let mut layer = vec![0f32;mask.len()];
        for j in 0..4 {
            if j==2 && last>0 && (LAND-3.1/60.0..LAND).contains(&t) { continue }
            let fly = j==3;
            if fly && (last==0 || !(LAND-0.1..LAND).contains(&t)) { continue }
            let n = if fly {48} else {samples};
            let shutter = if fly {0.6} else if end {0.22} else {0.9};
            layer.fill(0.);
            for i in 0..n {
                let u = t-shutter*i as f32/(60*n) as f32;
                let weight = 1./(255*n) as f32;
                if fly {
                    let v = (LAND-u)/0.085;
                    if v>0. && v<1. { expose(&digits[last],&mut layer,rest[last].0[2]+w*0.8*v,-h*0.1*v,1.+1.9*v,0.35*v,weight) }
                    continue
                }
                let u = u.max(lo);
                if u<0.015 { continue }
                let m = beats[..total].partition_point(|b|b.0<=u).saturating_sub(1);
                let d = u-beats[m].0;
                let press = |v:f32| -k*(18.*settle((v-PUSH)/0.05)+10.*settle((v-BACK)/0.05));
                let swing = if u<OUT-0.07 {settle((u-BACK)/0.13)} else {1.-part((u-OUT+0.07)/0.07).powi(2)};
                let mut x = rest[m].0[j];
                let (mut r,mut scale) = (0.,1.);
                if j<2 {
                    if m>0 {
                        let q = d/0.035;
                        x += (rest[m-1].0[j]-x)*(-60.*d).exp()-k*if m==last {30.*q*(1.-q).exp()} else {26.*(-16.*d).exp()*(42.*d).sin()};
                    }
                    x += press(u-0.012)-[90.,12.][j]*k*swing;
                    r = -[0.139,0.044][j]*swing;
                } else {
                    x += press(u);
                    if m<last {scale += 0.75*(1.-d/0.045).max(0.).powf(1.5)}
                    else {r = -0.022*(settle((u-PUSH)/0.05)-soft((u-PUSH-0.05)/0.18))}
                }
                if m==0 {scale = 1.+1.1*(1.-(d+0.035)/0.06).max(0.).powf(1.5); x*=scale}
                let grow = 1.+0.05*part((u-LAND)/(OUT-LAND));
                let away = (u-OUT).max(0.)/0.17;
                x = x*grow+w*1.35*away.powf(1.25)*if j==2 {1.} else {0.92};
                r += away*if j==2 {0.9} else {0.12};
                scale *= grow;
                let y = if j==2 {rest[m].1} else {-36.*k*fit};
                expose([&one,&ex,&digits[m]][j],&mut layer,x,y*scale,scale,r,weight);
            }
            for (a,b) in mask.iter_mut().zip(&layer) { *a=a.max(*b) }
        }
        shot.paint(&mask,1.,ICE);
        let at = beats.iter().filter(|b|b.0<=t).last().map_or(-9.,|b|b.0);
        let n = if t-at<0.12 {8} else {1};
        let mut sum = vec![[0.;3];shot.px.len()];
        let mut frame = Shot{w:shot.w,h:shot.h,px:Vec::new(),clear:Vec::new()};
        for i in 0..n {
            let u = (t-0.8*i as f32/(60*n) as f32).max(at);
            let (mut x,mut y,mut roll,mut zoom) = (0.,0.,0.,0.);
            for &(start,(a,b,c,d)) in &beats {
                if start>u {break}
                let f = hit(u,start,11.)*((u-start)*38.).cos();
                x+=a*f*k; y+=b*f*k; roll+=c*f; zoom+=d*hit(u,start,13.);
            }
            frame.px.clone_from(&shot.px);
            if x.abs()+y.abs()>=0.1 || zoom>=0.001 {
                let r = roll.to_radians();
                let z = 1./(1.+zoom+2.2*(x.abs()/w).max(y.abs()/h)+r.abs()*0.9);
                let (c,s) = (r.cos()*z,r.sin()*z);
                frame.warp(|a,b| (c*(a-w/2.)-s*(b-h/2.)+w/2.-x,s*(a-w/2.)+c*(b-h/2.)+h/2.-y));
            }
            for (o,p) in sum.iter_mut().zip(&frame.px) { for c in 0..3 { o[c]+=p[c]/n as f32 } }
        }
        shot.px = sum;
    }))
}

/// The letters and the game are printed on the same sheet. Each cut slides
/// both halves, turns their edges apart and leaves black or live play below.
struct SliceLine {
    w: usize, h: usize, x: f32, y: f32, c: f32, n: f32, reach: f32,
}

impl SliceLine {
    fn new(w: usize, h: usize, angle: f32, dx: f32, dy: f32) -> Self {
        let (n, c) = angle.to_radians().sin_cos();
        let (x, y) = (w as f32 * 0.5 + dx, h as f32 * CENTER + dy);
        let reach = (w as f32 / c.abs()).min(h as f32 / n.abs()) * 0.5;
        Self { w, h, x, y, c, n, reach }
    }

    /// Inverse transform of each half. A small zoom keeps the outer edges off screen.
    fn draw(&self, out: &mut [[f32; 3]], halves: [&[[f32; 3]]; 2], live: Option<&[[f32; 3]]>,
            slide: f32, gap: f32, wedge: f32, head: Option<f32>, gain: f32) {
        let (w, h) = (self.w as f32, self.h as f32);
        let turn = if head.is_some() { 0.0 } else { 0.5 * gap * wedge / self.reach };
        let free = live.is_some() && head.is_none();
        let transforms = [-1.0, 1.0].map(|q| {
            let (ox, oy) = if head.is_some() { (0.0, 0.0) } else {
                (q * (slide * self.c - self.n * gap * 0.5), q * (slide * self.n + self.c * gap * 0.5))
            };
            let zoom = 1.0 + 2.0 * (ox.abs() / w).max(if free { 0.0 } else { oy.abs() / h }) + 1.4 * turn.abs() * w / h;
            let (s, c) = (q * turn).sin_cos();
            (ox, oy, c, s, zoom.recip())
        });
        for (i, dest) in out.iter_mut().enumerate() {
            let (x, y) = ((i % self.w) as f32 - self.x, (i / self.w) as f32 - self.y);
            let side = y * self.c - x * self.n;
            let along = x * self.c + y * self.n;
            let mut half = gap * 0.5 * (1.0 + wedge * along / self.reach);
            if let Some(p) = head { half *= part((p * 1.45 * w - (along + w * 0.62)) / (w * 0.30)) }
            let mut left = 1.0;
            for (j, amount) in [part(-side - half + 0.5), part(side - half + 0.5)].into_iter().enumerate() {
                if amount == 0.0 { continue }
                left -= amount;
                let (ox, oy, c, s, z) = transforms[j];
                let (a, b) = (x - ox, y - oy);
                let u = ((c * a + s * b + self.x - w * 0.5) * z + w * 0.5).clamp(0.0, w - 1.001);
                let v = ((c * b - s * a + self.y - h * 0.5) * z + h * 0.5).clamp(0.0, h - 1.001);
                let (p, fx, fy) = (v as usize * self.w + u as usize, u.fract(), v.fract());
                let src = halves[j];
                let (tl, tr, bl, br) = (src[p], src[p + 1], src[p + self.w], src[p + self.w + 1]);
                for ch in 0..3 {
                    let color = (tl[ch] * (1.0 - fx) + tr[ch] * fx) * (1.0 - fy) + (bl[ch] * (1.0 - fx) + br[ch] * fx) * fy;
                    dest[ch] += color * (amount * gain);
                }
            }
            if let Some(bg) = live { for ch in 0..3 { dest[ch] += bg[i][ch] * (left * gain) } }
        }
    }
}

/// The seven positions of a letter during the shutter, sliding along the first cut.
fn slice_ride(dark: &[[f32; 3]], clear: &[f32], mask: &[f32], line: &SliceLine, ride: f32, step: f32) -> Vec<[f32; 3]> {
    let mut blur = vec![0.0; dark.len()];
    for j in 0..7 {
        let d = ride + j as f32 * step / 7.0;
        let (dx, dy) = (-d * line.c, -d * line.n);
        let (fx, fy) = (dx - dx.floor(), dy - dy.floor());
        let (ix, iy) = (dx.floor() as i32, dy.floor() as i32);
        let (w, h) = (line.w as i32, line.h as i32);
        for y in (-iy).max(0)..(h - 1 - iy).min(h) {
            for x in (-ix).max(0)..(w - 1 - ix).min(w) {
                let p = ((y + iy) * w + (x + ix)) as usize;
                let a = mask[p] * (1.0 - fx) + mask[p + 1] * fx;
                let b = mask[p + line.w] * (1.0 - fx) + mask[p + line.w + 1] * fx;
                blur[(y * w + x) as usize] += a * (1.0 - fy) + b * fy;
            }
        }
    }
    let mut px = dark.to_vec();
    let radius = (6. * unit(line.w, line.h)).round().max(1.) as usize;
    for (i, ((p, a), m)) in px.iter_mut().zip(&blur).zip(clear).enumerate() {
        let alpha = a * m / 7.0;
        if alpha > 0.0 {
            let color = lettering(&blur, line.w, line.h, i, radius, ROSE);
            for ch in 0..3 { p[ch] += (color[ch] - p[ch]) * alpha }
        }
    }
    px
}

fn slice(s: &Stage) -> Res<Effect> {
    const CUT: f32 = 0.03;
    const SHUT: f32 = 0.39;
    const AGAIN: f32 = 0.77;
    const LAST: f32 = 1.22;
    const GONE: f32 = 1.58;
    const BLADE: f32 = 0.034;
    let (w, h, k) = (s.w, s.h, unit(s.w, s.h));
    let word = Word::new(s, &HEAVY, 470.0, 0.0, 8.0)?;
    let first = SliceLine::new(w, h, -17.0, 0.0, 0.0);
    let second = SliceLine::new(w, h, 63.0, 176.0 * k, 0.0);
    let last = SliceLine::new(w, h, 24.0, 0.0, 20.0 * k);
    let width = w as f32;
    let out6 = |x: f32| 1.0 - (1.0 - part(x)).powi(6);
    Ok(Box::new(move |shot, t| {
        if t >= GONE + 0.015 { return }
        let live = (t >= LAST).then(|| shot.px.clone());
        shot.grade(part((t - CUT + 0.02) / 0.03), 0.30, 0.55);
        if t < CUT { return }
        let push = 1.0 + 0.022 * part((t - SHUT) / (LAST - SHUT));
        let mask = word.cover(push, 0.0);
        let dark = (t < 0.18).then(|| shot.px.clone());
        shot.paint(&mask, 1.0, ROSE);
        let printed = &shot.px[..];
        let n = if t > LAST + 0.10 { 20 } else if (t > CUT && t < CUT + 0.15) || (SHUT..SHUT + 0.10).contains(&t)
            || (t > AGAIN && t < AGAIN + 0.12) || t > LAST { 10 } else { 1 };
        let gain = 1.0 / n as f32;
        let du = (if t < 0.15 { 0.6 } else { 0.9 }) * gain / 60.0;
        let mut out = vec![[0.0; 3]; w * h];
        let mut under = if t >= LAST { vec![[0.0; 3]; w * h] } else { Vec::new() };
        let add = |out: &mut [[f32; 3]], src: &[[f32; 3]]| {
            for (p, a) in out.iter_mut().zip(src) { for ch in 0..3 { p[ch] += a[ch] * gain } }
        };
        for i in 0..n {
            let u = (t - du * i as f32).max(0.0);
            if u < CUT {
                add(&mut out, dark.as_deref().unwrap());
            } else if u < CUT + BLADE {
                first.draw(&mut out, [dark.as_deref().unwrap(); 2], None, 0.0, 9.0 * k, 0.6, Some((u - CUT) / BLADE), gain);
            } else if u < SHUT + 0.27 {
                let a = u - CUT - BLADE;
                let ride = |x: f32| (1.0 - out6(x / 0.10)) * width * 0.9;
                let r = ride(a);
                let mut d = (26.0 * out6(a / 0.12) + 20.0 * (1.0 - (1.0 - part(a / (SHUT - CUT - BLADE))).powi(2))) * k;
                let mut gap = (9.0 + 3.0 * part(a / 0.33)) * k;
                if u > SHUT {
                    let close = 1.0 - part((u - SHUT) / 0.05).powi(3);
                    d *= close;
                    gap *= close;
                }
                if u >= SHUT + 0.05 {
                    let a = u - (SHUT + 0.05);
                    d = -24.0 * k * (-a * 17.0).exp() * (a * 62.0).sin();
                    gap = 0.0;
                }
                if r < 0.5 {
                    first.draw(&mut out, [printed; 2], None, d, gap, 0.6, None, gain);
                } else {
                    let far = ride(a - du) - r;
                    let moving = |q: f32| slice_ride(dark.as_deref().unwrap(), &shot.clear, &mask, &first, q * r, q * far);
                    first.draw(&mut out, [&moving(-1.0), &moving(1.0)], None, d, gap, 0.6, None, gain);
                }
            } else if u < AGAIN {
                add(&mut out, printed);
            } else if u < AGAIN + BLADE {
                second.draw(&mut out, [printed; 2], None, 0.0, 8.0 * k, -0.6, Some((u - AGAIN) / BLADE), gain);
            } else if u >= GONE {
                add(&mut out, live.as_deref().unwrap());
            } else {
                let a = u - AGAIN - BLADE;
                let x = (a / 0.4).powf(1.4);
                let d = -(26.0 * out6(a / 0.10) + 9.0 * x) * k;
                let gap = (8.0 + 6.0 * x) * k;
                if u < LAST {
                    second.draw(&mut out, [printed; 2], None, d, gap, -0.6, None, gain);
                    continue;
                }
                under.fill([0.0; 3]);
                second.draw(&mut under, [printed; 2], None, d, gap, -0.6, None, 1.0);
                let a = part((u - LAST - BLADE) / (GONE - LAST - BLADE));
                let blade = (u < LAST + BLADE).then_some((u - LAST) / BLADE);
                let d = 22.0 * settle(a * 4.0) * k + width * 0.32 * a.powf(2.2);
                // In portrait the last cut still has to clear the top and bottom.
                let gap = (14.0 + 34.0 * settle(a * 4.0)) * k + 1220.0 * a.powf(2.2) * (h as f32 / 720.0);
                last.draw(&mut out, [&under; 2], live.as_deref(), d, gap, 0.0, blade, gain);
            }
        }
        shot.px = out;
        if t < LAST {
            let knock = 8.0 * hit(t, CUT + 0.05, 12.0) + 15.0 * hit(t, SHUT + 0.05, 10.0) + 8.0 * hit(t, AGAIN + 0.05, 12.0);
            shot.shake(t, knock, 0.8);
        }
    }))
}

/// Light from four strikes. The type stands on a plane and casts a shadow on
/// the floor. Both are projected through the same gently panning camera.
struct StormType { face: Plate, shade: Plate, half: f32 }

impl StormType {
    fn new(s: &Stage) -> Res<Self> {
        // One high resolution print shared by the shots at all distances.
        let word = Word::new(s, &SERIF, 448.0, 9.6, 0.0)?;
        let em = 2.0 * (448.0 * unit(s.w, s.h)).floor();
        let advance = s.label.chars().map(|c| SERIF.steps[c.to_digit(10).unwrap_or(10) as usize]).sum::<f32>() * em;
        let left = word.fill.iter().map(|p| p.x + 1.0).fold(-advance * 0.5, f32::min) - 4.0;
        let right = word.fill.iter().map(|p| p.x + p.w as f32 - 1.0).fold(advance * 0.5, f32::max) + 4.0;
        let top = word.fill.iter().map(|p| p.y + 1.0).fold(f32::INFINITY, f32::min) - 4.0;
        let bottom = word.fill.iter().map(|p| p.y + p.h as f32 - 1.0).fold(f32::NEG_INFINITY, f32::max) + 4.0;
        let print = |shade| {
            let pad = if shade { (em * 12.0 / 560.0).round() } else { 0.0 };
            let w = (right - left + 2.0 * pad).round() as usize;
            let h = (bottom - top + 2.0 * pad).round() as usize;
            let mut v = vec![0u8; w*h];
            for p in word.fill.iter().chain(word.line.iter().filter(|_| shade)) {
                let x0 = (p.x - left + pad).round() as usize;
                let y0 = (p.y - top + pad).round() as usize;
                for y in 0..p.h.min(h.saturating_sub(y0)) {
                    for x in 0..p.w.min(w.saturating_sub(x0)) {
                        let a = &mut v[(y0+y)*w+x0+x];
                        *a = a.saturating_add(p.v[y*p.w+x]);
                    }
                }
            }
            Plate { w, h, v, x: 0.0, y: 0.0 }
        };
        let face = print(false);
        let half = (81.5 * face.w as f32 / face.h as f32).min(195.0);
        Ok(Self { face, shade: print(true), half })
    }

    fn draw(&self, out: &mut [f32], w: usize, t: f32, distance: f32, flat: Option<(f32,f32)>, weight: f32) {
        let h = out.len()/w;
        let tex = if flat.is_some() { &self.shade } else { &self.face };
        // Relative dolly and pan in eighths of a second. Independent of map and camera telemetry.
        let drift = [-19.2,-14.5,-9.3,-4.0,0.0,2.9,5.2,8.1,10.1,11.5,12.4,14.5,17.3,19.5,21.6];
        let yaw = [-0.53,-0.48,-0.37,-0.22,0.0,0.11,0.44,0.77,1.06,1.23,1.25,1.3,1.45,1.56,1.67];
        let a = t * 8.0;
        let i = (a as usize).min(drift.len()-2);
        let at = |v: &[f32]| v[i] + (v[i+1]-v[i]) * part(a - i as f32);
        let side = 37.0 - at(&drift);
        let (sy, cy) = at(&yaw).to_radians().sin_cos();
        let (sp, cp) = (0.68 + 0.05 * soft(t * 2.0) + 0.18 * soft((t-0.75)/0.85)).to_radians().sin_cos();
        let (cx, cy0) = (w as f32 / 2.0, h as f32 / 2.0);
        let fy = (h as f32 / 1.5).min(cx * 0.75);
        let (tx, ty) = (tex.w as f32 / (self.half * 2.0), tex.h as f32 / 163.0);
        for (y,row) in out.chunks_exact_mut(w).enumerate() {
            let v = (cy0 - y as f32 - 0.5) / fy;
            let z = v*cp - sp;
            let f = cp + v*sp;
            let (scale, along) = if let Some((_, slope)) = flat {
                if z >= 0.0 { continue }
                (-61.0 / z, slope)
            } else { (0.0, 0.0) };
            for (x,o) in row.iter_mut().enumerate() {
                let u = (x as f32 + 0.5 - cx) / cx;
                let forward = f*cy + u*sy;
                let right = u*cy - f*sy;
                let (across, rise) = if let Some((offset,_)) = flat {
                    let rise = (forward * scale - distance) / along;
                    (right * scale - side - rise * offset, rise)
                } else {
                    let depth = distance / forward;
                    (right * depth - side, z * depth + 61.0)
                };
                if rise <= 0.0 || rise >= 163.0 || across.abs() >= self.half { continue }
                let a = (across + self.half)*tx - 0.5;
                let b = (163.0 - rise)*ty - 0.5;
                let (ix,iy) = ((a as usize).min(tex.w-2), (b as usize).min(tex.h-2));
                let i = iy * tex.w + ix;
                let sample = |j: usize| tex.v[j] as f32 * (1.0 - a.fract()) + tex.v[j+1] as f32 * a.fract();
                *o += (sample(i) * (1.0 - b.fract()) + sample(i+tex.w)*b.fract()) * (weight / 255.0);
            }
        }
    }
}

fn storm_blur(a: &mut [f32], w: usize, radius: f32) {
    if radius < 0.25 { return }
    let r = (2.5*radius).round() as isize;
    let mut weights: Vec<f32> = (-r..=r).map(|i| (-0.5*(i as f32/radius).powi(2)).exp()).collect();
    let sum: f32 = weights.iter().sum();
    for x in &mut weights { *x /= sum }
    let mut tmp = vec![0.0; a.len()];
    let h = a.len()/w;
    for (i, v) in tmp.iter_mut().enumerate() {
        let x = i%w;
        for (n,k) in (-r..=r).zip(&weights) { *v += a[i-x+x.saturating_add_signed(n).min(w-1)] * k }
    }
    for (i, v) in a.iter_mut().enumerate() {
        let y = i/w;
        *v = 0.0;
        for (n,k) in (-r..=r).zip(&weights) { *v += tmp[i%w+y.saturating_add_signed(n).min(h-1)*w] * k }
    }
}

fn storm(s: &Stage) -> Res<Effect> {
    const STRIKES: [(f32,f32,f32,f32,f32,f32);4] = [
        (0.05,500.0,8.0,-0.45,-2.6,1.0), (0.2834,306.0,78.0,1.0,-0.8,0.6),
        (0.85,254.0,31.0,-1.15,-0.72,0.35), (1.4334,236.0,0.0,-0.5,-0.7,0.35),
    ];
    const LIGHT: [f32;13] = [1.0,1.0,0.76,0.72,0.50,0.46,0.42,0.27,0.23,0.20,0.11,0.08,0.04];
    let (word, w, h, k) = (StormType::new(s)?, s.w, s.h, unit(s.w, s.h));
    Ok(Box::new(move |shot,t| {
        let frame = (t*60.0*2.0).round()*0.5; // keep half frames at 120 fps, avoid a late flash at 1.05 s
        let dark = soft((t+0.017)/0.05);
        let night = |p: [f32;3], l: f32| p.map(|v| v*(1.0-dark)+(v*0.3+l*0.7)*(0.38+0.16*l/255.0)*dark);
        let mean = |p: [f32;3]| (p[0]+p[1]+p[2])/3.0;
        let Some(n) = STRIKES.iter().rposition(|s| frame >= (s.0*60.0).round()) else {
            for p in &mut shot.px { *p = night(*p,mean(*p)) }
            return
        };
        let (at,d,speed,dx,dy,burn) = STRIKES[n];
        let age = frame-(at*60.0).round();
        let day = soft((frame-87.0)/9.0);
        let light = LIGHT.get(age as usize).copied().unwrap_or(0.0);
        let dist = |u: f32| d-(u-at)*speed + if n==0 { (306.0-d)*part((u-0.2084)/0.075).powi(3) } else { 0.0 };
        let pull = if n == 3 { 1.0-soft((frame-87.0)/5.0) } else { 1.0 };
        if light > 0.0 || n == 3 && day < 1.0 {
            let mut shadow = vec![0.0; w*h];
            if pull > 0.01 {
                word.draw(&mut shadow,w,t,dist(t),Some((dx*pull,dy*pull)),1.0);
                storm_blur(&mut shadow,w,0.8*k);
            }
            let mut sky = vec![0.0; w*h];
            for (i,p) in shot.px.iter().enumerate().take((h as f32*0.43) as usize*w) {
                sky[i] = part((p[2]-p[0]-6.0)/22.0)*part((0.42-(i/w) as f32/h as f32)/0.1);
            }
            storm_blur(&mut sky,w,1.5*k);
            let r = (k.round() as usize).max(1);
            for (i,p) in shot.px.iter_mut().enumerate() {
                let (x,y) = (i%w,i/w);
                let lum = mean(*p);
                let mut shade = 1.0;
                if shadow[i] > 0.0 {
                    let hud = if x*100 > w*86 && y*100 > h*68 || y*100 > h*92 { part((p[0].max(p[1]).max(p[2])-125.0)/35.0) } else { 0.0 };
                    let mut clear = shot.clear[i];
                    if clear < 1.0 {
                        for b in y.saturating_sub(r)..=(y+r).min(h-1) {
                            for a in x.saturating_sub(r)..=(x+r).min(w-1) { clear=clear.max(shot.clear[b*w+a]) }
                        }
                    }
                    shade -= 0.62 * shadow[i] * clear * (1.0-hud);
                }
                let power = (lum/255.0).powf(1.6) * (if n==0 { 2.9 } else { 1.75 } + 5.0*burn*sky[i]) + 0.1*sky[i]*burn;
                let lit = 255.0*(1.0-(-power).exp()) * if n==0 { 0.45+0.55*shot.clear[i] } else { 1.0 };
                let base = if n == 3 { p.map(|v| v*shade) } else { night(*p,lum) };
                let flash = if n == 3 { 1.0-day } else { light };
                for c in 0..3 {
                    let bright = (lit*(0.6+0.4*p[c]/(lum+1.0))).min(255.0)*shade;
                    p[c] = base[c]*(1.0-flash)+bright*flash;
                }
            }
        } else if n < 3 {
            for p in &mut shot.px { *p = night(*p,mean(*p)) }
        }
        if n == 3 { shot.shake(t,9.0*hit(t,at,12.0),0.0); return }
        let samples = if n == 0 && t > 0.1934 { 10 } else { 1 };
        let mut face = vec![0.0; w*h];
        for i in 0..samples {
            let u = t-0.015*i as f32/samples as f32;
            word.draw(&mut face,w,u,dist(u),None,1.0/samples as f32);
        }
        if n == 0 {
            for ((p, m), clear) in shot.px.iter_mut().zip(face).zip(&shot.clear) {
                for v in p { *v += (4. - *v) * m * clear }
            }
        } else { shot.paint(&face, 1.0, ICE); }
        shot.shake(t,[7.0,18.0,10.0][n]*hit(t,at,9.0),0.8);
    }))
}

/// The three letters break along the same five rays as the image. Each piece
/// has its own center of rotation. At rest their antialiased edges add to one.
fn shatter(s: &Stage) -> Res<Effect> {
    const RAYS: [f32; 5] = [-166.0, -37.0, 8.0, 41.0, 160.0];
    const B1: f32 = 0.46;
    const B2: f32 = 0.86;
    const SHUT: f32 = 1.20;
    const THROW: f32 = 1.348;
    const TWIST: [[f32; 3]; 8] = [
        [-0.801931, -1.1, -0.248362], [0.420445, 1.1, 0.109706],
        [-0.552647, -0.784780, 0.748746], [1.1, 0.272769, -1.1],
        [-0.958265, 1.1, 0.202882], [-1.1, -0.083696, -1.1],
        [-0.629288, -0.488006, -0.713313], [0.553378, -0.063086, -0.589431],
    ];
    struct Slab {
        p: Plate, center: [f32; 2], far: [f32; 2], away: [f32; 2],
        land: f32, wide: f32, spin: [f32; 3], layer: f32,
    }
    let (w, h, k) = (s.w, s.h, unit(s.w, s.h));
    let (cx, cy, d) = (w as f32 * 0.5, h as f32 * CENTER, 1000.0 * k);
    let (px, py) = (2.0 * k, 6.0 * k);
    let rays = RAYS.map(|a| a.to_radians().sin_cos());
    let mid = [0, 1, 2, 3, 4].map(|j| {
        let a = (RAYS[j] + RAYS[(j + 1) % 5] + if j == 4 { 360.0 } else { 0.0 }) * 0.5;
        let (y, x) = a.to_radians().sin_cos();
        [x, y]
    });
    let word = Word::new(s, &HEAVY, 470.0, 0.0, 10.0)?;
    let mut slabs = Vec::new();
    for (i, glyph) in word.fill.iter().enumerate() {
        // Include all five sectors even on narrow digits and on the second digit of 1x10.
        let (groups, land, wide): (&[&[usize]], f32, f32) = match i {
            0 => (&[&[0, 1], &[4], &[3, 2]], 0.085, 0.5),
            1 => (&[&[0, 1], &[3, 2, 4]], 0.11, 0.65),
            _ => (&[&[0, 4], &[1], &[2, 3]], 0.135, 1.15),
        };
        let (ox, oy) = (glyph.x.round(), (glyph.y + cy * 2.0).round() - cy * 2.0);
        let mut masks = vec![vec![0u8; glyph.v.len()]; groups.len()];
        for (n, &alpha) in glyph.v.iter().enumerate().filter(|(_, v)| **v > 0) {
            let (x, y) = (ox + (n % glyph.w) as f32 - 2.0 * px, oy + (n / glyph.w) as f32 - 2.0 * py);
            let edge = rays.map(|(sin, cos)| y * cos - x * sin);
            for (mask, group) in masks.iter_mut().zip(groups) {
                let amount: f32 = group.iter().map(|&j| part(edge[j] + 0.5) * part(0.5 - edge[(j + 1) % 5])).sum();
                mask[n] = (alpha as f32 * part(amount)) as u8;
            }
        }
        for (mask, group) in masks.into_iter().zip(groups) {
            let (mut x0, mut y0, mut x1, mut y1) = (glyph.w, glyph.h, 0, 0);
            for (n, _) in mask.iter().enumerate().filter(|(_, v)| **v > 5) {
                let (x, y) = (n % glyph.w, n / glyph.w);
                x0 = x0.min(x); y0 = y0.min(y); x1 = x1.max(x + 1); y1 = y1.max(y + 1);
            }
            if x0 >= x1 || y0 >= y1 { continue }
            let (pw, ph) = (x1 - x0 + 4, y1 - y0 + 4);
            let mut v = vec![0; pw * ph];
            for row in y0..y1 {
                let dest = (row - y0 + 2) * pw + 2;
                v[dest..dest + x1 - x0].copy_from_slice(&mask[row * glyph.w + x0..row * glyph.w + x1]);
            }
            let p = Plate { w: pw, h: ph, x: ox + x0 as f32 - 2.0, y: oy + y0 as f32 - 2.0, v };
            let center = [p.x * 0.5 + pw as f32 * 0.25, p.y * 0.5 + ph as f32 * 0.25];
            let far = [center[0] - px, center[1] - py];
            let norm = |[x,y]: [f32; 2]| { let r = x.hypot(y).max(0.00001); [x / r, y / r] };
            let f = norm(far);
            let away = norm([0, 1].map(|j| mid[group[0]][j] + f[j]));
            let n = slabs.len();
            slabs.push(Slab { p, center, far, away, land, wide, spin: TWIST[n % 8], layer: (n % 3) as f32 });
        }
    }
    // Project the plate into the frame and invert its homography for sampling.
    let draw = move |slab: &Slab, t: f32, output: &mut [f32]| {
        let ring = |u: f32| if u > 0.0 { -60.0 * k * (-24.0 * u).exp() * (70.0 * u).sin() } else { 0.0 };
        let mut z = ring(t - 0.085) + ring(t - 0.135) + 90.0 * k * (t - 0.085).max(0.0);
        let (mut offset, mut rot) = ([0.0; 2], [0.0; 3]);
        if t < slab.land {
            let v = (1.0 - part(t / slab.land)).powf(1.25);
            z += d * 0.80 * v;
            offset = [0, 1].map(|j| (slab.far[j] * 1.1 + slab.away[j] * 150.0 * k) * v);
            rot = [0, 1, 2].map(|j| slab.spin[j] * [0.9, 0.9, 0.7][j] * v);
        } else {
            let shut = 1.0 - part((t - SHUT) / 0.06).powi(3);
            for (at, gap, tilt, slow) in [(B1, 9.0, 0.016, 6.0), (B2, 11.0, 0.02, 11.0)] {
                let u = t - at;
                if u < 0.0 { continue }
                let e = (1.0 - (1.0 - part(u / 0.09)).powi(6)) * (1.0 + 0.5 * (-20.0 * u).exp() * (60.0 * u).sin());
                let c = part(u / 0.38);
                for j in 0..2 { offset[j] += slab.away[j] * slab.wide * k * (gap * e + slow * c) * shut }
                for j in 0..3 { rot[j] += slab.spin[j] * (tilt * e + 0.022 * c) * shut }
                z += (22.0 * e + 20.0 * c) * k * slab.spin[0] * shut;
            }
            if t >= THROW {
                let u = part((t - THROW) / 0.30);
                let v = 0.22 * settle(u * 4.0) + 0.78 * u;
                z += d * (0.84 + 0.03 * slab.layer) * v;
                for j in 0..2 { offset[j] += (slab.far[j] * 0.45 + slab.away[j] * 150.0 * k) * v }
                for j in 0..3 { rot[j] += slab.spin[j] * [1.0, 1.0, 0.9][j] * v }
            }
        }
        let [(sa, ca), (sb, cb), (sc, cc)] = rot.map(f32::sin_cos);
        let p = &slab.p;
        let (hw, hh) = (p.w as f32 * 0.5, p.h as f32 * 0.5);
        let a = [cc * cb * 0.5, sc * cb * 0.5, sb * 0.5 / d];
        let b = [(cc * sb * sa - sc * ca) * 0.5, (sc * sb * sa + cc * ca) * 0.5, -cb * sa * 0.5 / d];
        let c = [slab.center[0] + offset[0], slab.center[1] + offset[1], 1.0 - z / d];
        let (mut x0, mut x1, mut y0, mut y1) = (w as f32, 0.0_f32, h as f32, 0.0_f32);
        for (x, y) in [(-hw,-hh), (hw,-hh), (hw,hh), (-hw,hh)] {
            let q = [0, 1, 2].map(|j| a[j]*x + b[j]*y + c[j]);
            if q[2] < 0.09 { return }
            let (u, v) = (q[0]/q[2] + cx, q[1]/q[2] + cy);
            x0 = x0.min(u); x1 = x1.max(u); y0 = y0.min(v); y1 = y1.max(v);
        }
        let cross = |m: [f32; 3], n: [f32; 3]| [m[1]*n[2]-m[2]*n[1], m[2]*n[0]-m[0]*n[2], m[0]*n[1]-m[1]*n[0]];
        let (u, v, q) = (cross(b, c), cross(c, a), cross(a, b));
        for y in y0 as usize..(y1.ceil() as usize).min(h) {
            let dy = y as f32 + 0.5 - cy;
            for x in x0 as usize..(x1.ceil() as usize).min(w) {
                let dx = x as f32 + 0.5 - cx;
                let dot = |r: [f32; 3]| r[0]*dx + r[1]*dy + r[2];
                let inv = 1.0 / dot(q);
                let (fx, fy) = (dot(u)*inv + hw - 0.5, dot(v)*inv + hh - 0.5);
                if fx < 0.0 || fy < 0.0 || fx >= p.w as f32 - 1.0 || fy >= p.h as f32 - 1.0 { continue }
                let i = fy as usize * p.w + fx as usize;
                let sample = |n: usize| p.v[n] as f32 * (1.0 - fx.fract()) + p.v[n + 1] as f32 * fx.fract();
                output[y*w+x] += (sample(i) * (1.0 - fy.fract()) + sample(i + p.w) * fy.fract()).floor() / 255.0;
            }
        }
    };
    // The two wedges over the weapon stay put. Four samples only on the cracks.
    let mut sectors = Vec::with_capacity(w*h);
    for y in 0..h { for x in 0..w {
        let (u,v) = (x as f32 - cx - px, y as f32 - cy - py);
        let edge = rays.map(|(sin,cos)| cos*v - sin*u);
        let which = |e: [f32;5]| (0..5).find(|&j| e[j] > 0.0 && e[(j+1)%5] <= 0.0).unwrap_or(4) as u8;
        let area = if edge.iter().any(|e| e.abs() < 0.36) {
            [(-0.25,-0.25),(0.25,-0.25),(-0.25,0.25),(0.25,0.25)].map(|(ax,ay)| which([0,1,2,3,4].map(|j| edge[j] + ax*rays[j].1 - ay*rays[j].0)))
        } else { [which(edge);4] };
        sectors.push(area);
    } }
    Ok(Box::new(move |shot, t| {
        let amp = k * (22.0 * hit(t, B1, 6.0) + 38.0 * hit(t, B2, 6.0));
        shot.grade(part(t / 0.05) * (1.0 - soft((t - THROW) / 0.2)), 0.28, 0.5);
        if amp > 0.3 && t < THROW + 0.1 {
            let shift = [0,1,2,3,4].map(|j| mid[j].map(|f| f * amp * [0.8,1.0,0.8,0.0,0.0][j]));
            let (px, mask) = (shot.px.clone(), shot.clear.clone());
            for (i, area) in sectors.iter().enumerate() {
                let count = if area == &[area[0]; 4] { 1 } else { 4 };
                if count == 1 && area[0] >= 3 { continue }
                let mut result = [0.0; 4];
                for &j in &area[..count] {
                    let [dx,dy] = shift[j as usize];
                    let x = ((i % w) as f32 - dx).clamp(0.0, w as f32 - 1.001);
                    let y = ((i / w) as f32 - dy).clamp(0.0, h as f32 - 1.001);
                    let (a,b,n) = (x.fract(),y.fract(),y as usize*w+x as usize);
                    for c in 0..4 {
                        let at = |n: usize| if c == 3 { mask[n] } else { px[n][c] };
                        let row = |n: usize| at(n)*(1.0-a) + at(n+1)*a;
                        result[c] += (row(n)*(1.0-b) + row(n+w)*b) / count as f32;
                    }
                }
                shot.px[i] = [result[0],result[1],result[2]];
                shot.clear[i] = result[3];
            }
        }
        let samples = if t < 0.16 || t > THROW { 40 } else if (B1..B1+0.06).contains(&t) || (B2..B2+0.06).contains(&t) || (SHUT < t && t < SHUT+0.09) { 8 } else { 1 };
        let mut cover = vec![0.0; w*h];
        let mut frame = vec![0.0; w*h];
        for i in 0..samples {
            for slab in &slabs { draw(slab, t - 0.015 * i as f32 / samples as f32, &mut frame) }
            for (m,f) in cover.iter_mut().zip(&mut frame) { *m += f.min(1.0) / samples as f32; *f = 0.0 }
        }
        if t >= THROW + 0.02 { shot.clear.fill(1.0) }
        shot.paint(&cover, 1.0, GOLD);
        let knock = 7.0*hit(t,0.085,14.0) + 14.0*hit(t,0.135,10.0) + 9.0*hit(t,B1,10.0) + 16.0*hit(t,B2,9.0)
            + 6.0*hit(t,SHUT+0.06,14.0) + 12.0*hit(t,THROW,9.0);
        shot.shake(t, knock * (1.0 - soft((t - END + 0.08) / 0.07)), 1.0);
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

/// A wire bends around each letter. Lengths are measured on the picture.
struct WireEdge { x: f32, y: f32, dx: f32, dy: f32, start: f32, len: f32 }
struct WireLetter { ink: Word, center: f32, edges: Vec<WireEdge>, length: f32, hole: f32, perimeter: f32 }

impl WireLetter {
    fn point(&self, at: f32) -> (f32, f32, f32, f32) {
        let pos = at * self.length;
        let e = &self.edges[self.edges.partition_point(|e| e.start <= pos).saturating_sub(1)];
        (e.x + e.dx * (pos - e.start), e.y + e.dy * (pos - e.start), e.dx, e.dy)
    }

    fn draw(&self, mask: &mut [f32], k: f32, shift: f32, tail: f32, head: f32, exit: bool) {
        let w = self.ink.w;
        let r = 3.0 * k + 1.0;
        for e in &self.edges {
            let x0 = e.x + shift;
            let x1 = x0 + e.dx * e.len;
            let y1 = e.y + e.dy * e.len;
            let begin = if exit { (e.start - self.hole).rem_euclid(self.length) } else { e.start };
            if begin > head * self.length || begin + e.len < tail * self.length { continue }
            for y in (e.y.min(y1) - r) as usize..((e.y.max(y1) + r) as usize).min(self.ink.h) {
                for x in (x0.min(x1) - r) as usize..((x0.max(x1) + r) as usize).min(w) {
                    let (a, b) = (x as f32 + 0.25 - x0, y as f32 + 0.25 - e.y);
                    let u = (a * e.dx + b * e.dy).clamp(0.0, e.len);
                    let pos = begin + u;
                    let on = part(head * self.length - pos + 0.5) * part(pos - tail * self.length + 0.5);
                    if on <= 0.0 { continue }
                    let d = ((a - e.dx * u).powi(2) + (b - e.dy * u).powi(2)).sqrt();
                    let tip = if head < 1.0 { part((pos / self.length - tail) / (head - tail)).powi(8) } else { 0.0 };
                    let m = &mut mask[y * w + x];
                    *m = m.max(on * part((1.7 + 1.3 * tip) * k - d + 0.5));
                }
            }
        }
    }
}

fn wire_letters(s: &Stage) -> Res<Vec<WireLetter>> {
    let word = Word::new(s, &HEAVY, 430.0, 0.0, 16.0)?;
    let (w, h, k) = (s.w, s.h, unit(s.w, s.h));
    let step = |c: char| HEAVY.steps[c.to_digit(10).unwrap_or(10) as usize];
    let wide = s.label.chars().map(step).sum::<f32>() * 430.0 + 16.0 * (word.fill.len() - 1) as f32;
    let unit = k.min(0.9 * w as f32 / wide);
    let size = (430.0 * unit * 2.0).floor() / 2.0;
    let mut left = -0.5 * (size * s.label.chars().map(step).sum::<f32>() + 16.0 * unit * (word.fill.len() - 1) as f32);
    let mut letters = Vec::new();
    for (i, (c, mut p)) in s.label.chars().zip(word.fill).enumerate() {
        let (mut length, mut hole, mut perimeter, mut edges) = (0.0, 0.0, 0.0, vec![]);
        for (j, path) in wire_paths(c).iter().enumerate() {
            let first = if j > 0 { 0 } else {
                (0..path.len()).min_by_key(|n| path[*n].0 + if i == 0 { path[*n].1 } else { -path[*n].1 }).unwrap()
            };
            hole = length;
            for n in first..first + path.len() {
                let (x, y) = path[n % path.len()];
                let (a, b) = path[(n + 1) % path.len()];
                let (dx, dy) = ((a - x) as f32 * size / 2048.0, (y - b) as f32 * size / 2048.0);
                let len = dx.hypot(dy);
                if len < 0.0001 { continue }
                edges.push(WireEdge {
                    x: w as f32 * 0.5 + left + x as f32 * size / 2048.0,
                    y: h as f32 * CENTER + size * (HEAVY.cap / 2.0 - y as f32 / 2048.0),
                    dx: dx / len, dy: dy / len, start: length, len,
                });
                length += len;
            }
            if j == 0 { perimeter = length; }
        }
        let center = left + step(c) * size * 0.5;
        p.x -= 2.0 * center;
        left += step(c) * size + 16.0 * unit;
        letters.push(WireLetter { ink: Word { w, h, fill: vec![p], line: vec![] }, center, edges, length, hole, perimeter });
    }
    Ok(letters)
}

/// Electric arcs trace the outside of the real glyphs. Only a narrow band
/// around each segment needs shading, even in a 4K frame.
fn plasma(s: &Stage, ink: Color) -> Res<Effect> {
    let letters = wire_letters(s)?;
    let (w, h, k) = (s.w, s.h, unit(s.w, s.h));
    let mut solid = vec![0.0_f32; w*h];
    for l in &letters {
        for (a, b) in solid.iter_mut().zip(aside(&l.ink.cover(1., 0.), w, l.center)) { *a = a.max(b) }
    }
    Ok(Box::new(move |shot, t| {
        let fade = soft(t / 0.09) * (1. - leave(t, 0.22));
        let load = hit(t, 0.14, 14.) + hit(t, 0.70, 10.) + hit(t, 1.23, 12.);
        shot.grade(fade, 0.51 + 0.15 * load, 0.56);
        shot.paint(&solid, fade * soft((t - 0.04) / 0.13), ink);
        let mut energy = vec![0.0_f32; w*h];
        let mut segment = |(x0,y0): (f32,f32), (x1,y1): (f32,f32), power: f32| {
            let (dx, dy) = (x1 - x0, y1 - y0);
            let inv = 1. / (dx*dx + dy*dy).max(0.001);
            let r = k * 17.;
            for y in (y0.min(y1)-r) as usize..((y0.max(y1)+r) as usize).min(h) {
                for x in (x0.min(x1)-r) as usize..((x0.max(x1)+r) as usize).min(w) {
                    let (a,b) = (x as f32 - x0, y as f32 - y0);
                    let u = part((a*dx + b*dy) * inv);
                    let d2 = ((a-dx*u).powi(2) + (b-dy*u).powi(2)) / (k*k);
                    let heat = (1. / (1. + d2 * 0.31) + 0.45 / (1. + d2 * 0.028) - 0.06).max(0.);
                    energy[y*w+x] = energy[y*w+x].max(power * heat);
                }
            }
        };
        // Travel in arc length on the outer contour only. A tail that crosses
        // the start of a letter wraps to its own edge, never into the counter.
        for (j, l) in letters.iter().enumerate() {
            let age = t - 0.075 * j as f32;
            if age <= 0. || l.perimeter <= 0. { continue }
            let head = age / 1.22;
            let tail = head.min(0.39);
            let steps = (tail * l.perimeter / (1.5 * k)).ceil() as usize;
            let path = |u: f32| {
                let (x, y, ..) = l.point(u.rem_euclid(1.) * l.perimeter / l.length);
                (x, y)
            };
            let wave = |u: f32| {
                let pos = head - tail * u;
                let (x, y) = path(pos);
                // Smooth the normal across a corner, keeping the spark attached.
                let delta = 3. * k / l.perimeter;
                let (a, b) = path(pos - delta);
                let (c, d) = path(pos + delta);
                let length = (d-b).hypot(a-c).max(0.001);
                let phase = u * tail * 65. + age * 8.;
                // The six-pixel rim is inside the glyph. Ride its outer edge;
                // the glow, not the current, extends beyond the letter.
                let flicker = (phase * 3.3 - age*13.).sin() * 0.7 + (phase * 8.7).sin() * 0.4;
                let offset = (-1.25 + soft(u * 8.) * (1.65 * phase.sin() + flicker)) * k;
                (x + offset * (d-b) / length, y + offset * (a-c) / length)
            };
            let tip = wave(0.);
            let mut prev = tip;
            for i in 1..=steps {
                let u = i as f32 / steps as f32;
                let now = wave(u);
                segment(prev, now, (1. - u) * (1.52 + 1.8 * (-u*16.).exp()));
                prev = now;
            }
            // The leading spark is brighter and wider than the fading current.
            let (x,y) = tip;
            for b in 0..10 {
                let u = b as f32 / 10.;
                let reach = (1. - u) * k;
                let hot = 4. * u.powi(2);
                segment((x - 17.*reach, y), (x + 17.*reach, y), hot);
                segment((x, y - 10.*reach), (x, y + 10.*reach), hot);
            }
        }
        for ((p, e), clear) in shot.px.iter_mut().zip(energy).zip(&shot.clear) {
            if e == 0. { continue }
            for c in 0..3 {
                let light = ink[c] * e * 1.55 + 255. * soft((e - 0.6)/0.65);
                p[c] += ((p[c] + light).min(255.) - p[c]) * fade * clear;
            }
        }
        shot.shake(t, 4. * load, 0.22);
    }))
}

fn wire(s: &Stage) -> Res<Effect> {
    let letters = wire_letters(s)?;
    let (w, h, k) = (s.w, s.h, unit(s.w, s.h));
    Ok(Box::new(move |shot, t| {
        let fr = t * 60.0;
        let count = letters.len();
        let beats = [5.0, 13.0, 9.0];
        let kick = |at: f32, speed| hit(t, at / 60.0, speed);
        let load = beats.iter().map(|b| 0.24 * kick(*b, 9.0)).sum::<f32>()
            + 0.34 * (kick(38.0, 9.0) + kick(53.0, 9.0)) + 0.54 * kick(68.0, 9.0);
        let all_off = (66.0..68.0).contains(&fr);
        shot.grade(part((t + 0.017) / 0.05) * (1.0 - soft((fr - 90.0) / 8.0)),
            (0.42 + load).min(0.8) * if all_off { 0.62 } else { 1.0 }, 0.5);
        let mut mask = vec![0.0f32; w*h];
        let mut heads = Vec::new();
        if fr >= 84.0 {
            if fr > 90.0 { return }
            let pull = ((fr - 84.0) / 5.6).powf(1.3) * count as f32;
            for (i, l) in letters.iter().enumerate() {
                let a = pull - i as f32;
                if a < 1.0 { l.draw(&mut mask, k, 0.0, a.max(-0.01), 1.01, true) }
                if pull <= 0.0 { continue }
                if (0.0..1.0).contains(&a) { heads.push(l.point((a + l.hole / l.length).fract())) }
                let last = i + 1 == count;
                if a >= 1.0 && !last { continue }
                let (mut x0, y0, ..) = l.point(if last { 0.0 } else { 0.9999 });
                let (x1, y1) = if last { (w as f32 + 30.0 * k, y0) } else {
                    let (x, y, ..) = letters[i + 1].point(0.0); (x, y)
                };
                if last { x0 += (x1 - x0) * (a - 1.0).max(0.0) * 1.6 }
                let (dx, dy) = (x1 - x0, y1 - y0);
                let len = dx.hypot(dy).max(0.001);
                let r = 1.7 * k + 1.0;
                for y in (y0.min(y1)-r) as usize..((y0.max(y1)+r) as usize).min(h) {
                    for x in (x0.min(x1)-r) as usize..((x0.max(x1)+r) as usize).min(w) {
                        let (a,b) = (x as f32 - x0, y as f32 - y0);
                        let along = (a*dx+b*dy)/len;
                        let d = (a*dy-b*dx).abs()/len;
                        let m = &mut mask[y*w+x];
                        *m = m.max(part(1.7*k-d+0.5)*part(along+0.5)*part(len-along+0.5));
                    }
                }
            }
        } else {
            for (i, l) in letters.iter().enumerate() {
                let j = i.min(2);
                let shift = (kick(13.0,15.0) + 0.62 * kick(68.0,15.0)) * 11.0 * k * (j as f32 - 1.0);
                let off = all_off || (j == 2 && (36.0..38.0).contains(&fr)) || (j == 0 && (51.0..53.0).contains(&fr));
                if fr < beats[j] || off {
                    let head = part((fr + 1.0) / 5.0).powf(0.8);
                    l.draw(&mut mask, k, shift, -0.01, if head >= 1.0 { 1.01 } else { head }, false);
                    if head < 1.0 { heads.push(l.point(head)) }
                } else {
                    let (beat, strength) = if fr >= 68.0 { (68.0, 0.62) } else if j == 0 && fr >= 53.0 { (53.0, 0.62) }
                        else if j == 2 && fr >= 38.0 { (38.0, 0.62) } else { (beats[j], if j == 2 { 0.8 } else { 1.0 }) };
                    let b = beat / 60.0;
                    let letter = l.ink.smear(t, if t < b + 0.06 { 12 } else { 1 }, |u| {
                        let age = (u - b).max(0.0);
                        1.0 + 0.25 * strength * (-age * 24.0).exp() * (age * 40.0).cos() + (b-u).max(0.0)*6.0 + 0.03*(t-b)
                    });
                    for (m,p) in mask.iter_mut().zip(aside(&letter,w,l.center+shift)) { *m = m.max(p) }
                }
            }
        }
        for (x0,y0,dx,dy) in heads {
            shot.warp(|x,y| {
                let a = (-((x-x0).powi(2)+(y-y0).powi(2))/(70.0*k).powi(2)).exp()*20.0*k;
                (x-dx*a,y-dy*a)
            });
        }
        shot.paint(&mask, 1.0, MINT);
        let shake = 9.0 * (kick(5.0,12.0) + kick(38.0,12.0) + kick(53.0,12.0)) + 15.0 * (kick(13.0,12.0)+kick(68.0,12.0)) + 10.0 * kick(9.0,12.0);
        shot.shake(t,shake,0.6);
    }))
}

/// The first two copies pass on either side of the lens. The third stops
/// in front of it, leans in twice, then recedes to the same vanishing point.
fn echo(s: &Stage) -> Res<Effect> {
    const PASS: [f32; 3] = [0.095, 0.205, 0.315];
    const LAND: f32 = PASS[2];
    const HIT: f32 = 0.75;
    const BACK: f32 = 1.42;
    let (w,h,k) = (s.w, s.h, unit(s.w,s.h));
    let word = Word::new(s, &HEAVY, 440.0, 0.0, 10.0)?;
    let width = s.label.chars().map(|c| HEAVY.steps[c.to_digit(10).unwrap_or(10) as usize] * 440.0).sum::<f32>() + 10.0 * (word.fill.len() - 1) as f32;
    let em = k.min(0.9 * w as f32 / width);
    let gap = 40.0 * k;
    let mid = (-0.5 * width + HEAVY.steps[1] * 440.0 + 5.0) * em - 0.5 * gap;
    let (vx,vy) = (0.468 * w as f32, 0.485 * h as f32);
    let (dx,dy) = (0.508 * w as f32 - vx, (CENTER + 0.004) * h as f32 - vy);
    let scale = |i: usize, t: f32| {
        let u = t - PASS[i];
        if u < 0.0 { (30.0 * u).exp() }
        else if i < 2 { (39.0 * u).exp() }
        else if t < HIT - 0.09 { 0.86 + 0.14 * (1.0 - u / (HIT - 0.09 - LAND)).powf(2.5) }
        else if t < HIT { 0.86 + 0.26 * part((t - HIT + 0.09) / 0.09).powf(2.5) }
        else if t < BACK { 1.12 * (1.35_f32/1.12).powf((t-HIT)/(BACK-HIT)) }
        else { 1.0 / (1.0/1.35 + 18.0 * part((t - BACK)/0.17).powf(1.8)) }
    };
    let draw = move |i: usize, t: f32, out: &mut [f32]| {
        let size = scale(i,t);
        if !(0.055..=7.0).contains(&size) { return }
        let offsets = if i < 2 {
            let extra = 62.0*k*(size-1.0).max(0.0);
            [-gap - extra*0.5, extra*0.5, gap + extra]
        } else {
            let close = gap * (1.0 - settle((t - LAND)/0.05)) - 9.0*k*hit(t,HIT,14.0);
            [-close, 0.0, close]
        };
        let x = vx + if i < 2 { -mid * size }
            else if t < HIT { dx * size }
            else if t < BACK { dx * 1.12 + 162.0*k*(size-1.12) }
            else { (dx * 1.12 + 162.0*k*(1.35-1.12))*size/1.35 };
        let y = vy + dy * size;
        for (j,p) in word.fill.iter().enumerate() {
            let left = x + (offsets[j.min(2)] + p.x*0.5)*size;
            let top = y + p.y*0.5*size;
            let step = 2.0 / size;
            let stop = |origin: f32, n: usize, end: usize| ((origin + n as f32 / step).ceil() as usize).min(end);
            let (right,bottom) = (stop(left,p.w,w),stop(top,p.h,h));
            if right <= left as usize { continue }
            for row in top as usize..bottom {
                let v = ((row as f32 + 0.5 - top)*step - 0.5).clamp(0.0,p.h as f32 - 1.001);
                let base = v as usize*p.w;
                for col in left as usize..right {
                    let u = ((col as f32 + 0.5 - left)*step - 0.5).clamp(0.0,p.w as f32 - 1.001);
                    let n = base + u as usize;
                    let at = |n: usize| p.v[n] as f32 * (1.0-u.fract()) + p.v[n+1] as f32 * u.fract();
                    let a = (at(n)*(1.0-v.fract()) + at(n+p.w)*v.fract()).floor() / 255.0;
                    let dest = &mut out[row*w+col];
                    *dest = dest.max(a);
                }
            }
        }
    };
    let jump = |t: f32| 0.05*hit(t,PASS[0],16.0) + 0.07*hit(t,PASS[1],16.0) + 0.17*hit(t,LAND,10.0) + 0.17*hit(t,HIT,10.0);
    // Feather just the weapon edge. Bright gaps around the front sight stay clear.
    let sigma = 0.8*k;
    let radius = if sigma < 0.25 { 0 } else { (2.5*sigma).round() as isize };
    let mut kernel: Vec<_> = (-radius..=radius).map(|n| (-0.5 * (n as f32 / sigma).powi(2)).exp()).collect();
    let total = kernel.iter().sum::<f32>();
    for v in &mut kernel { *v /= total }
    Ok(Box::new(move |shot,t| {
        let mut sample = vec![0.0; w*h];
        let mut cover = vec![0.0; w*h];
        for j in ((h as f32*0.84) as usize+1)*w..w*h {
            shot.clear[j] = shot.clear[j].min(shot.clear[j-w]);
        }
        for (m,p) in shot.clear.iter_mut().zip(&shot.px).take((h as f32*0.68) as usize*w) {
            *m += (1.0-*m) * part(((p[0]+p[1]+p[2])/3.0 - 112.0)/28.0);
        }
        if radius > 0 {
            for y in 0..h { for x in 0..w {
                sample[y*w+x] = kernel.iter().enumerate().map(|(j,a)| {
                    let u = (x as isize + j as isize - radius).clamp(0,w as isize-1) as usize;
                    shot.clear[y*w+u]*a
                }).sum();
            } }
            for y in 0..h { for x in 0..w {
                shot.clear[y*w+x] = kernel.iter().enumerate().map(|(j,a)| {
                    let v = (y as isize + j as isize - radius).clamp(0,h as isize-1) as usize;
                    sample[v*w+x]*a
                }).sum();
            } }
        }
        shot.grade(soft(t/0.05) * (1.0-soft((t-BACK-0.05)/0.16)),0.34,0.55);
        let earliest = [BACK,HIT,LAND].into_iter().find(|&at| t >= at).unwrap_or(-9.0);
        for i in [2,1,0] {
            let size = scale(i,t);
            if !(0.055..12.0).contains(&size) { continue }
            let fast = i < 2 || t < LAND || t >= BACK || (t-HIT).abs() < 0.1;
            let n = if !fast { 8 } else if size > 0.7 { 36 } else { 14 };
            let shutter = if i < 2 { 0.28 } else { 0.45 };
            cover.fill(0.0);
            for j in 0..n {
                sample.fill(0.0);
                let u = t - shutter * j as f32 / (60*n) as f32;
                draw(i, if i == 2 { u.max(earliest) } else { u }, &mut sample);
                for (dst,a) in cover.iter_mut().zip(&sample) { *dst += *a }
            }
            shot.paint(&cover, (if i == 2 { 1. } else { 0.65 }) / n as f32, VIOLET);
        }
        if jump(t) <= 0.002 { return }
        let at = [HIT,LAND,PASS[1],PASS[0]].into_iter().find(|&at| t >= at).unwrap_or(0.0);
        let n = if t-at < 2.0/60.0 { 8 } else { 1 };
        let amp = 13.0 * hit(t,LAND,10.0).max(hit(t,HIT,10.0));
        let z = 1.0 - amp * 2.4 / h as f32 * k;
        let dx = amp*k*(t*60.0*1.9).sin() + w as f32*0.5*(1.0-z);
        let dy = amp*k*(t*60.0*2.3).cos() + h as f32*0.5*(1.0-z);
        let mut sum = if n > 1 { vec![[0.0; 3]; w*h] } else { vec![] };
        let original = if n > 1 { shot.px.clone() } else { vec![] };
        for j in 0..n {
            let u = j as f32 / n as f32;
            let ratio = 1.0/(1.0 + jump((t - 0.8*u/60.0).max(at)) + 0.035 * hit(t,at,14.0)*u);
            if j > 0 { shot.px.copy_from_slice(&original) }
            shot.warp(|x,y| ((z*x+dx-vx)*ratio+vx, (z*y+dy-vy)*ratio+vy));
            if n > 1 {
                for (p,q) in sum.iter_mut().zip(&shot.px) { for c in 0..3 { p[c] += q[c] / n as f32 } }
            }
        }
        if n > 1 { shot.px = sum }
    }))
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
            }
        } }
    }
}

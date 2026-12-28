//! Animated clutch numbers and freeze-frame titles.
//! Drawn here frame by frame and kept as a video with transparency, which `post` lays over the slow moment.

use crate::config::{err, Res};
use std::io::Write;
use std::path::Path;
use std::process::Stdio;

pub const SECONDS: f64 = 1.7; // as long as `post::CARD` slowed down twice
const PULSES: [f64; 3] = [0.0, 0.42, 0.84];

/// One channel, w x h, values 0..1.
struct Plane { w: usize, h: usize, v: Vec<f32> }

impl Plane {
    /// Bilinear, scaled by `s` around the middle and moved by (dx, dy).
    fn sample(&self, s: f32, dx: f32, dy: f32, k: f32, out: &mut [f32], add: bool) {
        let (cx, cy) = (self.w as f32 / 2.0, self.h as f32 / 2.0);
        for y in 0..self.h {
            let sy = (y as f32 - cy - dy) / s + cy;
            if sy < 0.0 || sy >= (self.h - 1) as f32 { continue }
            let (y0, fy) = (sy as usize, sy.fract());
            for x in 0..self.w {
                let sx = (x as f32 - cx - dx) / s + cx;
                if sx < 0.0 || sx >= (self.w - 1) as f32 { continue }
                let (x0, fx) = (sx as usize, sx.fract());
                let i = y0 * self.w + x0;
                let top = self.v[i] + (self.v[i + 1] - self.v[i]) * fx;
                let low = self.v[i + self.w] + (self.v[i + self.w + 1] - self.v[i + self.w]) * fx;
                let v = (top + (low - top) * fy) * k;
                let o = &mut out[y * self.w + x];
                *o = if add { o.max(v) } else { v };
            }
        }
    }
}

/// Each value the max (or min) of the square of side 2r+1 around it.
fn square(v: &[f32], w: usize, h: usize, r: usize, max: bool) -> Vec<f32> {
    let pick = |a: f32, b: f32| if max { a.max(b) } else { a.min(b) };
    let mut a = vec![0.0; v.len()];
    for y in 0..h {
        for x in 0..w {
            let mut m = v[y * w + x];
            for k in x.saturating_sub(r)..(x + r + 1).min(w) { m = pick(m, v[y * w + k]) }
            a[y * w + x] = m;
        }
    }
    let mut b = vec![0.0; v.len()];
    for y in 0..h {
        for x in 0..w {
            let mut m = a[y * w + x];
            for k in y.saturating_sub(r)..(y + r + 1).min(h) { m = pick(m, a[k * w + x]) }
            b[y * w + x] = m;
        }
    }
    b
}

/// Three box blurs of radius `r`: almost a Gaussian.
fn blur(v: &[f32], w: usize, h: usize, r: usize) -> Vec<f32> {
    let mut a = v.to_vec();
    let mut b = vec![0.0; v.len()];
    let n = (2 * r + 1) as f32;
    for _ in 0..3 {
        for y in 0..h {
            let row = &a[y * w..(y + 1) * w];
            let mut sum: f32 = (0..=r).map(|k| row[k.min(w - 1)]).sum::<f32>() + row[0] * r as f32;
            for x in 0..w {
                b[y * w + x] = sum / n;
                sum += row[(x + r + 1).min(w - 1)] - row[x.saturating_sub(r)];
            }
        }
        for x in 0..w {
            let mut sum: f32 = (0..=r).map(|k| b[k.min(h - 1) * w + x]).sum::<f32>() + b[x] * r as f32;
            for y in 0..h {
                a[y * w + x] = sum / n;
                sum += b[(y + r + 1).min(h - 1) * w + x] - b[y.saturating_sub(r) * w + x];
            }
        }
    }
    a
}

/// Half the size, for the glows.
fn half(v: &[f32], w: usize, h: usize) -> Vec<f32> {
    let (hw, hh) = (w / 2, h / 2);
    (0..hw * hh).map(|i| { let (x, y) = (2 * (i % hw), 2 * (i / hw)); (v[y * w + x] + v[y * w + x + 1] + v[(y + 1) * w + x] + v[(y + 1) * w + x + 1]) / 4.0 }).collect()
}

/// A pseudo random number from -1 to 1, the same for the same `n`.
pub fn noise(n: u32) -> f32 {
    let mut x = n.wrapping_mul(0x9E37_79B9) ^ 0x85EB_CA6B;
    x ^= x >> 15;
    x = x.wrapping_mul(0x2C1B_3C6D);
    x ^= x >> 12;
    (x % 20001) as f32 / 10000.0 - 1.0
}

/// One frame, RGBA, of the text whose letters are `mask` (w x h, 0..1), with `outline` the edge of them.
fn frame(i: usize, fps: f64, mask: &Plane, outline: &Plane) -> Vec<u8> {
    let (w, h) = (mask.w, mask.h);
    let t = i as f64 / fps;
    let since = PULSES.iter().filter(|p| t >= **p).map(|p| t - p).fold(f64::MAX, f64::min);
    // slams in with a spring, then pumps on each beat
    let mut s = if t < 0.4 { 1.0 + 0.7 * (-t * 16.0).exp() * (t * 28.0).cos() } else { 1.0 + 0.05 * (-since * 10.0).exp() };
    let leave = ((t - (SECONDS - 0.25)) / 0.25).clamp(0.0, 1.0);
    s *= 1.0 + 0.25 * leave;
    let shake = (14.0 * (-since * 9.0).exp() * w as f64 / 1920.0) as f32;
    let (dx, dy) = (noise(i as u32 * 2) * shake, noise(i as u32 * 2 + 1) * shake);
    let alpha = ((t / 0.06).min(1.0) * (1.0 - leave) * if leave > 0.0 && i % 3 == 0 { 0.25 } else { 1.0 }) as f32;

    let mut word = vec![0.0; w * h];
    mask.sample(s as f32, dx, dy, 1.0, &mut word, false);
    let mut echo = vec![0.0; w * h];
    for p in PULSES {
        for k in 0..3 {
            let a = t - p - k as f64 * 0.06;
            if !(0.0..=0.6).contains(&a) { continue }
            outline.sample((s * (1.0 + 0.9 * a)) as f32, dx, dy, (1.0 - a / 0.6).powf(1.6) as f32, &mut echo, true);
        }
    }
    let (hw, hh) = (w / 2, h / 2);
    let glow = blur(&half(&word, w, h), hw, hh, (15 * w / 1920).max(2));
    let shine = blur(&half(&echo, w, h), hw, hh, (5 * w / 1920).max(1));
    let flash = if t < 0.07 { (0.47 * (1.0 - t / 0.07)) as f32 } else { 0.0 };
    // colors split right after each beat
    let ca = (12.0 * (-since * 14.0).exp() * w as f64 / 1920.0) as usize;
    let mut out = vec![0u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let light = |x: usize| {
                let i = y * w + x;
                let (g, e, sh) = (glow[(y / 2).min(hh - 1) * hw + (x / 2).min(hw - 1)] * 1.2, echo[i], shine[(y / 2).min(hh - 1) * hw + (x / 2).min(hw - 1)] * 1.5);
                // premultiplied color, from glows of blue to the white letters
                let c = [40.0 * g + 60.0 * sh + 200.0 * e, 120.0 * g + 160.0 * sh + 235.0 * e, 255.0 * g + 255.0 * sh + 255.0 * e];
                let a = (c[2] / 255.0).min(1.0);
                let wv = word[i];
                ([c[0] * (1.0 - wv) + 255.0 * wv, c[1] * (1.0 - wv) + 255.0 * wv, c[2] * (1.0 - wv) + 255.0 * wv], a * (1.0 - wv) + wv)
            };
            let ((r, ar), (g, a), (b, ab)) = (light(x.saturating_sub(ca)), light(x), light((x + ca).min(w - 1)));
            let a = (a.max(ar).max(ab) * alpha).max(flash);
            let px = [r[0] * alpha + 255.0 * flash, g[1] * alpha + 255.0 * flash, b[2] * alpha + 255.0 * flash];
            let o = (y * w + x) * 4;
            for c in 0..3 { out[o + c] = if a > 0.0 { (px[c] / a).clamp(0.0, 255.0) as u8 } else { 0 } }
            out[o + 3] = (a * 255.0).clamp(0.0, 255.0) as u8;
        }
    }
    out
}

#[derive(Clone, Copy, PartialEq)]
enum Style { Duel, Radar, Impact }

struct Clutch {
    style: Style,
    opponents: usize,
    // Each glyph has its own square cell. Keep the outline and soft shadow
    // in the same coordinates so they move with the type, even on a pan.
    cell: usize,
    ink: Vec<f32>,
    edge: Vec<f32>,
    shade: Vec<f32>,
}

fn ease(x: f32) -> f32 {
    let u = x.clamp(0.0, 1.0);
    u * u * (3.0 - 2.0 * u)
}

impl Clutch {
    fn new(ffmpeg: &Path, font: &str, opponents: usize, w: usize, h: usize, style: Style) -> Res<Self> {
        let cell = ((h as f32 * 0.22).min(w as f32 * 0.27) as usize / 2 * 2).max(16);
        let width = cell * 3;
        let filters = ['1', 'x', char::from_digit(opponents as u32, 10).unwrap()].iter().enumerate().map(|(i, ch)| {
            let size = cell * if i == 1 { 49 } else { 81 } / 100;
            format!("drawtext=fontfile='{font}':text='{ch}':fontcolor=white:fontsize={size}:x={}+(w/3-tw)/2:y=(h-th)/2", i * cell)
        }).collect::<Vec<_>>().join(",");
        let ink = crate::post::command(ffmpeg)
            .args(["-v", "error", "-f", "lavfi", "-i", &format!("color=black:s={width}x{cell}:d=1"),
                "-vf", &format!("{filters},format=gray"), "-frames:v", "1", "-f", "rawvideo", "-"])
            .output().map_err(err)?.stdout;
        if ink.len() != width * cell {
            return Err(tr!("FFmpeg did not draw the clutch text.", "O FFmpeg não desenhou o texto do clutch.").into());
        }
        let alpha: Vec<f32> = ink.iter().map(|b| *b as f32 / 255.0).collect();
        let edge = square(&alpha, width, cell, (cell / 88).max(1), true);
        let shade = blur(&edge, width, cell, (cell / 24).max(1));
        Ok(Self { style, opponents, cell, ink: alpha, edge, shade })
    }

    fn frame(&self, i: usize, fps: u32, w: usize, h: usize) -> Vec<u8> {
        let t = i as f32 / fps as f32;
        let left = ((SECONDS * fps as f64).round() as usize - i - 1) as f32 / fps as f32;
        let alpha = ease(t / 0.14) * ease(left / 0.22);
        let mut out = vec![0; 4 * w * h];
        if alpha == 0.0 { return out }
        let unit = self.cell as f32;
        let (cx, cy) = (w as f32 * 0.5, h as f32 * if h > w { 0.32 } else { 0.30 });
        let accent = match self.style {
            Style::Duel => [255.0, 75.0, 54.0],
            Style::Radar => [75.0, 237.0, 246.0],
            Style::Impact => [255.0, 192.0, 49.0],
        };
        let near = |d: f32, r: f32| (0.5 + (r - d.abs()) * unit).clamp(0.0, 1.0);
        let enter = 1.0 - ease(t / 0.31);
        let exit = 1.0 - ease(left / 0.27);
        let scale = 1.0 + 0.035 * t + 0.10 * enter - 0.055 * exit;
        let impact = self.style == Style::Impact;
        let mut positions = [(0.0, 0.0); 3];
        for (k, at) in positions.iter_mut().enumerate() {
            let side = k as f32 - 1.0;
            let stagger = 1.0 - ease((t - 0.036 * k as f32) / 0.23);
            // Anton's 1 is narrower than 2–5. Optically center the separator.
            let center = side * 0.445 - if k == 1 && self.opponents != 1 { 0.035 } else { 0.0 };
            *at = match self.style {
                Style::Duel => (center + side * enter * 0.25, (stagger * 0.18 - exit * 0.11) * side.abs()),
                Style::Radar => (center, side * 0.32 * enter),
                Style::Impact => (center - stagger * 0.7 + exit * 0.45, 0.0),
            };
        }
        let extent = |center: f32, radius: f32, limit| {
            (center - radius * unit).max(0.0) as usize..((center + radius * unit) as usize).min(limit)
        };
        for py in extent(cy, 0.89, h) {
            let y = (py as f32 - cy) / (unit * scale);
            for px in extent(cx, 1.8, w) {
                let x = (px as f32 - cx) / (unit * scale) + if impact { 0.20 * y } else { 0.0 };
                let mut color = [0.0f32; 3];
                let mut a = 0.0;
                let mut paint = |rgb: [f32; 3], opacity: f32| {
                    let opacity = opacity.clamp(0.0, 1.0);
                    for k in 0..3 { color[k] += (rgb[k] - color[k]) * opacity; }
                    a += opacity * (1.0 - a);
                };
                let dark = [8.0, 12.0, 22.0];
                let white = [255.0, 253.0, 246.0];
                let bar = ease((t - 0.08) / 0.31) * (1.0 - exit);
                match self.style {
                    Style::Duel => {
                        // The bars mirror the matchup. A single white mark faces N red ones.
                        let v = y - 0.445;
                        if v.abs() < 0.05 {
                            let n = self.opponents as f32;
                            let pitch = 0.43 / n;
                            let dx = (x - 0.22).rem_euclid(pitch) - pitch * 0.5;
                            let left = near(x + 0.445, 0.20 * bar);
                            let right = near(x - 0.435, 0.215) * near(dx, 0.40 * pitch * bar);
                            paint(dark, (left + right) * near(v - 0.008, 0.021) * 0.85);
                            paint(white, left * near(v, 0.012));
                            paint(accent, right * near(v, 0.012));
                        }
                    }
                    Style::Radar => {
                        // Open arcs leave a clear reading area for both numerals.
                        let d = x * x + y * y;
                        if (0.49..0.70).contains(&d) {
                            let r = d.sqrt();
                            let arc = near(y, 0.408 * bar);
                            let rim = near(r - 0.78, 0.008);
                            paint(dark, arc * near(r - 0.78, 0.017) * 0.8);
                            paint(accent, arc * rim);
                            paint(white, near(y, 0.009) * near(r - 0.78, 0.043));
                        }
                    }
                    Style::Impact => {
                        for side in [-1.0, 1.0] {
                            let line = x * side - 0.65;
                            if line > 0.0 {
                                let v = y * side - 0.21;
                                let length = (1.0 - line / (0.03 + bar * 0.61)).max(0.0);
                                paint(accent, near(v, 0.023 * length) * length);
                                paint(white, near(v + 0.075, 0.007) * length * length);
                            }
                        }
                    }
                }
                for (k, &(dx, dy)) in positions.iter().enumerate() {
                    let u = x - dx + 0.5;
                    let v = y - dy + 0.5;
                    if !(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&v) { continue }
                    let (u, v) = (u * unit, v * unit);
                    let (sx, sy) = (u as usize, v as usize);
                    if sx + 1 >= self.cell || sy + 1 >= self.cell { continue }
                    let idx = (sy * 3 + k) * self.cell + sx;
                    let sample = |plane: &[f32], idx: usize| {
                        let row = |at: usize| plane[at] + u.fract() * (plane[at + 1] - plane[at]);
                        let top = row(idx);
                        top + v.fract() * (row(idx + self.cell * 3) - top)
                    };
                    if sy > self.cell / 28 {
                        paint(dark, sample(&self.shade, idx - 3 * self.cell * (self.cell / 28)) * 0.94);
                    }
                    paint(dark, sample(&self.edge, idx) * 0.96);
                    let fill = match self.style {
                        Style::Impact if k != 1 => [255.0, 234.0 - 84.0 * v / unit, 124.0 - 112.0 * v / unit],
                        Style::Impact => white,
                        _ if k == 1 => accent,
                        _ => white,
                    };
                    let ink = sample(&self.ink, idx);
                    paint(fill, ink);
                    let sweep = near(x + 0.35 * y - (t - 0.6) * 3.3, 0.065);
                    paint([255.0; 3], ink * sweep * 0.32);
                }
                if a > 0.0 {
                    let o = (py * w + px) * 4;
                    for c in 0..3 { out[o + c] = (color[c] / a) as u8; }
                    out[o + 3] = (255.0 * a * alpha) as u8;
                }
            }
        }
        out
    }
}

/// Draws the text `label` ("1x3") as a w x h video with transparency into `out`. `font`: a TrueType file.
pub fn make(ffmpeg: &Path, font: &Path, label: &str, w: usize, h: usize, fps: u32, out: &Path) -> Res<()> {
    make_style(ffmpeg, font, label, w, h, fps, out, "duel")
}

pub fn make_style(ffmpeg: &Path, font: &Path, label: &str, w: usize, h: usize, fps: u32, out: &Path, style: &str) -> Res<()> {
    let font = font.to_string_lossy().replace('\\', "/").replace(':', "\\:");
    if let Some(n) = label.strip_prefix("1x").and_then(|s| s.parse::<usize>().ok()).filter(|n| (1..=9).contains(n)) {
        let style = match style { "radar" => Style::Radar, "impact" => Style::Impact, _ => Style::Duel };
        let clutch = Clutch::new(ffmpeg, &font, n, w, h, style)?;
        return encode(ffmpeg, w, h, fps, out, |i| clutch.frame(i, fps, w, h));
    }
    let size = (h as f64 * 0.37).min(w as f64 * 0.3) as usize;
    let letters = crate::post::command(ffmpeg)
        .args(["-v", "error", "-f", "lavfi", "-i", &format!("color=black:s={w}x{h}:d=1"), "-vf"])
        .arg(format!("drawtext=fontfile='{font}':text='{label}':fontcolor=white:fontsize={size}:x=(w-tw)/2:y=(h-th)/2,format=gray"))
        .args(["-frames:v", "1", "-f", "rawvideo", "-"])
        .output().map_err(err)?.stdout;
    if letters.len() != w * h {
        return Err(tr!("FFmpeg did not draw the clutch text.", "O FFmpeg não desenhou o texto do clutch.").into());
    }
    let v: Vec<f32> = letters.iter().map(|b| *b as f32 / 255.0).collect();
    let r = (5 * w / 1920).max(2);
    let wide = square(&v, w, h, r, true);
    let thin = square(&v, w, h, 1, false);
    let mask = Plane { w, h, v };
    let outline = Plane { w, h, v: wide.iter().zip(&thin).map(|(a, b)| (a - b).max(0.0)).collect() };

    encode(ffmpeg, w, h, fps, out, |i| frame(i, fps as f64, &mask, &outline))
}

fn encode(ffmpeg: &Path, w: usize, h: usize, fps: u32, out: &Path, render: impl Fn(usize) -> Vec<u8> + Sync) -> Res<()> {
    let mut child = crate::post::command(ffmpeg)
        .args(["-v", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgba", "-s", &format!("{w}x{h}"), "-r", &fps.to_string(), "-i", "-", "-c:v", "qtrle"])
        .arg(out)
        .stdin(Stdio::piped()).spawn().map_err(err)?;
    let mut pipe = child.stdin.take().ok_or(tr!("FFmpeg did not open.", "O FFmpeg não abriu."))?;
    let n = (SECONDS * fps as f64).round() as usize;
    let workers = std::thread::available_parallelism().map_or(4, |n| n.get()).min(8);
    for batch in (0..n).collect::<Vec<_>>().chunks(workers) {
        let frames: Vec<Vec<u8>> = std::thread::scope(|scope| {
            let render = &render;
            let jobs: Vec<_> = batch.iter().map(|i| scope.spawn(move || render(*i))).collect();
            jobs.into_iter().map(|j| j.join().unwrap()).collect()
        });
        for f in frames { pipe.write_all(&f).map_err(err)? }
    }
    drop(pipe);
    if !child.wait().map_err(err)?.success() {
        return Err(tr!("FFmpeg did not write the clutch text.", "O FFmpeg não gravou o texto do clutch.").into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clutch_cards_fade_and_leave_the_crosshair_clear() {
        let Ok(ffmpeg) = crate::config::Settings::default().ffmpeg_path() else { return };
        let font = Path::new(env!("CARGO_MANIFEST_DIR")).join("fonts/anton.ttf");
        let font = font.to_string_lossy().replace('\\', "/").replace(':', "\\:");
        for (w, h) in [(640, 360), (360, 640)] {
            let mut card = Clutch::new(&ffmpeg, &font, 4, w, h, Style::Duel).unwrap();
            let mut previous = Vec::new();
            for style in [Style::Duel, Style::Radar, Style::Impact] {
                card.style = style;
                for i in [0, 101] {
                    assert!(card.frame(i, 60, w, h).iter().all(|&c| c == 0));
                }
                let image = card.frame(42, 60, w, h);
                assert!(image.chunks_exact(4).filter(|p| p[3] == 255).count() > 500);
                assert!(image[4 * (h / 2 - 10) * w..].iter().all(|&c| c == 0));
                assert!(image != previous);
                previous = image;
            }
        }
    }

    #[test]
    fn blur_keeps_the_light_and_noise_stays_in_range() {
        let mut v = vec![0.0; 64 * 64];
        v[32 * 64 + 32] = 1.0;
        let b = blur(&v, 64, 64, 3);
        assert!((b.iter().sum::<f32>() - 1.0).abs() < 1e-3 && b[32 * 64 + 32] < 0.2);
        assert!((0..1000).map(noise).all(|n| (-1.0..=1.0).contains(&n)));
    }
}

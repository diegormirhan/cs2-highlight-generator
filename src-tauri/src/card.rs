//! The clutch's text: "1x3" slams in, shakes, and on three beats waves of its outline travel out of the letters.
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

/// Draws the text `label` ("1x3") as a w x h video with transparency into `out`. `font`: a TrueType file.
pub fn make(ffmpeg: &Path, font: &Path, label: &str, w: usize, h: usize, fps: u32, out: &Path) -> Res<()> {
    let size = (h as f64 * 0.37).min(w as f64 * 0.3) as usize;
    let font = font.to_string_lossy().replace('\\', "/").replace(':', "\\:");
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

    let mut child = crate::post::command(ffmpeg)
        .args(["-v", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgba", "-s", &format!("{w}x{h}"), "-r", &fps.to_string(), "-i", "-", "-c:v", "qtrle"])
        .arg(out)
        .stdin(Stdio::piped()).spawn().map_err(err)?;
    let mut pipe = child.stdin.take().ok_or(tr!("FFmpeg did not open.", "O FFmpeg não abriu."))?;
    let n = (SECONDS * fps as f64).round() as usize;
    let workers = std::thread::available_parallelism().map_or(4, |n| n.get()).min(8);
    for batch in (0..n).collect::<Vec<_>>().chunks(workers) {
        let frames: Vec<Vec<u8>> = std::thread::scope(|scope| {
            let jobs: Vec<_> = batch.iter().map(|i| { let (mask, outline) = (&mask, &outline); scope.spawn(move || frame(*i, fps as f64, mask, outline)) }).collect();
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
    fn blur_keeps_the_light_and_noise_stays_in_range() {
        let mut v = vec![0.0; 64 * 64];
        v[32 * 64 + 32] = 1.0;
        let b = blur(&v, 64, 64, 3);
        assert!((b.iter().sum::<f32>() - 1.0).abs() < 1e-3 && b[32 * 64 + 32] < 0.2);
        assert!((0..1000).map(noise).all(|n| (-1.0..=1.0).contains(&n)));
    }
}

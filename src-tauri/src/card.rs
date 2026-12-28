//! The words over the last kill, "2K" and "ACE": the serif of the opening, white, with nothing around it, over the crosshair.
//! Each letter comes up out of a line. Drawn here frame by frame and kept as a video with transparency, which `post` lays
//! over the game. The "1x3" of a clutch is in `clutch.rs`.

use crate::config::{err, Res};
use std::io::Write;
use std::path::Path;
use std::process::Stdio;

pub const SECONDS: f64 = 1.7; // as long as `post::CARD` slowed down twice
const WHITE: [u8; 3] = [250, 250, 247];

/// A letter where it stands in the picture: only the box it fills.
struct Letter { x: i32, y: i32, w: usize, h: usize, v: Vec<f32> }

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

/// A pseudo random number from -1 to 1, the same for the same `n`.
pub fn noise(n: u32) -> f32 {
    let mut x = n.wrapping_mul(0x9E37_79B9) ^ 0x85EB_CA6B;
    x ^= x >> 15;
    x = x.wrapping_mul(0x2C1B_3C6D);
    x ^= x >> 12;
    (x % 20001) as f32 / 10000.0 - 1.0
}

/// Fast, then slowly into place.
fn settle(x: f32) -> f32 { 1.0 - (1.0 - x.clamp(0.0, 1.0)).powi(4) }
fn soft(x: f32) -> f32 { let u = x.clamp(0.0, 1.0); u * u * (3.0 - 2.0 * u) }

struct Title { letters: Vec<Letter>, size: f32, floor: i32, w: usize, h: usize }

impl Title {
    fn new(ffmpeg: &Path, font: &Path, label: &str, w: usize, h: usize) -> Res<Self> {
        let font = font.to_string_lossy().replace('\\', "/").replace(':', "\\:");
        let (tall, n) = (h > w, label.chars().count().max(3) as f32);
        // the widest letters are as wide as 0.72 of their size
        let size = (h as f32 * 0.33).min(w as f32 * 0.9 / n) as usize;
        let floor = (h as f32 * if tall { 0.36 } else { 0.44 }) as i32;
        // The word one letter longer each time: what is new is that letter, with the font's own spacing. The box as wide as the
        // picture is for what leans out of the last letter, which FFmpeg would cut.
        let (mut had, mut letters) = (vec![0u8; w * h], vec![]);
        for end in label.char_indices().map(|(i, c)| i + c.len_utf8()) {
            let all = crate::post::command(ffmpeg)
                .args(["-v", "error", "-f", "lavfi", "-i", &format!("color=black:s={w}x{h}:d=1"), "-vf"])
                .arg(format!("drawtext=fontfile='{font}':text='{}':fontcolor=white:fontsize={size}:x=w/12:boxw={w}:y={floor}:y_align=baseline,format=gray", &label[..end]))
                .args(["-frames:v", "1", "-f", "rawvideo", "-"])
                .output().map_err(err)?.stdout;
            if all.len() != w * h { return Err(tr!("FFmpeg did not draw the clutch text.", "O FFmpeg não desenhou o texto do clutch.").into()) }
            let new: Vec<u8> = all.iter().zip(&had).map(|(a, b)| a.saturating_sub(*b)).collect();
            let used = |i: &usize| new[*i] > 8;
            let (xs, ys): (Vec<_>, Vec<_>) = (0..w * h).filter(used).map(|i| (i % w, i / w)).unzip();
            if let (Some(x0), Some(x1), Some(y0), Some(y1)) = (xs.iter().min(), xs.iter().max(), ys.first(), ys.last()) {
                let (lw, lh) = (x1 - x0 + 1, y1 - y0 + 1);
                letters.push(Letter { x: *x0 as i32, y: *y0 as i32, w: lw, h: lh, v: (0..lw * lh).map(|i| new[(y0 + i / lw) * w + x0 + i % lw] as f32 / 255.0).collect() });
            }
            had = all;
        }
        let (from, to) = (letters.iter().map(|l| l.x).min().unwrap_or(0), letters.iter().map(|l| l.x + l.w as i32).max().unwrap_or(0));
        for l in &mut letters { l.x += (w as i32 - from - to) / 2 }
        Ok(Self { letters, size: size as f32, floor, w, h })
    }

    /// How much of the title covers each pixel in frame `i`.
    fn cover(&self, i: usize, fps: u32) -> Vec<f32> {
        let (w, h, t) = (self.w, self.h, i as f32 / fps as f32);
        let left = SECONDS as f32 - (i + 1) as f32 / fps as f32;
        let leave = 1.0 - soft(left / 0.35);
        let mut out = vec![0.0f32; w * h];
        for (k, l) in self.letters.iter().enumerate() {
            let side = k as f32 - (self.letters.len() as f32 - 1.0) / 2.0;
            let since = t - 0.07 * k as f32;
            if since < 0.0 { continue }
            // how far below its place it is, and how far it goes while the shutter is open
            let below = |t: f32| (1.0 - settle(t / 0.6)) * self.size * 0.95;
            let (now, before) = (below(since), below((since - 0.9 / fps as f32).max(0.0)));
            let (left, top) = (l.x + (side * self.size * (0.02 + 0.09 * settle(t / 1.6))) as i32, l.y + now as i32);
            if leave > 0.0 {
                // out of focus: worked out at half the size, which nobody can see
                let fog = self.size / 720.0 * 60.0 * leave;
                let pad = (fog * 2.0) as i32 + 2;
                let (bw, bh) = ((l.w + 2 * pad as usize) / 2 + 1, (l.h + 2 * pad as usize) / 2 + 1);
                let get = |x: i32, y: i32| if x < 0 || y < 0 || x >= l.w as i32 || y >= l.h as i32 { 0.0 } else { l.v[y as usize * l.w + x as usize] };
                let v: Vec<f32> = (0..bw * bh).map(|i| get((i % bw * 2) as i32 - pad, (i / bw * 2) as i32 - pad)).collect();
                let v = blur(&v, bw, bh, (fog / 2.0) as usize);
                for y in (l.y - pad).max(0)..(l.y + l.h as i32 + pad).min(h as i32) {
                    for x in (left - pad).max(0)..(left + l.w as i32 + pad).min(w as i32) {
                        let (ix, iy) = ((x - left + pad) as usize, (y - l.y + pad) as usize);
                        let (hx, hy, fx, fy) = (ix / 2, iy / 2, (ix % 2) as f32 / 2.0, (iy % 2) as f32 / 2.0);
                        let get = |x: usize, y: usize| v[y.min(bh - 1) * bw + x.min(bw - 1)];
                        let (top, low) = (get(hx, hy) + (get(hx + 1, hy) - get(hx, hy)) * fx, get(hx, hy + 1) + (get(hx + 1, hy + 1) - get(hx, hy + 1)) * fx);
                        let o = &mut out[y as usize * w + x as usize];
                        *o += (top + (low - top) * fy) * (1.0 - leave) * (1.0 - *o);
                    }
                }
                continue;
            }
            let line = self.floor + (self.size * 0.03) as i32;
            let steps = ((before - now) / 2.0).ceil().clamp(1.0, 32.0) as i32;
            for y in 0..l.h as i32 { for s in 0..steps {
                let py = top + y + ((before - now) * s as f32 / steps as f32) as i32;
                if py < 0 || py >= line.min(h as i32) { continue }
                for x in 0..l.w as i32 {
                    let px = left + x;
                    if px >= 0 && px < w as i32 { let o = &mut out[py as usize * w + px as usize]; *o = (*o + l.v[(y * l.w as i32 + x) as usize] / steps as f32).min(1.0) }
                }
            } }
        }
        out
    }
}

/// Draws `label` ("ACE") as a w x h video with transparency into `out`. `font`: a TrueType file.
pub fn make(ffmpeg: &Path, font: &Path, label: &str, (w, h): (usize, usize), fps: u32, out: &Path) -> Res<()> {
    let title = Title::new(ffmpeg, font, label, w, h)?;
    let mut child = crate::post::command(ffmpeg)
        .args(["-v", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgba", "-s", &format!("{w}x{h}"), "-r", &fps.to_string(), "-i", "-", "-c:v", "qtrle"])
        .arg(out)
        .stdin(Stdio::piped()).spawn().map_err(err)?;
    let mut pipe = child.stdin.take().ok_or(tr!("FFmpeg did not open.", "O FFmpeg não abriu."))?;
    let n = (SECONDS * fps as f64).round() as usize;
    let workers = std::thread::available_parallelism().map_or(4, |n| n.get()).min(8);
    for batch in (0..n).collect::<Vec<_>>().chunks(workers) {
        let frames: Vec<Vec<u8>> = std::thread::scope(|scope| {
            let title = &title;
            let jobs: Vec<_> = batch.iter().map(|i| scope.spawn(move || title.cover(*i, fps).iter().flat_map(|a| [WHITE[0], WHITE[1], WHITE[2], (a * 245.0) as u8]).collect())).collect();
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
    fn titles_come_and_go_softly_inside_the_picture() {
        let Ok(ffmpeg) = crate::config::Settings::default().ffmpeg_path() else { return };
        let font = Path::new(env!("CARGO_MANIFEST_DIR")).join("fonts/dm-serif-italic.ttf");
        for (w, h) in [(640, 360), (360, 640)] {
            for label in ["2K", "ACE"] {
                let title = Title::new(&ffmpeg, &font, label, w, h).unwrap();
                assert_eq!(title.letters.len(), label.len(), "{label}");
                // no piece of a letter goes with the next one
                for l in title.letters.windows(2) { assert!(l[1].x + 1 >= l[0].x + l[0].w as i32 * 3 / 4, "{label}: {} {} {}", l[0].x, l[0].w, l[1].x) }
                let sum = |i: usize| title.cover(i, 60).iter().sum::<f32>();
                let full = sum(60);
                assert!(full > (w * h) as f32 * 0.01 && sum(0) < full * 0.1 && sum(101) < full * 0.02, "{label} {w}x{h}: {} {full} {}", sum(0), sum(101));
                let all = title.cover(60, 60);
                assert!(all.iter().all(|a| (0.0..=1.0).contains(a)));
                let edge = (0..h).flat_map(|y| [y * w, y * w + w - 1]).chain((0..w).flat_map(|x| [x, (h - 1) * w + x]));
                assert!(edge.map(|i| all[i]).sum::<f32>() == 0.0, "{label} {w}x{h} is cut");
                if w > h { assert!(all[w * (h / 2 - 10)..].iter().all(|a| *a == 0.0), "over the crosshair") }
            }
        }
    }

    #[test]
    fn a_letter_keeps_what_leans_over_the_next_one() {
        let Ok(ffmpeg) = crate::config::Settings::default().ffmpeg_path() else { return };
        let four = Title::new(&ffmpeg, &Path::new(env!("CARGO_MANIFEST_DIR")).join("fonts/dm-serif-italic.ttf"), "1x4", 640, 360).unwrap().letters.pop().unwrap();
        // over the slope of the 4, on its left, there was the end of the x
        assert!((0..four.h * 2 / 5).all(|y| (0..four.w / 10).all(|x| four.v[y * four.w + x] == 0.0)));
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

//! Snow in front of the camera: a few seconds drawn here, that loop without a seam, for `post` to add to the picture.
//! The rain is the one of CS2 itself (`extra.rs`).
// shortcut: it also falls indoors, as the snow of CS2 did not show up when asked in the same way as the rain.

use crate::card::noise;
use crate::config::{err, Res};
use std::io::Write;
use std::path::Path;
use std::process::Stdio;

const SECONDS: u32 = 4;

/// The light of frame `i` of `n`, w x h: 0 where nothing falls.
fn frame(i: u32, n: u32, w: usize, h: usize) -> Vec<u8> {
    let mut out = vec![0u8; w * h];
    let t = i as f32 / n as f32;
    let k = h as f32 / 720.0;
    let mut dot = |x: f32, y: f32, v: f32| {
        if x >= 0.0 && y >= 0.0 && (x as usize) < w && (y as usize) < h {
            let o = &mut out[y as usize * w + x as usize];
            *o = o.saturating_add(v as u8);
        }
    };
    for d in 0..(260 * w / h.max(1) * 9 / 16) as u32 {
        let [x, phase, near, sway] = [0, 1, 2, 3].map(|s| noise(d * 4 + s) / 2.0 + 0.5);
        let near = near * near; // few of them are close
        // whole falls in each loop: the last frame meets the first
        let falls = 1.0 + (near * 1.99).floor();
        let size = 8.0 * k;
        let y = (phase + falls * t).fract() * (h as f32 + 2.0 * size) - size;
        let x = x * w as f32 * 1.2 - w as f32 * 0.1;
        let x = x + (std::f32::consts::TAU * (t + sway)).sin() * 25.0 * k;
        let r = (1.2 + 3.2 * near) * k;
        let m = r.ceil() as i32;
        for (a, b) in (-m..=m).flat_map(|b| (-m..=m).map(move |a| (a as f32, b as f32))) {
            dot(x + a, y + b, 170.0 * (1.0 - (a * a + b * b) / (r * r)).max(0.0));
        }
    }
    out
}

/// Writes the loop into `out`, w x h. Its colors are zero, so adding it changes only the light.
pub fn make(ffmpeg: &Path, w: usize, h: usize, fps: u32, out: &Path) -> Res<()> {
    let failed = || tr!("FFmpeg did not draw the weather.", "O FFmpeg não desenhou o clima.");
    let mut child = crate::post::command(ffmpeg)
        .args(["-v", "error", "-y", "-f", "rawvideo", "-pix_fmt", "yuv420p", "-s", &format!("{w}x{h}"), "-r", &fps.to_string(), "-i", "-", "-c:v", "ffv1"])
        .arg(out).stdin(Stdio::piped()).spawn().map_err(err)?;
    let mut pipe = child.stdin.take().ok_or_else(failed)?;
    for i in 0..SECONDS * fps {
        pipe.write_all(&frame(i, SECONDS * fps, w, h)).map_err(err)?;
        pipe.write_all(&vec![0; w * h / 2]).map_err(err)?;
    }
    drop(pipe);
    if child.wait().map_err(err)?.success() { Ok(()) } else { Err(failed().into()) }
}

#[test]
fn falls_everywhere_and_loops() {
    let [a, b, end] = [0, 60, 240].map(|i| frame(i, 240, 640, 360));
    let lit = a.iter().filter(|v| **v > 0).count();
    let jump = |x: &[u8]| a.iter().zip(x).filter(|(a, b)| a.abs_diff(**b) > 8).count();
    assert!(jump(&end) * 20 < lit && jump(&b) * 2 > lit, "{} {} {lit}", jump(&end), jump(&b));
    assert!((500..60_000).contains(&lit), "{lit}");
    assert!(a.chunks(640 * 120).all(|third| third.iter().any(|v| *v > 0)));
}

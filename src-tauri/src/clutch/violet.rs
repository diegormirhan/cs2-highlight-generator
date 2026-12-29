//! White type with a moving rim. Coordinates and timing follow the 1080p60 motion study.
use super::{part, soft, street, wire_paths, Color, Effect, Res, Shot, Stage};
use std::f32::consts::TAU;
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Style {
    Storm,
    Shatter,
    Wire,
    Count,
    Slice,
    Negative,
    Echo,
    Impact,
    Plasma,
}
use Style::*;
type Point = [f32; 2];

struct Glyph {
    paths: Vec<Vec<Point>>,
    width: f32,
}
fn glyph(c: char) -> Glyph {
    if c == 'x' {
        // Slanted Montserrat cross, in the same coordinate system as the digit plates.
        let cross = [
            (-132, 102),
            (-31, 0),
            (-84, -101),
            (-18, -101),
            (12, -43),
            (69, -101),
            (131, -101),
            (34, -2),
            (90, 101),
            (24, 102),
            (-8, 39),
            (-68, 102),
        ];
        return Glyph {
            paths: vec![cross.map(|(x, y)| [x as f32, y as f32]).to_vec()],
            width: 263.,
        };
    }
    let mut lo = f32::MAX;
    let mut hi = f32::MIN;
    let mut paths: Vec<Vec<_>> = wire_paths(c)
        .iter()
        .map(|path| {
            path.iter()
                .map(|&(x, y)| {
                    let y = 230. - y as f32 * 460. / 1761.;
                    let x = x as f32 * 460. / 1761. - 0.22 * y;
                    lo = lo.min(x);
                    hi = hi.max(x);
                    [x, y]
                })
                .collect()
        })
        .collect();
    for p in paths.iter_mut().flatten() {
        p[0] -= (lo + hi) * 0.5
    }
    Glyph {
        paths,
        width: hi - lo,
    }
}

// Trace the actual perimeter, including counters. Distance rather than vertex index
// keeps the electrical discharge at the same speed on straight and curved edges.
fn trace(path: &[Point], power: &mut [u8], w: usize, j: usize, f: f32, k: f32, wire: bool) {
    let edges = || {
        path.iter().zip(path.iter().cycle().skip(1)).map(|(a, b)| {
            let (x, y) = (b[0] - a[0], b[1] - a[1]);
            (a, x, y, x.hypot(y))
        })
    };
    let length: f32 = edges().map(|e| e.3).sum();
    let mut at = 0.;
    let u = (f - 10. - 5. * j as f32) / [48., 37., 54.][j.min(2)];
    if !wire && !(0.0..1.34).contains(&u) {
        return;
    }
    for (p, dx, dy, len) in edges() {
        let n = (len * 1.6).ceil() as usize;
        for step in 0..n {
            let a = step as f32 / n as f32;
            let q = (at + len * a) / length;
            for sign in [-1., 1.] {
                let (offset, energy) = if wire {
                    let t = (q - f * 0.008 * sign + j as f32 * 0.32) * TAU;
                    let peak = (0.5 + 0.5 * (t * 3.).cos()).powi(4);
                    let jitter = 1.6 * (21. * t + 0.22 * f).sin()
                        + 1.05 * (49. * t - 0.14 * f).sin()
                        + 0.66 * (109. * t).cos();
                    (sign * (5. + 5. * peak + jitter), 0.36 + 0.64 * peak)
                } else {
                    let lag = (u - sign * q + if sign < 0. { 0.5 } else { 0. }).rem_euclid(1.);
                    if lag > 0.23 || lag > u {
                        continue;
                    }
                    let jitter =
                        1.6 * (108. * q + 0.18 * f).sin() + 0.9 * (271. * q + 0.33 * f).sin();
                    (
                        5. + jitter,
                        (1. - soft((u - 1.) / 0.34)) * (1. - lag / 0.23).powi(2),
                    )
                };
                let x = (p[0] + dx * a + dy / len * offset * k).round() as isize;
                let y = (p[1] + dy * a - dx / len * offset * k).round() as isize;
                let radius = (k * if wire { 2.5 } else { 4. + 12. * energy }).ceil() as isize;
                for row in (y - radius).max(0)..=(y + radius).min((power.len() / w) as isize - 1) {
                    for col in (x - radius).max(0)..=(x + radius).min(w as isize - 1) {
                        let dist = ((col - x).pow(2) + (row - y).pow(2)) as f32;
                        let v = part(1. - dist / (radius * radius) as f32).powi(2);
                        let slot = &mut power[row as usize * w + col as usize];
                        *slot = (*slot).max((255. * energy * v) as u8);
                    }
                }
            }
        }
        at += len;
    }
}

// Two chamfer passes give all layers a shared rim without blurring the whole frame.
fn distance(mask: &[u8], w: usize) -> Vec<u8> {
    let mut d: Vec<_> = mask
        .iter()
        .map(|&m| if m > 0 { 0u8 } else { 240 })
        .collect();
    for reverse in [false, true] {
        if reverse {
            d.reverse()
        }
        for i in 0..d.len() {
            let x = i % w;
            if x > 0 {
                d[i] = d[i].min(d[i - 1] + 3)
            }
            if i >= w {
                d[i] = d[i].min(d[i - w] + 3);
                if x > 0 {
                    d[i] = d[i].min(d[i - w - 1] + 4)
                }
                if x + 1 < w {
                    d[i] = d[i].min(d[i - w + 1] + 4)
                }
            }
        }
    }
    d.reverse();
    d
}

pub(super) fn make(s: &Stage, style: Style, color: Color) -> Res<Effect> {
    let count = s
        .label
        .strip_prefix("1x")
        .and_then(|n| n.parse::<usize>().ok())
        .filter(|n| (1..=10).contains(n))
        .ok_or("Invalid clutch")?;
    let letters: Vec<_> = s.label.chars().map(glyph).collect();
    let digits: Vec<_> = if style == Count {
        ('1'..='9').map(glyph).collect()
    } else {
        vec![]
    };
    let width = letters.iter().map(|l| l.width + 3.).sum::<f32>() - 3.;
    let k = (s.h as f32 / 1080.).min(s.w as f32 * 0.81 / (width + 140.));
    let (w, h) = (s.w, s.h);
    Ok(Box::new(move |shot: &mut Shot, t| {
        let f = t * 60.;
        let fade = soft((f + 1.) / 7.) * soft((101. - f) / 13.);
        if fade <= 0. {
            return;
        }
        let enter = 1. - soft(f / 11.);
        let exit = soft((f - 90.) / 11.);
        let drift = soft((f - 17.) / 70.);
        let zoom = if style == Impact {
            1. + 0.52 * (1. - soft(f / 9.))
                + 0.034 * ((f - 9.) * 0.57).sin() * (-0.17 * (f - 9.).abs()).exp()
        } else {
            1.
        };
        let scale = k * 0.96 * (1. + 0.13 * enter + 0.023 * drift + 0.2 * exit) * zoom;
        let spread = 1. + 0.24 * enter + 0.024 * drift + 0.43 * exit;
        let mut mask = vec![0u8; w * h];
        let electric = matches!(style, Wire | Plasma);
        let mut power = if electric { vec![0u8; w * h] } else { vec![] };
        let mut left = -width / 2.;
        let mut shown = usize::MAX;
        if style == Count && count > 1 && f < 30. {
            shown = 1 + (f * (count - 1) as f32 / 30.).floor() as usize;
        }
        for (j, letter) in letters.iter().enumerate() {
            let center = left + letter.width / 2.;
            left += letter.width + 3.;
            let mut x = center * spread * zoom
                + (j as f32 - (letters.len() - 1) as f32 * 0.5)
                    * 95.
                    * (1. - soft((f - j as f32 * 2.) / 13.));
            let mut y = if j == 1 { -64. } else { -46. };
            let mut g = letter;
            if j >= 2 && shown < count {
                if j > 2 {
                    break;
                }
                g = &digits[shown - 1];
                x = (width - g.width) * 0.5;
                let local = (f * (count - 1) as f32 / 30.).fract();
                y -= 62. * (1. - soft(local / 0.4));
            }
            let paths: Vec<Vec<_>> = g
                .paths
                .iter()
                .map(|path| {
                    path.iter()
                        .map(|p| {
                            [
                                w as f32 * 0.5 + k * x + p[0] * scale,
                                h as f32 * 0.5 + k * y + p[1] * scale,
                            ]
                        })
                        .collect()
                })
                .collect();
            street::fill(
                &paths,
                &mut mask,
                w,
                (255. * soft((f - 3. * j as f32 + 1.) / 9.)) as u8,
            );
            if electric {
                for p in &paths {
                    trace(p, &mut power, w, j, f, k, style == Wire)
                }
            }
        }
        let phase = 1. - soft((f - 3.) / 23.) + soft((f - 80.) / 22.);
        let origin = [w as f32 / 2. - 600. * k, h as f32 / 2. - 420. * k];
        let coords = |i: usize| {
            [
                ((i % w) as f32 - origin[0]) / k,
                ((i / w) as f32 - origin[1]) / k,
            ]
        };
        let index = |x: f32, y: f32| {
            let x = (x * k + origin[0]).round() as isize;
            let y = (y * k + origin[1]).round() as isize;
            (x >= 0 && x < w as isize && y >= 0 && y < h as isize)
                .then(|| y as usize * w + x as usize)
        };
        if style == Shatter && (phase > 0. || f < 34.) {
            let mut pieces = vec![0u8; mask.len()];
            for (i, &a) in mask.iter().enumerate() {
                if a == 0 {
                    continue;
                }
                let [x, y] = coords(i);
                let n =
                    ((x + 0.46 * y) / 149.).trunc() + 9. * ((y - 0.15 * x + 220.) / 173.).trunc();
                let q =
                    1. - soft((f - 2. - n % 7.) / (16. + n % 12.)) + soft((f - 82. + n % 4.) / 22.);
                if let Some(to) = index(
                    x + (n * 19.).sin() * 116. * q,
                    y + (n * 7.).cos() * 169. * q,
                ) {
                    pieces[to] = pieces[to].max(a)
                }
            }
            mask = pieces;
        }
        let cut = |x: f32, y: f32| y + 0.38 * x - 583.;
        let bolt = |y: f32| {
            590. + 0.24 * (400. - y)
                + 26. * (y * 0.022).sin()
                + 7. * (y * 0.13).sin()
                + 2. * (y * 0.51 + f).sin()
        };
        if style == Slice {
            let source = mask.clone();
            let shift = 105. * phase + 12. * (-((f - 36.) / 13.).powi(2)).exp();
            for (i, m) in mask.iter_mut().enumerate() {
                let [x, y] = coords(i);
                let c = cut(x, y);
                let by = shift * c.signum();
                *m = index(x - by, y + by * 0.38)
                    .map_or(0, |j| (source[j] as f32 * soft((c.abs() - 2.) / 3.)) as u8);
            }
        }
        let dist = distance(&mask, w);
        let unit = 1. / (3. * k);
        let echoes = [1., 2., 3., 4.].map(|j| {
            (
                j * (12. + 42. * phase),
                j * (9. + 13. * phase),
                (1. - j * 0.16) * (0.4 + 0.6 * (0.06 * f - j * 0.45).cos().powi(2)),
            )
        });
        for (i, p) in shot.px.iter_mut().enumerate() {
            let gain = shot.clear[i] * fade;
            if gain == 0. {
                continue;
            }
            let [x, y] = coords(i);
            let d = dist[i] as f32 * unit;
            if d > 25. && matches!(style, Wire | Plasma | Shatter | Count) {
                for channel in p {
                    *channel *= 1. - 0.46 * gain;
                }
                continue;
            }
            let face = mask[i] as f32 / 255.;
            let mut energy = 0.;
            let mut reveal = 1.;
            let mut negative = false;
            match style {
                Storm if f < 22. => {
                    let offset = (x - bolt(y)).abs();
                    energy = (-offset / 4.).exp()
                        * soft((f * 91. - y) / 80.)
                        * (1. - soft((f - 10.) / 9.));
                    reveal = soft((f * 45. - offset) / 42.);
                }
                Slice => {
                    let c = cut(x, y).abs();
                    energy = (-c / 3. - ((x - f * 38. + 550.) / 265.).powi(2)).exp();
                    reveal = soft(c / 3.);
                }
                Negative => {
                    negative = (x + 0.34 * y - f * 22. + 250.).abs() < 124.;
                    if negative && (6.0..12.).contains(&d) {
                        energy = 0.85
                    }
                }
                Echo => {
                    for (dx, dy, a) in echoes {
                        if let Some(j) = index(x + dx, y - dy) {
                            if dist[j] > 0 && dist[j] as f32 * unit <= 3.5 {
                                energy += a
                            }
                        }
                    }
                }
                Impact if f < 24. => {
                    let r = (x - 600.).hypot(y - 369.);
                    energy =
                        (-(r - 37. * (f - 6.)).abs() / 5.).exp() * (1. - soft((f - 12.) / 12.));
                }
                Wire | Plasma => energy = power[i] as f32 / 255.,
                _ => (),
            }
            let rim = if d > 0. { part((6. - d) * k + 0.5) } else { 0. };
            let line = if style == Wire {
                0.
            } else {
                part(1.3 - (d - 10.5).abs() * k)
            };
            let halo = part(1. - d / 24.).powi(3);
            if !electric && rim > 0. {
                energy += rim * (-((x + 0.44 * y - f * 19. - 12.) / 73.).powi(2)).exp()
            }
            let light = (rim * 0.81 + line * 0.55 + halo * 0.28 + energy) * reveal;
            let shade = 1. - reveal * (0.7 * part((9. - d) * k) + 0.25 * halo);
            for c in 0..3 {
                let base = if negative {
                    255. - p[c] * 0.54
                } else {
                    p[c] * 0.54
                };
                let under = base * shade + color[c] * light + energy * energy * 175.;
                let out = under + (255. - under) * face * reveal;
                p[c] += (out - p[c]) * gain;
            }
        }
    }))
}

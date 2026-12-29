//! A clutch title standing on the floor, seen from the moving player.
use super::{hit, part, settle, soft, unit, wire_paths, Effect, Res, Stage, HEAVY};
use std::path::Path;

type V = [f32; 3];
type P = [f32; 2];

#[derive(Clone)]
pub struct Scene {
    camera: Vec<(f32, [f32; 5])>,
    origin: V,
    right: P,
    height: f32,
    wall: Option<f32>,
}

impl Scene {
    pub fn read(demo: &Path, map: &str, clip: &crate::post::Clip) -> Option<Self> {
        let (start, slot) = clip.pov?;
        let at = clip.card_at()?;
        if clip.cine.is_some_and(|end| at < end) {
            return None;
        }
        let hz = f64::from(crate::demo::TICKRATE);
        let first = start + (at * hz).floor() as i32;
        let ticks = (first..=first + (hz * crate::post::CARD).ceil() as i32 + 2).collect();
        let (ticks, path) = crate::cine::tracks(demo, ticks).ok()?.remove(&i64::from(slot))?;
        let beginning = clip.shown(at);
        let camera: Vec<_> = ticks
            .into_iter()
            .zip(path)
            .map(|(tick, mut p)| {
                p[2] += crate::cine::EYE;
                (
                    (clip.shown((tick - f64::from(start)) / hz) - beginning) as f32,
                    p.map(|v| v as f32),
                )
            })
            .collect();
        if camera.len() < 2 {
            return None;
        }
        let [x, y, z, _, yaw] = camera[camera.len() / 2].1;
        let (sn, cs) = yaw.to_radians().sin_cos();
        let right = [sn, -cs];
        let walls = crate::cams::walls_of(map)?;
        let eye = [x, y, z].map(f64::from);
        let ray = |a: V, b: V| {
            walls
                .hits(&a.map(f64::from), &b.map(f64::from))
                .first()
                .copied()
                .map(|t| t as f32)
        };
        let distance = ray([x, y, z], [x + cs * 400., y + sn * 400., z]).map_or(310., |t| (400. * t - 15.).min(310.));
        if distance < 110. {
            return None;
        }
        let (ox, oy) = (x + cs * distance, y + sn * distance);
        let ground = z - 200. * ray([ox, oy, z], [ox, oy, z - 200.])?;
        let height = (distance * 0.68).min((z - ground) * 3.5);
        if height < 60. || !walls.clear(&eye, &[ox, oy, ground + height * 0.45].map(f64::from)) {
            return None;
        }
        let wall = ray([ox, oy, ground + 20.], [ox - 220. * sn, oy + 220. * cs, ground + 20.])
            .map(|t| t * 220.)
            .filter(|&d| d > height * 0.77);
        Some(Self {
            camera,
            origin: [ox, oy, ground],
            right,
            height,
            wall,
        })
    }

    fn camera(&self, t: f32) -> [f32; 5] {
        let i = self.camera.partition_point(|p| p.0 < t);
        if i == 0 {
            return self.camera[0].1;
        }
        if i == self.camera.len() {
            return self.camera[i - 1].1;
        }
        let ((ta, a), (tb, b)) = (self.camera[i - 1], self.camera[i]);
        let q = part((t - ta) / (tb - ta).max(0.00001));
        std::array::from_fn(|j| {
            let d = b[j] - a[j];
            a[j] + q * if j == 4 { (d + 180.).rem_euclid(360.) - 180. } else { d }
        })
    }
}

// Even-odd scan conversion preserves the holes of 4, 6, 8 and 9.
pub(super) fn fill(polygon: &[Vec<P>], pixels: &mut [u8], w: usize, shade: u8) {
    let h = pixels.len() / w;
    let (mut top, mut bottom) = (h, 0);
    for p in polygon.iter().flatten() {
        top = top.min(p[1] as usize);
        bottom = bottom.max(p[1].ceil() as usize);
    }
    let mut cuts = Vec::new();
    for y in top..bottom.min(h) {
        let v = y as f32 + 0.5;
        cuts.clear();
        for path in polygon {
            let mut a = path[path.len() - 1];
            for &b in path {
                if (a[1] > v) != (b[1] > v) {
                    cuts.push(((a[0] + (b[0] - a[0]) * (v - a[1]) / (b[1] - a[1]) + 0.5) as usize).min(w));
                }
                a = b;
            }
        }
        cuts.sort_unstable();
        for pair in cuts.chunks_exact(2) {
            pixels[y * w + pair[0]..y * w + pair[1]].fill(shade)
        }
    }
}

const LAND: [f32; 4] = [0.083, 0.167, 0.267, 0.305];
const BLOWS: [(f32, f32, f32); 4] = [(0.667, 14., 20.), (1.017, 26., 24.), (1.35, 112., 18.), (1.467, 216., 29.)];

fn pose(i: usize, t: f32) -> (f32, f32) {
    let s = t - LAND[i];
    let lean = [-0.05, 0.06, -0.045, 0.04][i];
    if s < 0. {
        return (420. * (1. - part(1. + s / 0.085).powf(1.5)), lean);
    }
    let (mut h, mut a) = (0., lean * (-s * 13.).exp() * (s * 34.).cos());
    for (j, &land) in LAND.iter().enumerate().take(3).skip(i + 1) {
        let r = t - land;
        if r > 0. {
            h += ((if j == 1 { 4. } else { 9. }) * (-r * 11.).exp() * (r * 30.).sin()).max(0.);
            a += if (i + j) % 2 == 1 { 0.018 } else { -0.016 } * (-r * 11.).exp() * (r * 30.).sin();
        }
    }
    let mut before = 0.;
    for (j, &(at, depth, _)) in BLOWS.iter().enumerate() {
        h -= (depth - before) * part(1. + (t - at) / 0.05).powi(2);
        before = depth;
        if t >= at {
            a += [0.022, -0.018, 0.026][(i + j) % 3] * hit(t, at, 13.) * ((t - at) * 40.).cos();
            if j == 2 {
                a += [-0.022, 0.012, 0.028][i % 3]
            }
        }
    }
    (h, a)
}

pub(super) fn make(s: &Stage) -> Res<Effect> {
    // A replay without its demo still gets the animation, with a fixed camera.
    let scene = s.scene.cloned().unwrap_or_else(|| Scene {
        camera: vec![(0., [0., 0., 64., 0., 0.])],
        origin: [326., 0., 0.],
        right: [0., -1.],
        height: 208.,
        wall: None,
    });
    let (w, h) = (s.w, s.h);
    let k = unit(w, h);
    let width = |c: char| 430. * HEAVY.steps[c.to_digit(10).unwrap_or(10) as usize];
    let total = s.label.chars().map(width).sum::<f32>() + 26. * (s.label.len() - 1) as f32;
    let mut left = -total / 2.;
    let letters: Vec<Vec<Vec<P>>> = s
        .label
        .chars()
        .take(4)
        .map(|c| {
            let contours = wire_paths(c)
                .iter()
                .map(|path| {
                    path.iter()
                        .map(|&(x, y)| {
                            [
                                (left + x as f32 * 430. / 2048.) / (430. * HEAVY.cap),
                                y as f32 / (2048. * HEAVY.cap),
                            ]
                        })
                        .collect()
                })
                .collect();
            left += width(c) + 26.;
            contours
        })
        .collect();
    let knocks: Vec<_> = LAND
        .iter()
        .copied()
        .zip([9., 16., 33., 16.])
        .take(letters.len())
        .chain(BLOWS.map(|(t, _, amp)| (t, amp)))
        .collect();
    Ok(Box::new(move |shot, t| {
        let [x, y, z, pitch, yaw] = scene.camera(t);
        let [rx, ry] = scene.right;
        let [ox, oy, oz] = scene.origin;
        let (sn, cs) = yaw.to_radians().sin_cos();
        let (sp, cp) = pitch.to_radians().sin_cos();
        let (cx, cy) = (w as f32 * 0.5, h as f32 * 0.5);
        let fx = cx;
        let fy = (h as f32 / 1.5).min(cx * 0.75);
        let project = |u: f32, d: f32, v: f32| {
            let (a, b, c) = (ox + rx * u - ry * d - x, oy + ry * u + rx * d - y, oz + v - z);
            let forward = a * cs + b * sn;
            let depth = (forward * cp - c * sp).max(4.);
            [cx + fx * (a * sn - b * cs) / depth, cy - fy * (c * cp + forward * sp) / depth]
        };
        let base = project(0., 0., 0.);
        let size = scene
            .height
            .min(1.72 * ((ox - x) * cs + (oy - y) * sn).max(4.) * 430. * HEAVY.cap / total);
        let scale = size / 208.;
        let fast = knocks.iter().any(|&(at, _)| t > at - 0.085 && t < at + 0.02);
        let n = if fast { 16 } else { 1 };
        let mut mask = vec![0u8; w * h];
        let mut image = vec![[0f32; 3]; w * h];
        for sample in 0..n {
            let u = t - 0.0075 * sample as f32 / n as f32;
            let mut fronts = Vec::new();
            let mut sides = Vec::new();
            mask.fill(0);
            for (i, letter) in letters.iter().enumerate() {
                if u < LAND[i] - 0.085 {
                    continue;
                }
                let (lift, angle) = pose(i, u);
                let (s, c) = angle.sin_cos();
                let pivot = letter
                    .iter()
                    .flatten()
                    .filter(|p| p[1] < 0.02)
                    .map(|p| p[0])
                    .reduce(if angle < 0. { f32::max } else { f32::min })
                    .unwrap_or(0.);
                let mut front = Vec::new();
                let mut shadow = Vec::new();
                for path in letter {
                    let points: Vec<_> = path
                        .iter()
                        .map(|p| {
                            [
                                size * (pivot + (p[0] - pivot) * c - p[1] * s),
                                (size * ((p[0] - pivot) * s + p[1] * c) + lift * scale).max(0.),
                            ]
                        })
                        .collect();
                    if points.iter().all(|p| p[1] < 0.01) {
                        continue;
                    }
                    let face: Vec<_> = points.iter().map(|p| project(p[0], 0., p[1])).collect();
                    shadow.push(
                        points
                            .iter()
                            .map(|&[a, b]| {
                                let span = scene.wall.map_or(b / 1.75, |d| (a + d).max(0.).min(b / 1.75));
                                project(a - span, span * 0.25, b - span * 1.75)
                            })
                            .collect(),
                    );
                    for j in 0..points.len() {
                        let l = (j + 1) % points.len();
                        let ([a, b], [q, r]) = (points[j], points[l]);
                        let (dx, dy) = (q - a, r - b);
                        let len = dx.hypot(dy);
                        if len < 0.001 || b + r <= 0. {
                            continue;
                        }
                        let normal = [-dy / len, dx / len];
                        if normal[0] * ((x - ox) * rx + (y - oy) * ry - a) + normal[1] * (z - oz - b) <= 0. {
                            continue;
                        }
                        let color = normal[0].powi(2) * if normal[0] > 0. { 62. } else { 40. }
                            + normal[1].powi(2) * if normal[1] > 0. { 84. } else { 30. };
                        sides.push((
                            vec![face[j], face[l], project(q, 10. * scale, r), project(a, 10. * scale, b)],
                            color as u8,
                        ));
                    }
                    front.push(face);
                }
                fill(&shadow, &mut mask, w, 1);
                fronts.push(front);
            }
            for (side, c) in sides {
                fill(&[side], &mut mask, w, c)
            }
            for face in fronts {
                fill(&face, &mut mask, w, 250)
            }
            for (p, &m) in image.iter_mut().zip(&mask) {
                if m == 1 {
                    p[0] += 1.
                } else if m > 1 {
                    p[1] += 1.;
                    p[2] += m as f32
                }
            }
        }
        let d = part((t - LAND[0] + 0.034) / 0.034) * (1. - settle((t - 1.467) / 0.13));
        let mut floor = vec![0f32; w * h];
        for (i, &(at, amp)) in knocks.iter().enumerate() {
            let age = t - at;
            if !(0.0..0.4).contains(&age) {
                continue;
            }
            let center = |j: usize| {
                let path = &letters[j][0];
                project(size * path.iter().map(|p| p[0]).sum::<f32>() / path.len() as f32, 0., 0.)[0]
            };
            let (lo, hi) = if i < letters.len() {
                (center(i), center(i))
            } else {
                (center(0), center(letters.len() - 1))
            };
            let radius = 1500. * age;
            for row in (base[1] as usize)..h {
                let dy = row as f32 - base[1];
                if dy > (radius + 180.) * 0.3 * k {
                    break;
                }
                for col in 0..w {
                    let px = col as f32;
                    let dist = (lo - px).max(px - hi).max(0.).hypot(dy / 0.3) / k;
                    let j = row * w + col;
                    floor[j] += amp
                        * 0.5
                        * k
                        * (-((dist - radius) / 62.).powi(2) - age * 6.).exp()
                        * part(dy / (8. * k))
                        * part((0.87 - px / w as f32) / 0.05)
                        * shot.clear[j];
                }
            }
        }
        for (i, p) in shot.px.iter_mut().enumerate() {
            let shadow = image[i][0] / n as f32 * shot.clear[i] * part((p.iter().sum::<f32>() / 3. - 120.) / 45.);
            // A brief violet reflection follows the existing ground ripple.
            let reflection = part(floor[i] / (9. * k)) * d;
            for j in 0..3 {
                p[j] *= 1. - shadow * [0.5, 0.46, 0.38][j];
                p[j] += [36., 12., 72.][j] * reflection;
            }
        }
        if floor.iter().any(|v| *v > 0.2) {
            shot.warp(|a, b| (a, b + floor[b as usize * w + a as usize]))
        }
        shot.grade(d, 0.24, 0.45);
        // Light rises from the contact point on each hit, in the same perspective as the slabs.
        let impact = knocks.iter().map(|&(at, _)| hit(t, at, 10.)).sum::<f32>().min(1.);
        let radius = (4. * k).round().max(1.) as usize;
        for (i, p) in shot.px.iter_mut().enumerate() {
            if image[i][1] == 0. { continue }
            let gain = shot.clear[i] / n as f32;
            let height = (base[1] - (i / w) as f32) / (k * 300.);
            let light = part(1. - height.abs()) * impact;
            let core = part(super::interior(w, h, i, radius, |j| image[j][2]) / image[i][2]);
            for j in 0..3 {
                let rim = super::VIOLET[j] + [65., 110., 0.][j] * light;
                let color = rim + (super::IVORY[j] - rim) * core;
                p[j] = p[j] * (1. - image[i][1] * gain) + image[i][2] * gain * color / 250.;
            }
        }
        let fade = 1. - soft((t - 1.58) / 0.11);
        let (mut roll, mut kick) = (0., 0.);
        for &(at, amp) in &knocks {
            let v = amp * hit(t, at, 12.) * fade;
            roll += v * ((t - at) * 58.).cos();
            kick += v;
        }
        if kick >= 0.15 {
            let zoom = 1. - kick * 2.4 / 720.;
            let mid = h as f32 * 0.47;
            let q = roll * 0.8 / 900.;
            shot.warp(|a, b| {
                (
                    zoom * (a - cx - q * (b - mid)) + cx + 0.25 * roll * k,
                    zoom * (b - mid + q * (a - cx)) + mid - roll * k,
                )
            });
        }
    }))
}

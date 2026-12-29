//! Understands a song (hits, beats, bars, sections, drops) and fits the plays to it, before they are recorded.
//!
//! The map: hits come from the spectral flux of 40 bands (SuperFlux), beats from dynamic programming (Ellis, 2007), bars
//! and sections from how much the sound changes around each beat (Foote's novelty), drops from the sections that get
//! louder. The fit: dynamic programming over every beat of the song a clip could start on.
use crate::config::{err, Res};
use crate::post::{command, freeze_part, Clip, EASE, FREEZE};
use std::f64::consts::{LN_2, TAU};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const RATE: usize = 25600;
const HOP: usize = 256; // 10 ms
const SIZE: usize = 1024;
const BANDS: usize = 40;
const BASS: usize = 8; // the first bands, up to 120 Hz
/// How much the time between two kills may be stretched or shortened.
const BEND: f64 = 0.15;

/// A song: where everything in it happens.
pub struct Music {
    pub path: PathBuf,
    pub gain: f64, // dB that bring it to the level of the others
    pub bpm: f64,
    pub length: f64,
    sum: Vec<f64>, // running sum, each 10 ms, of how full the song sounds: from 0 (quietest parts) to 1
    grid: Vec<(f64, Beat)>, // where a cut may fall
    hits: Vec<(f64, f64)>,  // where a kill may fall: (second, how good it is)
    pub drops: Vec<f64>,
    main: Option<f64>, // the drop the best round comes with: the first of the strongest, not the beat coming in
}

#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
enum Beat { Half, Beat, Bar, Section }

/// Radix-2 FFT. The input is already in bit-reversed order. Reuse the
/// rotations for every pair of frames instead of allocating at each split.
fn fft(x: &mut [(f64, f64); SIZE]) {
    static ROOTS: std::sync::LazyLock<[(f64, f64); SIZE / 2]> = std::sync::LazyLock::new(||
        std::array::from_fn(|k| (-TAU * k as f64 / SIZE as f64).sin_cos()));
    let roots = &*ROOTS;
    for stage in 1..=SIZE.ilog2() {
        let n = 1 << stage;
        for block in x.chunks_exact_mut(n) {
            let (even, odd) = block.split_at_mut(n / 2);
            for (k, (a, b)) in even.iter_mut().zip(odd).enumerate() {
                let (sin, cos) = roots[k * (SIZE / n)];
                let o = (b.0 * cos - b.1 * sin, b.0 * sin + b.1 * cos);
                *b = (a.0 - o.0, a.1 - o.1);
                *a = (a.0 + o.0, a.1 + o.1);
            }
        }
    }
}

/// Power of each band, each 10 ms.
fn bands<T: Copy + Sync>(pcm: &[T], sample: impl Fn(T) -> f64 + Sync) -> Vec<[f64; BANDS]> {
    let edge = |b: usize| (30.0 * (11000.0f64 / 30.0).powf(b as f64 / BANDS as f64) * SIZE as f64 / RATE as f64) as usize;
    // low bands are narrower than a bin: each has at least one of its own
    let mut edges = vec![1];
    for b in 1..=BANDS { edges.push(edge(b).max(edges[b - 1] + 1)) }
    let window: Vec<f64> = (0..SIZE).map(|i| 0.5 - 0.5 * (TAU * i as f64 / SIZE as f64).cos()).collect();
    let work = |start: usize, frames: &mut [[f64; BANDS]]| {
        // two real frames in one transform
        for (pair, dest) in frames.chunks_mut(2).enumerate() {
            let f = start + pair * 2;
            let at = |f: usize, i: usize| pcm.get((f * HOP + i).wrapping_sub(SIZE / 2)).copied().map_or(0.0, &sample) * window[i];
            let mut x = std::array::from_fn(|k| {
                let i = k.reverse_bits() >> (usize::BITS - SIZE.ilog2());
                (at(f, i), at(f + 1, i))
            });
            fft(&mut x);
            let mut out = [[0.0; BANDS]; 2];
            for b in 0..BANDS {
                for k in edges[b]..edges[b + 1] {
                    let (a, c) = (x[k], x[SIZE - k]);
                    out[0][b] += ((a.0 + c.0).powi(2) + (a.1 - c.1).powi(2)) / 4.0;
                    out[1][b] += ((a.1 + c.1).powi(2) + (a.0 - c.0).powi(2)) / 4.0;
                }
            }
            dest.copy_from_slice(&out[..dest.len()]);
        }
    };
    let total = pcm.len() / HOP;
    let part = (total / 8 + 2) & !1;
    // Each worker fills its own part of the final matrix, with no temporary matrices to join.
    let mut power = vec![[0.0; BANDS]; total];
    std::thread::scope(|s| {
        for (i, frames) in power.chunks_mut(part).enumerate() {
            let work = &work;
            s.spawn(move || work(i * part, frames));
        }
    });
    power
}

/// Beats per minute: the pace at which the hits repeat, the usual ones first when double and half fit as well.
fn tempo(hits: &[f64]) -> f64 {
    let mean = hits.iter().sum::<f64>() / hits.len() as f64;
    let repeat: Vec<f64> = (0..400.min(hits.len())).map(|lag| hits.iter().zip(&hits[lag..]).map(|(a, b)| (a - mean) * (b - mean)).sum()).collect();
    let at = |lag: f64| { let i = lag as usize; repeat.get(i + 1).map_or(0.0, |b| repeat[i] + (b - repeat[i]) * lag.fract()) };
    let score = |bpm: f64| {
        let lag = 6000.0 / bpm;
        (1..=4).map(|m| at(lag * m as f64)).sum::<f64>() * (-0.5 * ((bpm / 125.0).ln() / LN_2 / 0.8).powi(2)).exp()
    };
    (280..720).map(|b| b as f64 / 4.0).max_by(|a, b| score(*a).total_cmp(&score(*b))).unwrap()
}

/// Indexes of the beats: on the hits, and as evenly apart as `bpm` asks.
fn beats(hits: &[f64], bpm: f64) -> Vec<usize> {
    let (n, gap) = (hits.len(), 6000.0 / bpm);
    let spread = (hits.iter().map(|h| h * h).sum::<f64>() / n as f64).sqrt().max(1e-9);
    let cost: Vec<f64> = (0..(gap * 2.0) as usize + 1).map(|d| 400.0 * ((d.max(1) as f64 / gap).ln()).powi(2)).collect();
    let (mut total, mut before) = (vec![0.0; n], vec![usize::MAX; n]);
    for i in 0..n {
        let near = hits[i].max(0.5 * hits[i.saturating_sub(1)]).max(0.5 * hits[(i + 1).min(n - 1)]) / spread;
        for d in (gap / 2.0) as usize..cost.len().min(i + 1) {
            let t = total[i - d] - cost[d];
            if t > total[i] { (total[i], before[i]) = (t, i - d) }
        }
        total[i] += near;
    }
    let mut at = (n.saturating_sub(gap as usize + 1)..n).max_by(|a, b| total[*a].total_cmp(&total[*b])).unwrap_or(0);
    let mut out = vec![];
    while at != usize::MAX {
        out.push(at);
        at = before[at];
    }
    out.reverse();
    out
}

/// How much the song changes at each beat, comparing the `half` beats before it with the ones after.
fn novelty(beats: &[[f64; BANDS]], half: usize) -> Vec<f64> {
    let n = beats.len();
    // Adjacent windows share almost every pair. Only store the narrow
    // diagonal used by these windows, keeping the original summation order.
    let stride = 2 * half;
    let mut pairs = vec![1.0; stride * n];
    for a in 0..n {
        for b in a + 1..(a + stride).min(n) {
            let distance = beats[a].iter().zip(&beats[b]).map(|(x, y)| (x - y).powi(2)).sum::<f64>();
            pairs[a * stride + b - a] = (-distance / BANDS as f64).exp();
        }
    }
    let like = |a: usize, b: usize| pairs[a.min(b) * stride + a.abs_diff(b)];
    (0..n).map(|i| {
        let h = half.min(i).min(n - i);
        if h < half.min(4) {
            return 0.0;
        }
        let mean = |a: std::ops::Range<usize>, b: std::ops::Range<usize>| {
            let all = (a.len() * b.len()) as f64;
            a.map(|x| b.clone().map(|y| like(x, y)).sum::<f64>()).sum::<f64>() / all
        };
        ((mean(i - h..i, i - h..i) + mean(i..i + h, i..i + h)) / 2.0 - mean(i - h..i, i..i + h)).max(0.0)
    }).collect()
}

impl Music {
    /// The last song stays in memory until it changes on disk.
    pub fn cached(ffmpeg: &Path, path: &str) -> Res<Option<Arc<Self>>> {
        static LAST: crate::file_cache::FileCache<Arc<Music>> = Mutex::new(Vec::new());
        if path.is_empty() {
            return Ok(None);
        }
        let path = Path::new(path);
        crate::file_cache::cached(&LAST, 1, path, &ffmpeg.to_string_lossy(), || Self::load(ffmpeg, path).map(Arc::new)).map(Some)
    }

    pub fn load(ffmpeg: &Path, path: &Path) -> Res<Self> {
        let pcm = command(ffmpeg)
            .args(["-v", "error", "-t", "600", "-i"])
            .arg(path)
            .args(["-vn", "-ac", "1", "-ar", &RATE.to_string(), "-f", "s16le", "-"])
            .output()
            .map_err(err)?
            .stdout;
        if pcm.len() < RATE * 2 * 5 {
            return Err(t!("Could not read the song {}. Choose another one.", "Não consegui ler a música {}. Escolha outra.", path.display()));
        }
        Ok(Self::from_s16le(path, &pcm))
    }

    fn from_s16le(path: &Path, pcm: &[u8]) -> Self {
        // Decode directly from FFmpeg's buffer instead of keeping a second copy in f64.
        Self::of(path, pcm.as_chunks::<2>().0, |x| i16::from_le_bytes(x) as f64 / 32768.0)
    }

    fn of<T: Copy + Sync>(path: &Path, pcm: &[T], sample: impl Fn(T) -> f64 + Sync) -> Self {
        let power = bands(pcm, &sample);
        let n = power.len();
        let mut mean = [1e-9; BANDS];
        for p in &power { for b in 0..BANDS { mean[b] += p[b] / n as f64 } }
        // Save the loudness first so the raw bands can be normalized in place.
        let sum = {
            let full: Vec<f64> = power.iter().map(|p| {
                let l = p.iter().sum::<f64>();
                (1e-5 + l * (1.0 + p[..BASS].iter().sum::<f64>() / (l + 1e-9))).ln()
            }).collect();
            levels(&full)
        };
        let mut heard = power;
        for p in &mut heard { for b in 0..BANDS { p[b] = (1.0 + 10.0 * p[b] / mean[b]).ln() } }
        // Louder than 20 ms ago, in the band or the ones beside it: a voice that slides is no hit. The bass counts more.
        let flux: Vec<f64> = (0..n).map(|i| {
            let old = &heard[i.saturating_sub(2)];
            (0..BANDS).map(|b| {
                let was = old[b.saturating_sub(1)..(b + 2).min(BANDS)].iter().copied().fold(0.0, f64::max);
                (heard[i][b] - was).max(0.0) * if b < BASS { 2.0 } else { 1.0 }
            }).sum()
        }).collect();

        let mut all = flux.clone();
        all.sort_by(f64::total_cmp);
        let strong = all[n * 99 / 100].max(1e-9);
        let bpm = tempo(&flux);
        let mut beat = beats(&flux, bpm);
        if bpm < 100.0 {
            // Understood at half its pace, the beats may be on the snares: the bass drum says which ones to take.
            let kick = |i: usize| (i.saturating_sub(3)..(i + 4).min(n)).map(|i| (0..BASS).map(|b| (heard[i][b] - heard[i.saturating_sub(2)][b]).max(0.0)).sum::<f64>()).fold(0.0, f64::max);
            let between: Vec<usize> = beat.windows(2).map(|w| (w[0] + w[1]) / 2).collect();
            let sum = |v: &[usize]| v.iter().map(|i| kick(*i)).sum::<f64>();
            if sum(&between) > 1.15 * sum(&beat) { beat = between }
        }
        let low = levels(&heard.iter().map(|h| h[..BASS].iter().sum::<f64>()).collect::<Vec<_>>());

        // A drop: everything, or the bass alone, comes back at once after two bars, one, or a short silence without it.
        let (seconds, bar) = (|i: usize| i as f64 * HOP as f64 / RATE as f64, 240.0 / bpm);
        let jump = |i: usize| {
            let t = seconds(beat[i]);
            let (after, deep) = (level(&sum, t, t + 2.0 * bar), level(&low, t, t + 2.0 * bar));
            if i < 4 || after < 0.55 || deep < 0.5 { return 0.0 }
            let quiet = |long: f64| after - level(&sum, t - long * bar, t - 0.05);
            [quiet(2.0), deep - level(&low, t - 2.0 * bar, t - 0.05), 0.9 * quiet(1.0), 0.75 * quiet(0.5)].into_iter().fold(0.0, f64::max)
        };
        let jumps: Vec<f64> = (0..beat.len()).map(jump).collect();
        // Each beat as a picture of its sound, to see where the song changes.
        let mut look: Vec<[f64; BANDS]> = beat.iter().enumerate().map(|(i, &a)| {
            let b = beat.get(i + 1).copied().unwrap_or(n).max(a + 1).min(n);
            std::array::from_fn(|k| heard[a.min(b - 1)..b].iter().map(|h| h[k]).sum::<f64>() / (b - a).max(1) as f64)
        }).collect();
        drop(heard);
        for k in 0..BANDS {
            let m = look.iter().map(|l| l[k]).sum::<f64>() / look.len() as f64;
            let d = (look.iter().map(|l| (l[k] - m).powi(2)).sum::<f64>() / look.len() as f64).sqrt().max(1e-6);
            look.iter_mut().for_each(|l| l[k] = (l[k] - m) / d);
        }
        let (near, far) = (novelty(&look, 4), novelty(&look, 16));
        let m = far.iter().sum::<f64>() / far.len() as f64;
        let d = (far.iter().map(|f| (f - m).powi(2)).sum::<f64>() / far.len() as f64).sqrt();
        let (mut drop, mut power) = (vec![0.0; beat.len()], vec![0.0; beat.len()]);
        for i in 0..beat.len() {
            let around = |r: usize| i.saturating_sub(r)..(i + r + 1).min(beat.len());
            let changes = far[around(3)].iter().any(|f| *f > m + d);
            if jumps[i] < if changes { 0.25 } else { 0.42 } || jumps[around(12)].iter().any(|j| *j > jumps[i]) {
                continue;
            }
            // On the very beat where it comes back: the largest step between a beat and the next.
            let step = |i: &usize| {
                let (t, long) = (seconds(beat[*i]), bar / 4.0);
                [&sum, &low].map(|s| level(s, t, t + long) - level(s, t - long, t - 0.03)).iter().sum::<f64>() + flux[beat[*i]] / strong * 0.3
            };
            let most = around(4).map(|i| step(&i)).fold(0.0, f64::max);
            let at = around(4).find(|i| step(i) >= 0.65 * most).unwrap(); // the first one: a pumping bass comes back at every beat
            (drop[at], power[at]) = ((jumps[i] * 1.3).min(1.0), jumps[i]);
        }
        // Bars of four: sections and chords change on their first beat.
        let phase = (0..4).max_by(|a, b| {
            let of = |p: usize| (p..look.len()).step_by(4).map(|i| near[i] + 3.0 * far[i].powi(2) + drop[i]).sum::<f64>() / ((look.len() - p) as f64 / 4.0);
            of(*a).total_cmp(&of(*b))
        }).unwrap();
        let mut sections: Vec<usize> = (phase..beat.len()).step_by(4)
            .filter(|&i| far[i] > m + 0.5 * d && far[i.saturating_sub(8)..(i + 9).min(far.len())].iter().all(|f| *f <= far[i] + 1e-12 || (far[i] - f).abs() < 0.02 * far[i]))
            .collect();
        sections.retain(|s| (s.saturating_sub(6)..s + 7).all(|i| drop.get(i).is_none_or(|d| *d == 0.0)));
        sections.extend((0..beat.len()).filter(|i| drop[*i] > 0.0));

        let mut me = Self {
            path: path.into(), gain: 0.0, bpm, length: pcm.len() as f64 / RATE as f64, sum, grid: vec![], hits: vec![], drops: vec![], main: None,
        };
        let mut sorted: Vec<f64> = pcm.chunks(HOP).map(|c| c.iter().copied().map(&sample).map(|x| x * x).sum::<f64>() / c.len() as f64).collect();
        sorted.sort_by(f64::total_cmp);
        let top = &sorted[sorted.len() / 2..];
        me.gain = (-17.0 - 10.0 * (1e-6 + top.iter().sum::<f64>() / top.len() as f64).log10()).clamp(-20.0, 12.0);

        me.drops = (0..beat.len()).filter(|i| drop[*i] > 0.0).map(|i| seconds(beat[i])).collect();
        let strongest = power.iter().copied().fold(0.0, f64::max);
        me.main = (0..beat.len()).find(|i| power[*i] > 0.0 && power[*i] >= 0.85 * strongest).map(|i| seconds(beat[i]));
        // What is heard there, against the loudest of the 4 s around it: a soft part has its hits too.
        let strength: Vec<f64> = (0..n).map(|i| flux[i] / flux[i.saturating_sub(200)..(i + 200).min(n)].iter().copied().fold(strong * 0.5, f64::max)).collect();
        let peak = |i: usize, r: usize| (i.saturating_sub(r)..(i + r + 1).min(n)).max_by(|a, b| strength[*a].total_cmp(&strength[*b])).unwrap_or(i.min(n - 1));
        let mut taken = vec![false; n];
        for (i, &b) in beat.iter().enumerate() {
            let kind = if sections.contains(&i) { Beat::Section } else if i % 4 == phase { Beat::Bar } else { Beat::Beat };
            let next = beat.get(i + 1).copied();
            for (at, kind, drop) in std::iter::once((b, kind, drop[i])).chain(next.map(|x| ((b + x) / 2, Beat::Half, 0.0))) {
                let p = peak(at, 3);
                let p = if strength[p] > 0.25 { p } else { at };
                taken[p.saturating_sub(3)..(p + 4).min(n)].fill(true);
                me.grid.push((seconds(p), kind));
                me.hits.push((seconds(p), strength[p] + [0.05, 0.25, 0.45, 0.6][kind as usize] + 1.5 * drop));
            }
        }
        for i in 1..n - 1 {
            if !taken[i] && strength[i] > 0.35 && peak(i, 4) == i { me.hits.push((seconds(i), strength[i])) }
        }
        me.hits.sort_by(|a, b| a.0.total_cmp(&b.0));
        me
    }

    /// How full the song sounds between two seconds of it.
    fn level(&self, from: f64, to: f64) -> f64 {
        level(&self.sum, from, to)
    }

    /// How marked the song is where a cut falls: 0 and 0.25 inside a bar, 0.5 where one starts, 0.8 where a part does, 1 on a drop.
    pub fn mark(&self, t: f64) -> f64 {
        if self.drops.iter().any(|d| (d - t).abs() < 0.05) { return 1.0 }
        self.grid.iter().filter(|g| (g.0 - t).abs() < 0.05).map(|g| [0.0, 0.25, 0.5, 0.8][g.1 as usize]).fold(0.0, f64::max)
    }

    /// "128 beats per minute, drops at 0:43, 2:10", for the log.
    pub fn describe(&self) -> String {
        let at: Vec<String> = self.drops.iter().map(|d| format!("{}:{:02}", *d as u32 / 60, *d as u32 % 60)).collect();
        format!("{:.0} beats per minute, {}", self.bpm, if at.is_empty() { "no clear drop".into() } else { format!("drops at {}", at.join(", ")) })
    }
}

/// Mean between two seconds of what `levels` gave.
fn level(sum: &[f64], from: f64, to: f64) -> f64 {
    let at = |t: f64| ((t * 100.0).max(0.0) as usize).min(sum.len() - 1);
    let (a, b) = (at(from), at(to));
    if b > a { (sum[b] - sum[a]) / (b - a) as f64 } else { 0.0 }
}

/// Running sum of `full` (how full the song sounds each 10 ms), from its quietest seconds, 0, to its loudest, 1.
fn levels(full: &[f64]) -> Vec<f64> {
    let mut seconds: Vec<f64> = full.chunks(100).map(|c| c.iter().sum::<f64>() / c.len() as f64).collect();
    seconds.sort_by(f64::total_cmp);
    let (low, high) = (seconds[seconds.len() / 10], seconds[seconds.len() * 19 / 20]);
    let mut sum = vec![0.0];
    for v in full { sum.push(sum[sum.len() - 1] + ((v - low) / (high - low).max(0.1)).clamp(0.0, 1.0)) }
    sum
}

/// The song, played once from where the video starts it, never jumping: a part that comes again sounds like a loop.
struct Score<'a> { m: &'a Music, grid: Vec<(f64, Beat)>, hits: Vec<(f64, f64)> }

/// One way to show a clip: its first kill on `hit`, the next cut on `end`.
#[derive(Clone, Copy)]
struct Way { end: usize, hit: usize, score: f32 }

impl<'a> Score<'a> {
    fn new(m: &'a Music) -> Self {
        Self { m, grid: m.grid.clone(), hits: m.hits.clone() }
    }

    fn level(&self, from: f64, to: f64) -> f64 {
        self.m.level(from.max(0.0), to)
    }

    fn hits(&self, from: f64, to: f64) -> std::ops::Range<usize> {
        let a = self.hits.partition_point(|h| h.0 < from);
        a..self.hits.partition_point(|h| h.0 <= to).max(a)
    }

    /// Where the kills after the first one fall, when that one is on `hit`: (second of the song, what the time before it
    /// is multiplied by) each, and how good it is.
    fn follow(&self, c: &Clip, kills: &[f64], hit: usize) -> (Vec<(f64, f64)>, f64) {
        let (mut t, mut good, mut out) = (self.hits[hit].0, 0.0, vec![]);
        for p in 1..kills.len() {
            let (a, b) = free(c, kills, p);
            let due = t + kills[p] - kills[p - 1] + if c.slow == Some(kills[p]) { SLOW_BEFORE } else { 0.0 };
            let room = if b - a > 0.5 { ((b - a) * BEND).min(0.8) } else { 0.0 };
            let value = |h: usize| self.hits[h].1 - 0.25 * ((self.hits[h].0 - due) / room.max(0.03)).abs();
            let best = self.hits(due - room.max(0.03), due + room.max(0.03)).max_by(|x, y| value(*x).total_cmp(&value(*y)));
            good += best.map_or(-0.2, value) * if p + 1 == kills.len() { 1.6 } else { 1.0 };
            let to = best.filter(|_| room > 0.0).map_or(due, |h| self.hits[h].0);
            out.push((to, 1.0 + (to - due) / (b - a).max(0.1)));
            t = to;
        }
        (out, good)
    }

    /// Every good way to show `c` from each place of the grid. `fades`: time shared at each end. `opens`: the
    /// best round's first clip, whose first kill belongs on the first drop. `closes`: another round comes after it, and a
    /// change of round belongs where a bar starts, or better, a part of the song: there it can be more than a cut.
    /// `tight`: the clutch's text may come in while the clip still fades in.
    fn ways(&self, c: &Clip, opens: bool, closes: bool, fades: (f64, f64), tight: bool) -> Vec<Vec<Way>> {
        let kills = anchors(c);
        let (first, last) = (kills[0], kills[kills.len() - 1]);
        let wait = if c.slow == Some(first) { SLOW_BEFORE } else { 0.0 } + if c.card.is_some() { crate::post::CARD } else { 0.0 }; // longer in the video
        let pace = c.pace();
        let (most, tail) = ((first - c.from) * pace - fades.0 / 2.0, (c.to - last) * pace - fades.1 / 2.0);
        // a clip with no more than its least before the kill still has a beat to choose from: without one the whole video would lose the song
        let need = if c.card.is_some() && !tight { crate::post::CARD_ROOM - fades.0 / 2.0 } else { 0.5 };
        let least = (c.least.0.min((most - 60.0 / self.m.bpm).max(need)).min(most), c.least.1.min(tail).max(0.05));
        let extra = extra(c, last);
        let hurry = if c.enemy { 1.0 } else { 0.3 };
        let worth = if c.enemy || c.rate > 1 { 0.3 } else { 0.5 + 0.5 * c.weight };
        // After the first kill is placed nothing depends on where the clip started.
        let after: Vec<(f64, Vec<(usize, f64)>)> = (0..self.hits.len()).map(|h| {
            let t = self.hits[h].0;
            let level = self.level(t - 0.1, t + 1.5);
            let (next, good) = self.follow(c, &kills, h);
            let at = next.last().map_or(t, |n| n.0) + extra;
            let want = if c.rate > 1 { tail } else if c.enemy { least.1 + 0.15 } else { 1.4 - 0.5 * level }.clamp(least.1, tail.max(least.1));
            let first = self.grid.partition_point(|g| g.0 < at + least.1);
            let marks = if closes { CLOSES } else { [0.0, 0.15, 0.4, 0.5] };
            let cut = |e: usize| marks[self.grid[e].1 as usize] - hurry * (self.grid[e].0 - at - want).abs();
            let mut ends: Vec<(usize, f64)> = (first..self.grid.len()).take_while(|e| self.grid[*e].0 <= at + tail)
                .filter(|e| c.enemy || self.grid[*e].1 > Beat::Half).map(|e| (e, cut(e))).collect();
            if ends.is_empty() && first < self.grid.len() { ends.push((first, -1.0)) } // its last picture is stretched up to there
            let drop = opens && self.m.main.is_some_and(|d| (d - t).abs() < 0.05);
            let hit = self.hits[h].1 * if opens { 3.0 } else if kills.len() == 1 { 1.6 } else { 1.0 } + if drop { 8.0 } else { 0.0 };
            let energy = (0.6 + 1.4 * c.weight) * (level - 0.5);
            ((if c.kills.is_empty() { 0.0 } else { worth * (hit + good) + energy }), ends)
        }).collect();
        (0..self.grid.len()).map(|g| {
            let start = self.grid[g].0;
            let want = if opens || c.rate > 1 { most } else if c.enemy { least.0 + 0.2 } else { 3.2 - 1.6 * self.level(start, start + 2.0) }.clamp(least.0, most.max(least.0));
            let mut out: Vec<Way> = vec![];
            for h in self.hits(start + least.0 + wait, start + most + wait) {
                let lead = self.hits[h].0 - start - wait;
                let (good, ends) = &after[h];
                for (end, cut) in ends {
                    let score = (good + cut - hurry * (lead - want).abs()) as f32;
                    match out.iter_mut().find(|w| w.end == *end) {
                        Some(w) => if score > w.score { *w = Way { end: *end, hit: h, score } },
                        None => out.push(Way { end: *end, hit: h, score }),
                    }
                }
            }
            out
        }).collect()
    }

    /// The best way through all the clips: for each, (where it starts, the way). `from_start`: the song begins with the
    /// video (else anywhere). `path` false = only how good it is.
    fn best(&self, clips: &[&Vec<Vec<Way>>], from_start: bool, path: bool) -> (f32, Vec<(usize, Way)>) {
        const NONE: f32 = f32::NEG_INFINITY;
        let n = self.grid.len();
        let mut good = vec![NONE; n];
        for g in 0..n {
            if !from_start || self.grid[g].0 < self.grid[0].0 + 1.0 { good[g] = 0.0 } // the first beat may come after some silence
        }
        let mut back: Vec<Vec<(u32, Way)>> = vec![]; // per clip: where its ends come from
        for ways in clips {
            let mut next = vec![NONE; n];
            let mut from = if path { vec![(0, Way { end: 0, hit: 0, score: 0.0 }); n] } else { vec![] };
            for g in (0..n).filter(|g| good[*g] > NONE) {
                for w in &ways[g] {
                    if good[g] + w.score > next[w.end] {
                        next[w.end] = good[g] + w.score;
                        if path { from[w.end] = (g as u32, *w) }
                    }
                }
            }
            good = next;
            back.push(from);
        }
        // It ends where a part of the song does, and the song fades out there.
        let end = |g: &usize| good[*g] + if self.grid[*g].1 == Beat::Section { 0.5 } else { 0.0 };
        let Some(mut at) = (0..n).max_by(|a, b| end(a).total_cmp(&end(b))) else { return (NONE, vec![]) };
        let score = end(&at);
        let mut out = vec![];
        if path && score > NONE {
            for from in back.iter().rev() {
                let (g, way) = from[at];
                out.push((g as usize, way));
                at = g as usize;
            }
            out.reverse();
        }
        (score, out)
    }
}

const CLOSES: [f64; 4] = [0.0, 0.1, 0.8, 1.2]; // what each mark is worth at a change of round
const SLOW_BEFORE: f64 = 0.2; // what slow motion adds before the kill and after it
const SLOW_AFTER: f64 = 0.6;

/// The kills, or something to hold a clip without any (a round of the whole match).
fn anchors(c: &Clip) -> Vec<f64> {
    if c.kills.is_empty() { vec![c.from + 1.0] } else { c.kills.clone() }
}

/// What the video adds after the last kill.
fn extra(c: &Clip, last: f64) -> f64 {
    if c.freeze { FREEZE } else if c.slow == Some(last) { SLOW_AFTER } else { 0.0 }
}

/// What may be stretched before kill `p`: away from the shots, and from slow motion.
fn free(c: &Clip, kills: &[f64], p: usize) -> (f64, f64) {
    (kills[p - 1] + 0.3, kills[p] - if c.slow == Some(kills[p]) { SLOW_BEFORE + EASE.0 } else { 0.15 })
}

/// The best round's first clip: the one that comes with the first drop.
fn star(clips: &[Clip]) -> Option<usize> {
    let top = clips.iter().filter(|c| !c.enemy && !c.kills.is_empty()).map(|c| c.weight).fold(f64::MIN, f64::max);
    clips.iter().position(|c| !c.enemy && !c.kills.is_empty() && c.weight >= top)
}

/// The least a clip shows: so many of them fit in the song.
pub fn least(c: &Clip) -> f64 {
    let k = anchors(c);
    c.least.0 + (k[k.len() - 1] - k[0]) * (1.0 - BEND) + c.least.1
}

/// Cuts and stretches the clips so that every kill falls on a hit of the song and every cut on a beat, with the best
/// round on the first drop and the strong plays in its strong parts. A clip says the most that can be shown of it
/// (`from`, `to`) and the least (`least`). `fades[i]`: seconds that clip i fades in over the one before. `from_start`:
/// the song plays from its start, intro included (a Short may take it from anywhere). Returns where the song is taken
/// from: [(0, second of the song)]; it never jumps. Nothing = the clips do not fit in it, and stay as they are.
pub fn arrange(clips: &mut [Clip], m: &Music, fades: &[f64], from_start: bool) -> Vec<(f64, f64)> {
    let s = Score::new(m);
    let star = star(clips);
    let best = |tight: bool| {
        let ways: Vec<_> = clips.iter().enumerate().map(|(i, c)| s.ways(c, Some(i) == star, clips.get(i + 1).is_none_or(|n| n.round != c.round), (fades[i], fades.get(i + 1).copied().unwrap_or(0.0)), tight)).collect();
        s.best(&ways.iter().collect::<Vec<_>>(), from_start, true).1
    };
    let mut chosen = best(false);
    if chosen.is_empty() && clips.iter().any(|c| c.card.is_some()) { chosen = best(true) } // better than to lose the song
    let (mut cues, mut at, mut song): (Vec<(f64, f64)>, f64, usize) = (vec![], 0.0, usize::MAX);
    if chosen.is_empty() {
        return vec![]; // no beat at all, or too short for them
    }
    for (i, (c, (start, way))) in clips.iter_mut().zip(&chosen).enumerate() {
        if song != *start { cues.push((at, s.grid[*start].0)) }
        let kills = anchors(c);
        let (first, last, limit) = (kills[0], kills[kills.len() - 1], c.to);
        let wait = if c.slow == Some(first) { SLOW_BEFORE } else { 0.0 } + if c.card.is_some() { crate::post::CARD } else { 0.0 }; // longer in the video
        let next = s.follow(c, &kills, way.hit).0;
        for (p, (_, factor)) in next.iter().enumerate() {
            let (a, b) = free(c, &kills, p + 1);
            if (factor - 1.0).abs() > 1e-6 { c.bends.push((a, b, *factor)) }
        }
        c.from = (first - (s.hits[way.hit].0 - s.grid[*start].0 - wait + fades[i] / 2.0) / c.pace()).max(0.0);
        let extra = extra(c, last);
        let shown = s.grid[way.end].0 - next.last().map_or(s.hits[way.hit].0, |n| n.0) - extra + fades.get(i + 1).map_or(0.0, |f| f / 2.0);
        c.to = (last + shown / c.pace()).min(limit);
        if last + shown / c.pace() > limit {
            let a = if let Some((_, b)) = freeze_part(c) { c.from + b } else if let (true, Some(s)) = (extra > 0.0, c.slowed().last()) { c.from + s[3] } else { last + 0.05 };
            if limit - a <= 0.02 { c.hold = shown - (limit - last) * c.pace() } else { c.bends.push((a, limit, (shown - (a - last) * c.pace()) / (limit - a))) }
        }
        at += s.grid[way.end].0 - s.grid[*start].0;
        song = way.end;
    }
    cues
}

/// The order of the rounds (each with its clips) that suits the song, played from its start. `rounds[0]` is the best
/// one: it starts where it reaches the first drop and moves from there; the last round stays last.
pub fn order(rounds: &[Vec<Clip>], m: &Music, fade: f64, cut: f64) -> Vec<usize> {
    let s = Score::new(m);
    let ways: Vec<Vec<Vec<Vec<Way>>>> = std::thread::scope(|scope| {
        let all: Vec<_> = rounds.iter().enumerate().map(|(r, clips)| {
            let s = &s;
            scope.spawn(move || clips.iter().enumerate().map(|(i, c)| {
                let transitions = (if i > 0 { cut } else { fade }, if i + 1 < clips.len() { cut } else { fade });
                s.ways(c, r == 0 && i == 0, i + 1 == clips.len(), transitions, true)
            }).collect())
        }).collect();
        all.into_iter().map(|w| w.join().unwrap()).collect()
    });
    let good = |order: &[usize]| s.best(&order.iter().flat_map(|r| ways[*r].iter()).collect::<Vec<_>>(), true, false).0;
    // The intro is shown with the rounds that fill it up to the drop.
    let mut order: Vec<usize> = (1..rounds.len()).collect();
    let (drop, lead) = (m.main.unwrap_or(0.0), rounds[0].first().map_or(0.0, |c| c.least.0));
    let (mut at, mut place) = (0.0, 0);
    while place + 1 < order.len() && at + least_all(&rounds[order[place]]) <= drop - lead { at += least_all(&rounds[order[place]]) + 1.0; place += 1 }
    order.insert(place, 0);
    let mut now = good(&order);
    let swaps: Vec<(usize, usize)> = (0..rounds.len().saturating_sub(1)).flat_map(|a| (a + 1..rounds.len() - 1).map(move |b| (a, b))).collect();
    let workers = std::thread::available_parallelism().map_or(4, |n| n.get());
    for _ in 0..8 {
        // All the swaps at once; then the best of them that do not touch the same rounds.
        let swapped = |(a, b): (usize, usize)| { let mut o = order.clone(); o.swap(a, b); o };
        let mut tried: Vec<(f32, (usize, usize))> = std::thread::scope(|scope| {
            let parts: Vec<_> = swaps.chunks(swaps.len().div_ceil(workers).max(1)).map(|c| scope.spawn(|| c.iter().map(|s| (good(&swapped(*s)), *s)).collect::<Vec<_>>())).collect();
            parts.into_iter().flat_map(|p| p.join().unwrap()).collect()
        });
        tried.retain(|t| t.0 > now + 0.05);
        tried.sort_by(|a, b| b.0.total_cmp(&a.0));
        let Some(&(best, (a, b))) = tried.first() else { break };
        let (one, mut all, mut used) = (swapped((a, b)), order.clone(), vec![]);
        for (_, (a, b)) in &tried {
            if !used.contains(a) && !used.contains(b) { all.swap(*a, *b); used.extend([*a, *b]) }
        }
        let together = good(&all);
        (now, order) = if together > best { (together, all) } else { (best, one) };
    }
    order
}

fn least_all(clips: &[Clip]) -> f64 {
    clips.iter().map(least).sum()
}

#[cfg(test)]
impl Music {
    /// Where everything of a video falls in the song, for `real_songs`; SEE=<folder> also writes it as data.
    pub fn report(&self, clips: &mut [Clip], fades: &[f64]) {
        let mut cues = arrange(clips, self, fades, true);
        if cues.is_empty() { cues.push((0.0, 0.0)); eprintln!("   NOT IN SYNC") }
        let (mut at, mut on, mut all, mut loud) = (0.0, 0, 0, 0.0);
        let (mut rows, mut off, mut cuts) = (vec![], vec![], [vec![], vec![]]); // from each kill to its hit; from each cut to the bar, and inside a round to the beat
        let far = |t: f64, least: Beat| self.grid.iter().filter(|g| g.1 >= least).map(|g| (g.0 - t).abs()).fold(9.0, f64::min);
        for (i, c) in clips.iter().enumerate() {
            let song = |t: f64| { let c = cues.iter().rev().find(|c| c.0 <= t + 0.2).unwrap(); c.1 + t - c.0 };
            at -= fades[i];
            if i > 0 {
                let (cut, change) = (song(at + fades[i] / 2.0), clips[i - 1].round != c.round);
                cuts[change as usize].push(far(cut, if change { Beat::Bar } else { Beat::Half }));
            }
            let mut line = format!("   {:6.1} R{:02}{} {:4.1}s imp {:.2}:", at, c.round, if c.enemy { " vitima" } else { "" }, c.length(), c.weight);
            for k in &c.kills {
                let t = song(at + c.shown(*k));
                off.push(self.near(t));
                let near = self.hits.iter().filter(|h| (h.0 - t % self.length).abs() < 0.03).map(|h| h.1).fold(0.0, f64::max);
                (on, all, loud) = (on + (near > 0.0) as i32, all + 1, loud + self.level(t % self.length, t % self.length + 1.5));
                line += &format!(" {:.0}:{:05.2} f{near:.1} n{:.1}", (t / 60.0).floor(), t % 60.0, self.level(t % self.length, t % self.length + 1.5));
                rows.push(serde_json::json!([t, c.enemy, c.weight]));
            }
            eprintln!("{line}");
            at += c.length();
        }
        let sum = |name: &str, v: &[f64]| {
            let (n, most) = (v.len().max(1) as f64, v.iter().copied().fold(0.0, f64::max));
            eprintln!("   {name}: {} | mean {:.1} ms, worst {:.1} ms, on it {}", v.len(), v.iter().sum::<f64>() / n * 1000.0, most * 1000.0, v.iter().filter(|d| **d < 0.03).count());
        };
        sum("KILLS to hit", &off);
        sum("CHANGES OF ROUND to bar", &cuts[1]);
        sum("cuts inside a round to beat", &cuts[0]);
        eprintln!("   no golpe: {on}/{all}, energia media {:.2}, saltos {:?}", loud / all as f64, cues);
        if let Ok(dir) = std::env::var("SEE") {
            let levels: Vec<f64> = (0..(self.length * 4.0) as usize).map(|i| self.level(i as f64 / 4.0, i as f64 / 4.0 + 0.25)).collect();
            let grid: Vec<_> = self.grid.iter().map(|g| (g.0, g.1 as u8)).collect();
            let data = serde_json::json!({ "levels": levels, "grid": grid, "hits": self.hits, "drops": self.drops, "kills": rows, "bpm": self.bpm });
            std::fs::write(Path::new(&dir).join(self.path.file_name().unwrap()).with_extension("json"), data.to_string()).unwrap();
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    #[test]
    fn packed_pcm_matches_expanded_samples() {
        // Odd frame count, partial last hop and a trailing byte, as ignored by chunks_exact.
        let samples: Vec<i16> = (0..RATE * 6 + HOP + 17).map(|i| {
            if i % (RATE / 2) < 1000 { (i * 251) as i16 } else { 0 }
        }).collect();
        let mut bytes: Vec<u8> = samples.iter().flat_map(|x| x.to_le_bytes()).collect();
        bytes.push(255);
        let expanded: Vec<f64> = samples.iter().map(|&x| x as f64 / 32768.0).collect();
        let path = Path::new("x");
        let a = Music::of(path, &expanded, |x| x);
        let b = Music::from_s16le(path, &bytes);
        assert_eq!((a.length, a.gain, a.bpm, a.main), (b.length, b.gain, b.bpm, b.main));
        assert_eq!(a.sum, b.sum);
        assert_eq!(a.grid, b.grid);
        assert_eq!(a.hits, b.hits);
        assert_eq!(a.drops, b.drops);
    }

    #[test]
    fn transform_matches_a_single_frequency() {
        let mut x = std::array::from_fn(|k| {
            let i = k.reverse_bits() >> (usize::BITS - SIZE.ilog2());
            let (sin, cos) = (TAU * 37. * i as f64 / SIZE as f64).sin_cos();
            (cos, sin)
        });
        fft(&mut x);
        for (k, (real, imag)) in x.into_iter().enumerate() {
            let expected = if k == 37 { SIZE as f64 } else { 0. };
            assert!((real - expected).abs() < 1e-8 && imag.abs() < 1e-8);
        }
    }

    impl Music {
        /// Seconds from `t` to the closest hit.
        pub fn near(&self, t: f64) -> f64 { self.hits.iter().map(|h| (h.0 - t).abs()).fold(9.0, f64::min) }
    }

    pub fn drums() -> Music { song(128.0, 120.0, 16).0 }
    pub fn short() -> Music { song(128.0, 40.0, 10).0 }
    pub fn silent() -> Music { Music::of(Path::new("x"), &vec![0.0; RATE * 200], |x| x) }

    /// A song made here: drums at `bpm` with the first beat at 0.5 s, in bars of four, quiet from `drop` - 8 bars to it.
    fn song(bpm: f64, seconds: f64, drop_bar: usize) -> (Music, f64) {
        let beat = 60.0 / bpm;
        let mut seed = 1u32;
        let mut noise = || { seed = seed.wrapping_mul(1664525).wrapping_add(1013904223); seed as f64 / u32::MAX as f64 - 0.5 };
        let pcm: Vec<f64> = (0..(seconds * RATE as f64) as usize).map(|i| {
            let t = i as f64 / RATE as f64 - 0.5;
            if t < 0.0 { return 0.0 }
            let (n, since) = ((t / beat) as usize, t % beat);
            let bar = n / 4;
            let quiet = bar + 8 >= drop_bar && bar < drop_bar;
            let chord = [110.0, 146.8, 98.0, 130.8][bar % 4];
            let pad = 0.06 * ((TAU * chord * 2.0 * t).sin() + (TAU * chord * 3.0 * t).sin());
            let kick = (TAU * 55.0 * since).sin() * (-since * 18.0).exp() * if bpm > 150.0 && n % 2 == 1 { 0.0 } else { 0.6 }; // drum and bass: kick, snare, kick, snare
            let hat = noise() * (-(since - beat / 2.0).max(0.0) * 60.0).exp() * if since >= beat / 2.0 && bpm < 150.0 { 0.15 } else { 0.0 };
            let snare = noise() * (-since * 25.0).exp() * if n % 2 == 1 { 0.4 } else { 0.0 };
            pad + if quiet { 0.0 } else { kick + hat + snare + 0.2 * (TAU * chord / 2.0 * t).sin() }
        }).collect();
        (Music::of(Path::new("x"), &pcm, |x| x), 0.5 + drop_bar as f64 * 4.0 * beat)
    }

    fn clip(kills: &[f64], slow: Option<f64>) -> Clip {
        Clip { path: "x".into(), to: kills.last().unwrap() + 2.2, kills: kills.to_vec(), slow, least: (1.0, 0.6), round: 1, weight: 0.5, ..Default::default() }
    }

    #[test]
    fn maps_and_fits() {
        for bpm in [92.0, 110.0, 128.0, 140.0, 174.0] {
            let (m, drop) = song(bpm, 90.0, 16);
            let ratio = m.bpm / bpm;
            assert!([0.5, 1.0, 2.0].iter().any(|r| (ratio - r).abs() < 0.02), "{bpm}: {}", m.bpm);
            assert!(m.drops.iter().any(|d| (d - drop).abs() < 0.06), "{bpm}: {:?} {drop}", m.drops);

            let enemy = Clip { enemy: true, least: (0.6, 0.2), to: 3.0, ..clip(&[2.0], None) };
            let replay = Clip { rate: 8, least: (0.6, 0.6), to: 0.375, ..clip(&[0.1875], None) };
            let mut clips = [clip(&[5.0], None), clip(&[4.0, 8.7, 13.1], Some(13.1)), enemy.clone(), enemy, clip(&[4.0, 9.37], None), clip(&[3.0], None), replay];
            clips[0].least.0 = 2.5;
            clips[4].freeze = true;
            let fades = [0.0, 0.3, 0.04, 0.04, 0.3, 0.3, 0.04];
            let cues = arrange(&mut clips, &m, &fades, false);
            let song = |t: f64| { let c = cues.iter().rev().find(|c| c.0 <= t + 1e-6).unwrap(); c.1 + t - c.0 };
            let half = 30.0 / bpm;
            let off = |t: f64| { let d = (t % m.length - 0.5).rem_euclid(half); d.min(half - d) };
            let mut at = 0.0;
            for (i, c) in clips.iter().enumerate() {
                assert!(c.from >= 0.0 && c.shown(c.kills[0]) > 0.55, "{bpm} clip {i}: {}", c.from);
                for k in &c.kills {
                    let t = song(at + c.shown(*k));
                    assert!(off(t) < 0.045, "{bpm} clip {i} kill {k}: {:.3}", off(t));
                }
                at += c.length() - fades.get(i + 1).unwrap_or(&0.0);
                let cut = at + fades.get(i + 1).unwrap_or(&0.0) / 2.0;
                assert!(off(song(cut - 0.001)) < 0.045, "{bpm} cut {i}: {:.3}", off(song(cut - 0.001)));
            }
            assert!((song(clips[0].shown(5.0)) - drop).abs() < 0.06, "{bpm}: the first kill comes with the drop, {drop}, not at {} {:?} {cues:?}", song(clips[0].shown(5.0)), m.drops);
            assert!(clips[2].length() < 1.9 && clips[3].length() < 1.9, "{bpm}: {} {}", clips[2].length(), clips[3].length());
        }
    }

    /// A song that starts with some seconds of silence is followed from its first beat.
    #[test]
    fn a_late_first_beat_is_followed() {
        let (m, _) = song(128.0, 90.0, 16);
        let late = Music { grid: m.grid.iter().filter(|g| g.0 > 2.0).copied().collect(), ..m };
        assert!(late.grid[0].0 > 2.0);
        let mut clips = vec![clip(&[4.0], None), clip(&[3.0, 5.5], None)];
        let cues = arrange(&mut clips, &late, &[0.0, 0.3], true);
        assert!(cues.len() == 1 && cues[0].1 < 3.0, "{cues:?}");
        assert!(late.near(cues[0].1 + clips[0].shown(4.0)) < 0.03);
    }

    /// The first clip often has just the seconds its title needs, and no more to move it to a beat with.
    #[test]
    fn a_clip_with_nothing_to_spare_keeps_the_song() {
        let (m, _) = song(110.0, 90.0, 16);
        let mut clips = vec![Clip { least: (2.51, 0.45), ..clip(&[2.51], None) }, clip(&[3.0], None)];
        let cues = arrange(&mut clips, &m, &[0.0, 0.3], true);
        assert!(!cues.is_empty() && m.near(cues[0].1 + clips[0].shown(2.51)) < 0.03);
    }

    /// The clutch's text waits for the clip to have come in, unless the song would be lost.
    #[test]
    fn the_clutch_text_keeps_its_room() {
        for bpm in [95.0, 110.0, 128.0] {
            let (m, _) = song(bpm, 90.0, 16);
            for (spare, late) in [(0.4, 0.3), (0.0, 0.0)] {
                let k = crate::post::CARD_ROOM + spare;
                let clutch = Clip { card: Some((0.3, 3)), least: (k, 0.45), ..clip(&[k], None) };
                let mut clips = vec![clip(&[4.0], None), clutch, clip(&[3.0], None)];
                let cues = arrange(&mut clips, &m, &[0.0, 0.3, 0.3], true);
                assert!(!cues.is_empty() && clips[1].text_at().unwrap() > late - 1e-3, "{bpm} {spare}: {:?}", clips[1].text_at());
            }
        }
    }

    /// A clip that another round follows ends where a bar starts; one inside its round, on the closest good beat. And the song knows how marked each is.
    #[test]
    fn rounds_change_where_a_bar_starts() {
        let (m, drop) = song(128.0, 120.0, 16);
        let score = Score::new(&m);
        let c = Clip { to: 5.5, ..clip(&[2.0], None) };
        let on_bars = |closes: bool| {
            let ends: Vec<Beat> = score.ways(&c, false, closes, (0.3, 0.3), false).iter().enumerate().filter(|(g, _)| (40.0..80.0).contains(&m.grid[*g].0))
                .map(|(_, ways)| m.grid[ways.iter().max_by(|a, b| a.score.total_cmp(&b.score)).unwrap().end].1).collect();
            ends.iter().filter(|b| **b >= Beat::Bar).count() as f64 / ends.len() as f64
        };
        assert!(on_bars(true) > 0.95 && on_bars(false) < 0.8, "{} {}", on_bars(true), on_bars(false));
        assert!(m.mark(drop) == 1.0 && m.mark(drop + 60.0 / 128.0) == 0.25 && m.mark(drop + 0.1) == 0.0);
    }

    /// The whole video: the song from its start, once, with the best round's first kill on the drop.
    #[test]
    fn plays_the_song_from_its_start_with_the_best_on_the_drop() {
        let (m, drop) = song(128.0, 120.0, 16);
        let filler = |w: f64| Clip { weight: w, ..clip(&[3.0, 5.5], None) };
        let mut clips: Vec<Clip> = (0..5).map(|i| filler(0.3 + 0.01 * i as f64)).collect();
        clips.push(Clip { weight: 1.0, least: (3.0, 0.6), ..clip(&[5.0, 7.5, 9.0], None) });
        clips.extend((0..4).map(|_| filler(0.4)));
        let mut fades = vec![0.3; clips.len()];
        fades[0] = 0.0; // as post::fades gives them
        let cues = arrange(&mut clips, &m, &fades, true);
        assert!(cues.len() == 1 && cues[0].1 < 1.0, "{cues:?}");
        let mut at = cues[0].1;
        for (i, c) in clips.iter().enumerate() {
            at -= fades[i];
            if i == 5 {
                assert!((at + c.shown(5.0) - drop).abs() < 0.06, "the best round at {:.2}, the drop at {drop:.2}", at + c.shown(5.0));
            }
            at += c.length();
        }
        assert!(at <= m.length, "{at} {}", m.length);
    }
}

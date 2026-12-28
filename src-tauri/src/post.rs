//! Post-processing with FFmpeg: encoder probing, overlays, intro card, crossfades, loudness, final encode.
use crate::config::{err, Res, Settings};
use crate::music::{self, Music};
use regex::Regex;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Duration;

pub fn cancelled() -> &'static str {
    tr!("Canceled. The clips already recorded are kept and will be used next time.", "Cancelado. Os clipes já gravados ficam guardados e serão aproveitados na próxima vez.")
}
/// Where the game keeps the kill feed (5 lines): x, y, width and height, in parts of the picture.
const FEED: [f64; 4] = [0.666, 0.069, 0.314, 0.155];
const RAIN: i32 = -22; // dB: far under the shots and the song
const FEED_H: u32 = 300; // of a Short: it goes across the top
const FADE_OUT: f64 = 0.8;
pub const SLOW: f64 = 0.8; // seconds of game shown at half speed
pub const FREEZE: f64 = 1.2; // seconds the picture stops for
const STILL: f64 = 1.0 / 60.0; // of game, stretched to them
const AFTER: f64 = 0.12; // from the kill to its text, and to the picture stopping: the hit is seen first
/// A straight cut: the fade of the pictures is too short to be seen.
pub const CUT: f64 = 0.04;

macro_rules! args {
    ($($x:expr),* $(,)?) => { vec![$(($x).to_string()),*] }
}
pub(crate) use args;

pub fn command(exe: &Path) -> Command {
    let mut c = Command::new(exe);
    c.creation_flags(0x0800_0000).stdin(Stdio::null()); // CREATE_NO_WINDOW
    c
}

/// Runs FFmpeg; returns (success, stderr). Stops it when `cancel` is set.
pub fn run(ffmpeg: &Path, args: &[String], cancel: &AtomicBool) -> Res<(bool, String)> {
    let log = tempfile::NamedTempFile::new().map_err(err)?; // a file, not a pipe: a full pipe would stall long encodes
    let mut p = command(ffmpeg)
        .arg("-hide_banner")
        .args(args)
        .stdout(Stdio::null())
        .stderr(log.reopen().map_err(err)?)
        .spawn()
        .map_err(|e| t!("Could not run FFmpeg: {e}", "Não consegui rodar o FFmpeg: {e}"))?;
    let status = loop {
        if let Some(s) = p.try_wait().map_err(err)? {
            break s;
        }
        if cancel.load(Relaxed) {
            let _ = p.kill();
            let _ = p.wait();
            return Err(cancelled().into());
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    Ok((status.success(), String::from_utf8_lossy(&std::fs::read(log.path()).map_err(err)?).into_owned()))
}

fn mbit(bitrate: &str) -> f64 {
    let Some(c) = Regex::new(r"^\s*(\d+(?:\.\d+)?)\s*([kKmM]?)\s*$").unwrap().captures(bitrate) else { return 20.0 };
    let v: f64 = c[1].parse().unwrap_or(20.0);
    if c[2].eq_ignore_ascii_case("k") { v / 1000.0 } else { v }
}

/// Final delivery settings, or near-lossless ones for clips that will be re-encoded (`intermediate`).
pub fn encoder_args(encoder: &str, bitrate: &str, intermediate: bool) -> Vec<String> {
    let b = mbit(bitrate);
    match (encoder, intermediate) {
        ("libx264", true) => args!["-c:v", "libx264", "-preset", "veryfast", "-crf", "14", "-pix_fmt", "yuv420p"],
        ("libx264", false) => {
            args!["-c:v", "libx264", "-preset", "medium", "-crf", "18", "-profile:v", "high", "-pix_fmt", "yuv420p"]
        }
        // constant QP: no rate-control artifacts before the final pass
        (_, true) => args!["-c:v", encoder, "-quality", "quality", "-rc", "cqp", "-qp_i", "16", "-qp_p", "18"],
        (_, false) => args![
            "-c:v", encoder, "-quality", "quality", "-rc", "vbr_peak", "-b:v", format!("{b}M"),
            "-maxrate", format!("{}M", b * 1.5), "-bufsize", format!("{}M", b * 2.0)
        ],
    }
}

/// `preferred` if a tiny test encode works (AMF needs an AMD GPU + driver), else libx264.
pub fn pick_encoder(ffmpeg: &Path, preferred: &str) -> String {
    let works = preferred == "libx264"
        || [false, true].into_iter().all(|mid| {
            let mut a = args!["-loglevel", "error", "-f", "lavfi", "-i", "color=black:s=640x480:r=30", "-frames:v", "5"];
            a.extend(encoder_args(preferred, "8M", mid));
            a.extend(args!["-f", "null", "-"]);
            run(ffmpeg, &a, &AtomicBool::new(false)).is_ok_and(|r| r.0)
        });
    if works { preferred.into() } else { "libx264".into() }
}

/// (duration in seconds, has audio) from `ffmpeg -i` (avoids shipping ffprobe).
pub fn probe(ffmpeg: &Path, path: &Path) -> Res<(f64, bool)> {
    let (_, log) = run(ffmpeg, &args!["-i", path.display()], &AtomicBool::new(false))?;
    let c = Regex::new(r"Duration: (\d+):(\d+):([\d.]+)")
        .unwrap()
        .captures(&log)
        .ok_or_else(|| t!("Unreadable clip: {}", "Clipe ilegível: {}", path.display()))?;
    let n = |i: usize| c[i].parse::<f64>().unwrap_or(0.0);
    Ok((n(1) * 3600.0 + n(2) * 60.0 + n(3), log.contains("Audio:")))
}

/// One frame at `t` s through the filter `look`, and its brightness spread (low = flat: smoke, flash, wall).
pub fn grab(ffmpeg: &Path, clip: &Path, t: f64, look: &str, out: &Path) -> Res<f64> {
    let a = args![
        "-loglevel", "error", "-y", "-ss", format!("{:.3}", t.max(0.0)), "-i", clip.display(), "-frames:v", "1",
        "-vf", look, out.display()
    ];
    let (ok, log) = run(ffmpeg, &a, &AtomicBool::new(false))?;
    if !ok || !out.is_file() {
        return Err(t!("could not take a frame from {}: {}", "não consegui extrair um quadro de {}: {}", clip.display(), log.trim()));
    }
    let px = command(ffmpeg)
        .args(["-v", "error", "-i"])
        .arg(out)
        .args(["-vf", "scale=64:36", "-pix_fmt", "gray", "-f", "rawvideo", "-"])
        .output()
        .map_err(err)?
        .stdout;
    let n = px.len().max(1) as f64;
    let mean = px.iter().map(|p| *p as f64).sum::<f64>() / n;
    Ok((px.iter().map(|p| (*p as f64 - mean).powi(2)).sum::<f64>() / n).sqrt())
}

/// Path quoted for use inside a filtergraph option value.
fn fpath(p: &Path) -> String {
    format!("'{}'", p.display().to_string().replace('\\', "/").replace(':', "\\:").replace('\'', "\\'"))
}

/// Seconds (from the start of the clip as used) shown at half speed around the kill at `k`.
/// Seconds of a clip under the clutch's text: twice as long in the video, as long as `card::SECONDS`.
pub const CARD: f64 = crate::card::SECONDS / 2.0;
/// Seconds a clip needs before its first kill to have that text.
pub const CARD_ROOM: f64 = CARD + 0.6;

pub fn slow_part(c: &Clip, k: f64) -> (f64, f64) {
    ((k - c.from - 0.2).max(0.0), (k - c.from + SLOW - 0.2).min(c.to - c.from))
}

/// The part of the clip the picture stops at, after `c.from`.
pub fn freeze_part(c: &Clip) -> Option<(f64, f64)> {
    c.kills.last().filter(|_| c.freeze).map(|k| k - c.from + AFTER).filter(|a| a + STILL <= c.to - c.from).map(|a| (a, a + STILL))
}

/// drawtext filters; each string goes to its own file (textfile= avoids escaping player names).
struct Text<'a> {
    dir: &'a Path,
    n: usize,
}

#[derive(Clone, Copy)]
enum Face {
    Anton,
    Serif, // DM Serif Display, italic
    Bold,  // Montserrat
}

impl<'a> Text<'a> {
    fn new(dir: &'a Path) -> Self {
        Self { dir, n: 0 }
    }

    /// The included fonts only have Latin letters: a name with others is written in the system's font.
    fn font(&self, face: Face, text: &str) -> Res<String> {
        if !text.chars().all(|c| (c as u32) < 0x100) {
            let system = [r"C:\Windows\Fonts\segoeuib.ttf", r"C:\Windows\Fonts\arialbd.ttf"].iter().map(Path::new).find(|f| f.is_file());
            return Ok(system.map(|f| format!("fontfile={}:", fpath(f))).unwrap_or_default());
        }
        Ok(format!("fontfile={}:", fpath(&self.font_file(face)?)))
    }

    /// The included font, written next to the texts.
    fn font_file(&self, face: Face) -> Res<PathBuf> {
        let (name, bytes): (&str, &[u8]) = match face {
            Face::Anton => ("anton.ttf", include_bytes!("../fonts/anton.ttf")),
            Face::Serif => ("serif.ttf", include_bytes!("../fonts/dm-serif-italic.ttf")),
            Face::Bold => ("bold.ttf", include_bytes!("../fonts/montserrat-700.ttf")),
        };
        let f = self.dir.join(name);
        if !f.exists() {
            std::fs::write(&f, bytes).map_err(err)?;
        }
        Ok(f)
    }

    /// `look`: font size, x, y, color.
    fn plain(&mut self, text: &str, face: Face, [size, x, y, color]: [&str; 4]) -> Res<String> {
        self.n += 1;
        let f = self.dir.join(format!("t{}.txt", self.n));
        std::fs::write(&f, text).map_err(err)?;
        Ok(format!("drawtext={}textfile={}:expansion=none:fontcolor={color}:fontsize={size}:x={x}:y='{y}'", self.font(face, text)?, fpath(&f)))
    }

    /// `on`: seconds it appears and is gone.
    fn draw(&mut self, text: &str, face: Face, look: [&str; 4], (start, end): (f64, f64), opacity: f64) -> Res<String> {
        let shadow = 4;
        Ok(format!(
            "{}:shadowcolor=black@0.7:shadowx={shadow}:shadowy={shadow}:alpha='{opacity}*clip((t-{start:.3})/0.25,0,1)*clip(({end:.3}-t)/0.3,0,1)'",
            self.plain(text, face, look)?
        ))
    }
}

#[derive(Clone, Default)]
pub struct Clip {
    pub path: PathBuf,
    pub enemy: bool,   // seen by an enemy: in washed out colors
    pub from: f64,     // part of the file used, in seconds
    pub to: f64,
    pub kills: Vec<f64>, // seconds of the file, in order: nothing is trimmed between the first and the last
    pub slow: Option<f64>, // second of the file to show in slow motion
    pub bends: Vec<(f64, f64, f64)>, // (from, to, factor): parts of the file made a little longer or shorter for the music
    pub card: Option<(f64, i32)>, // (second of the file, enemies): a clutch begins, "1x3" over CARD seconds slowed down
    // For a song, which chooses how much of the clip is shown:
    pub least: (f64, f64), // seconds always left before the first kill and after the last one
    pub round: i32,
    pub weight: f64, // how good the round is, from 0 to 1
    pub hard: Vec<f64>, // the kills that shake the picture
    pub camera_start: f64,
    pub cine: Option<f64>, // a camera opens it, and is in my eyes at this second of the file
    pub rate: u32, // a kill shown again: all of it this many times slower
    pub beside: Option<PathBuf>, // the same seconds as the victim of the last kill saw them, for the split screen
    pub word: Option<(f64, String)>, // (its last kill, text over it)
    pub freeze: bool, // the picture stops at the last kill
    pub hold: f64, // seconds its last picture stays, under the fade into the next clip
}

impl Clip {
    /// Second of the file where the clutch's text comes in: never before the shown part, as when the opening's camera starts later, nor on a kill.
    fn card_at(&self) -> Option<f64> {
        let (start, _) = self.card?;
        // In a continuous round the player may have kills before going 1xN.
        let next = self.kills.iter().find(|&&k| k >= start).or(self.kills.last())?;
        Some(start.max(self.from + 0.3).min(next - CARD - 0.3).max(self.from))
    }

    /// How many times longer than recorded it is shown, outside of its slow moments.
    pub fn pace(&self) -> f64 {
        self.rate.max(1) as f64
    }

    /// The used part as stretches (from, to, factor), in seconds after `self.from`.
    pub(crate) fn pieces(&self) -> Vec<(f64, f64, f64)> {
        let mut marks: Vec<(f64, f64, f64)> = self.bends.iter().map(|b| (b.0 - self.from, b.1 - self.from, b.2)).collect();
        marks.extend(self.slow.map(|k| slow_part(self, k)).map(|(a, b)| (a, b, 2.0)));
        marks.extend(freeze_part(self).map(|(a, b)| (a, b, 1.0 + FREEZE / STILL)));
        marks.extend(self.card_at().map(|a| (a - self.from, a - self.from + CARD, 2.0)));
        marks.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (mut out, mut at) = (vec![], 0.0);
        for (a, b, factor) in marks {
            // A short lead-in can put the clutch card over the slow motion.
            // Each source frame belongs to exactly one stretch.
            let (a, b) = (a.max(at), b.min(self.to - self.from));
            if b <= a { continue }
            if a > at {
                out.push((at, a, self.pace()));
            }
            out.push((a, b, factor));
            at = b;
        }
        if self.to - self.from > at {
            out.push((at, self.to - self.from, self.pace()));
        }
        out
    }

    /// Where second `t` of the file falls after the start of the clip in the video.
    pub fn shown(&self, t: f64) -> f64 {
        let t = t - self.from;
        self.pieces().iter().map(|(a, b, factor)| (t.min(*b) - a).max(0.0) * factor).sum()
    }

    pub fn length(&self) -> f64 {
        self.shown(self.to) + self.hold
    }

    /// The opening's clutch text waits for the title. The recording asks too: it is slowed down where it falls.
    pub fn after_title(&mut self) {
        let Some(k) = self.kills.first() else { return };
        if let Some(card) = self.card.as_mut().filter(|c| c.0 < *k) { card.0 = card.0.max(self.from + 5.5).min(*k) }
    }

    /// Seconds of the video, after the start of the clip, with the screen split: around the last kill, after the one before it.
    fn duel(&self) -> Option<(f64, f64)> {
        let (k, before) = (*self.kills.last()?, self.kills.iter().rev().nth(1).map_or(0.0, |k| k + 0.3));
        let after = if self.slow.is_some() { 0.2 } else { 0.3 }; // then the camera may leave the victim (`plan::LEAVES`)
        Some((self.shown((k - 1.6).max(before)), self.shown((k + after).min(self.to))))
    }
}

#[derive(Default)]
pub struct Edit<'a> {
    pub clips: Vec<Clip>,
    pub lines: Option<[String; 2]>, // title and a smaller line over the first seconds; not in a vertical video
    pub vertical: bool,
    pub music: Option<&'a Music>,
    pub vary: Option<u32>, // the zoom of each kill changes with it
}

/// Seconds that each clip fades in over the one before it.
pub fn fades(clips: &[Clip], xf: f64) -> Vec<f64> {
    let mut fades = vec![0.0; clips.len()];
    for (i, pair) in clips.windows(2).enumerate() {
        let (out, into) = (&pair[0], &pair[1]);
        // Keep the cuts within one play quick. Give the change of POV a short dissolve.
        let wanted = if out.round != into.round { xf }
            else if out.enemy || into.enemy { xf.min(0.25) }
            else { CUT };
        // A short clip must never disable the transitions of the entire video.
        let tail = out.kills.last().map_or(out.length(), |k| out.length() - out.shown(*k) - 0.24);
        let lead = into.kills.first().map_or(into.length(), |k| into.shown(*k) - 0.20);
        fades[i + 1] = wanted.min(tail).min(lead).max(CUT).min(out.length() / 2.0).min(into.length() / 2.0);
    }
    fades
}

// Keep the last hit fully visible for 400 ms. A demo can end at the kill,
// so hold its final picture just long enough to finish the fade in that case.
pub(crate) fn ending(c: &Clip) -> (f64, f64) {
    let tail = c.kills.last().map_or(c.length(), |k| c.length() - c.shown(*k));
    let fade = (tail - 0.4).clamp(0.55, FADE_OUT);
    ((0.4 + fade - tail).max(0.0), fade)
}

/// Volume filters of the song (`gain` dB): it holds its breath before a kill, hits with it and settles. A few kills
/// per filter: one long expression is too deep for FFmpeg ("Invalid argument" past ~40 kills).
fn swell(gain: f64, kills: &[f64]) -> String {
    let mut out = format!("{gain:.2}");
    let mut all = vec![];
    for (i, k) in kills.iter().enumerate() {
        if i > 0 && i % 12 == 0 {
            all.push(std::mem::replace(&mut out, "0".into()));
        }
        if i == 0 || k - kills[i - 1] > 1.2 {
            out += &format!("-5*between(t,{:.3},{k:.3})*clip((t-{:.3})/0.35,0,1)", k - 0.45, k - 0.45);
        }
        let end = kills.get(i + 1).map_or(k + 2.5, |n| n.min(k + 2.5));
        out += &format!("+3.5*between(t,{k:.3},{end:.3})*exp(({k:.3}-t)*1.6)");
    }
    all.push(out);
    all.iter().map(|e| format!("volume='pow(10,({e})/20)':eval=frame")).collect::<Vec<_>>().join(",")
}

/// Joins the clips into `out` in one FFmpeg pass: opening text, slow motion, crossfades, music, loudness.
/// Every clip fills width x height: a 4:3 recording is stretched to 16:9, like playing "4:3 stretched". A vertical
/// video shows the middle of that picture over a blurred copy of it.
/// The FFmpeg filters of a color preset, to go after another one.
pub fn filter(name: &str) -> &'static str {
    match name {
        "cinema" => ",colorbalance=rs=-0.08:bs=0.1:rh=0.08:bh=-0.08,curves=all='0/0 0.25/0.2 0.75/0.8 1/1'",
        "warm" => ",colorbalance=rm=0.08:bm=-0.1:rh=0.05:bh=-0.06",
        "cold" => ",colorbalance=rm=-0.08:bm=0.1:rh=-0.04:bh=0.05",
        "noir" => ",hue=s=0,curves=all='0/0 0.25/0.16 0.75/0.84 1/1'",
        _ => "",
    }
}

pub fn compile_video(s: &Settings, ffmpeg: &Path, encoder: &str, edit: Edit, out: &Path, cancel: &AtomicBool) -> Res<()> {
    let Edit { mut clips, lines, vertical, music, vary } = edit;
    let tmp = tempfile::tempdir().map_err(err)?;
    let mut text = Text::new(tmp.path());
    let fps = s.fps;
    // In a vertical video the game is stretched to 16:9 and larger than the screen, so the sides stay out.
    let tall = s.tall.clamp(1240, 1920) & !1;
    let tall_y = (1920 - tall) * 5 / 7;
    let (w, h) = if vertical { (1080, tall) } else { (s.width, s.height) }; // the game's picture
    let fill = if vertical { format!("scale={}:{h}:out_range=tv,crop={w}:{h}", (tall * 16 / 9 + 1) & !1) } else { format!("scale={w}:{h}:out_range=tv") };
    let sounds = clips.iter().map(|c| probe(ffmpeg, &c.path)).collect::<Res<Vec<_>>>()?;
    for (c, (d, _)) in clips.iter_mut().zip(&sounds) {
        c.to = c.to.min(*d);
        c.from = c.from.max(0.0);
    }
    let n = clips.len();
    let mut fades = fades(&clips, s.crossfade);
    let cues = music.map_or(vec![], |m| {
        if s.continuous() && !vertical { vec![(0.0, 0.0)] }
        else { music::arrange(&mut clips, m, &fades, !vertical) }
    });
    if lines.is_some() && !vertical { clips[0].after_title() }
    // Snap absolute boundaries, not individual lengths. Otherwise a fraction of a
    // frame per cut can move the game sound noticeably by the end of a compilation.
    let frame = |t: f64| (t * fps as f64).round() / fps as f64;
    let (hold, fade_out) = ending(&clips[n - 1]);
    let (mut starts, mut durs, mut end) = (Vec::new(), Vec::new(), 0.0);
    for (i, c) in clips.iter().enumerate() {
        let at = end - fades[i];
        fades[i] = frame(end) - frame(at);
        end = at + c.length();
        if i == n - 1 { end += hold }
        starts.push(frame(at));
        durs.push(frame(end) - frame(at));
    }
    let hits: Vec<f64> = clips.iter().zip(&starts).flat_map(|(c, at)| c.kills.iter().map(move |k| at + c.shown(*k))).collect();
    let mut nth_kill = 0;
    let (mut inputs, mut graph, mut n_in): (Vec<String>, Vec<String>, usize) = (vec![], vec![], 0);
    let mut input = |args: Vec<String>| {
        inputs.extend(args);
        n_in += 1;
        n_in - 1
    };

    for (i, (c, (_, audio))) in clips.iter().zip(&sounds).enumerate() {
        let part = args!["-ss", format!("{:.3}", c.from), "-t", format!("{:.3}", c.to - c.from)];
        let vi = input([part.clone(), args!["-i", c.path.display()]].concat());
        // silence so concat/xfade line up
        let ai = if *audio { vi } else { input(args!["-f", "lavfi", "-t", format!("{:.3}", c.to - c.from), "-i", "anullsrc=r=48000:cl=stereo"]) };
        let mut f = vec!["setpts=PTS-STARTPTS".to_string()];
        let mut sound = "aformat=sample_rates=48000:channel_layouts=stereo,asetpts=PTS-STARTPTS".to_string();
        let pieces = c.pieces();
        if pieces.iter().any(|p| p.2 != 1.0) {
            // the last piece has no end: the clip may be a frame longer than asked
            let (mut pts, mut at) = (String::new(), 0.0);
            for (k, (a, b, factor)) in pieces.iter().enumerate() {
                let time = format!("({at:.4}+(T-{a:.4})*{factor:.5})/TB");
                pts += &if k + 1 < pieces.len() { format!("if(lt(T,{b:.4}),{time},") } else { time + &")".repeat(k) };
                at += (b - a) * factor;
            }
            f.push(format!("setpts='{pts}'"));
            let names = |p: &str| (0..pieces.len()).map(|k| format!("[s{i}{p}{k}]")).collect::<String>();
            sound += &format!(",asplit={}{};", pieces.len(), names("i"));
            for (k, (a, b, factor)) in pieces.iter().enumerate() {
                // deep sound in slow motion, the same pitch elsewhere
                let speed = match *factor { 1.0 => String::new(), x if x > 9.0 => ",volume=0".into(), x if x >= 2.0 => format!(",asetrate={:.0},aresample=48000", 48000.0 / x), x => format!(",atempo={:.5}", 1.0 / x) };
                let long = (b - a) * factor;
                sound += &format!("[s{i}i{k}]atrim={a:.4}:{b:.4},asetpts=PTS-STARTPTS{speed},apad=whole_dur={long:.4},atrim=end={long:.4}[s{i}o{k}];");
            }
            sound += &format!("{}concat=n={}:v=0:a=1", names("o"), pieces.len());
        }
        // A picture that stays has no sound: ease out the game's before it.
        if c.hold > 0.0 || i + 1 == n && hold > 0.0 {
            let end = c.shown(c.to);
            let d = (c.kills.last().map_or(end, |k| end - c.shown(*k)) - 0.12).clamp(0.02, 0.16).min(end);
            sound += &format!(",afade=t=out:st={:.5}:d={d:.5}", end - d);
        }
        let time = f.join(",");
        // Apply the wet finish in the existing render pass, before cropping and graphics.
        let matte = c.path.with_extension("wet");
        if s.weather == "rain" && matte.is_file() {
            let mi = input([part.clone(), args!["-i", matte.display()]].concat());
            // Deepen midtones and catch light on raised edges. The matte keeps the
            // sharp reflections on hands and weapon, with a softer finish on the scene.
            f.insert(0, format!("format=yuv420p,split=3[base{i}][color{i}][detail{i}];\
                [color{i}]lutyuv=y='clip((val-16)*0.76+16+135*pow(val/235,3),16,235)'[dark{i}];\
                [detail{i}]convolution=0m='0 -2 0 -1 4 -1 0 0 0':0rdiv=1,lutyuv=y='min(63,max(0,val-10)*1.6)'[glints{i}];\
                [dark{i}][glints{i}]blend=c0_mode=addition[shine{i}];\
                [{mi}:v]scale=iw*2:ih*2:in_range=tv:out_range=tv,format=yuv420p,lutyuv=y='clip((val-19)*255/216,0,255)'[wet{i}];\
                [base{i}][shine{i}][wet{i}]maskedmerge=planes=1"));
        }
        if vertical {
            let [x, y, fw, fh] = FEED;
            f.push(format!("fps={fps},split[z{i}][y{i}];[y{i}]crop=iw*{fw}:ih*{fh}:iw*{x}:ih*{y},scale=1080:{FEED_H}:out_range=tv,setsar=1,eq=saturation={},format=yuv420p[feed{i}];[z{i}]null", s.saturation));
        }
        f.push(format!("fps={fps},{fill},setsar=1,format=yuv420p,settb=AVTB"));
        // A small push towards the crosshair with each kill, and a longer one while slow motion lasts.
        let t = format!("in/{fps}");
        let (mut zoom, mut when) = (vec![], vec![]);
        for k in c.kills.iter().map(|k| c.shown(*k)) {
            nth_kill += 1;
            let much = 0.03 + vary.map_or(0.0, |v| 0.01 * crate::card::noise(v.wrapping_mul(997).wrapping_add(nth_kill)));
            zoom.push(format!("{much:.4}*between({t},{0:.3},{1:.3})*clip(({t}-{0:.3})/0.05,0,1)*exp(({k:.3}-{t})*5)*clip(({1:.3}-{t})/0.2,0,1)", k - 0.05, k + 0.6));
            when.push(format!("between(t,{:.3},{:.3})", k - 0.05, k + 0.6));
        }
        if let Some((a, b)) = c.slow.map(|k| slow_part(c, k)) {
            let (a, end) = (c.shown(c.from + a), c.shown(c.from + b) + 0.4);
            zoom.push(format!("0.055*clip(({t}-{a:.3})/0.35,0,1)*clip(({end:.3}-{t})/0.45,0,1)"));
            when.push(format!("between(t,{a:.3},{end:.3})"));
        }
        let (mut dx, mut dy) = (String::from("0"), String::from("0"));
        for k in c.hard.iter().filter(|k| s.shake && c.kills.contains(k)).map(|k| c.shown(*k)) {
            let push = format!("between({t},{k:.3},{:.3})*exp(({k:.3}-{t})*9)", k + 0.5);
            zoom.push(format!("0.012*{push}")); // room for the picture to move in
            dx += &format!("+0.01*sin(({t}-{k:.3})*95)*{push}");
            dy += &format!("+0.01*cos(({t}-{k:.3})*78)*{push}");
        }
        if !zoom.is_empty() {
            let z = format!("({})", zoom.join("+"));
            f.push(format!(
                "perspective=x0='W*({z}+{dx})':y0='H*({z}+{dy})':x1='W-W*({z}-({dx}))':y1='H*({z}+{dy})':x2='W*({z}+{dx})':y2='H-H*({z}-({dy}))':x3='W-W*({z}-({dx}))':y3='H-H*({z}-({dy}))'\
                 :eval=frame:enable='{}'", when.join("+")
            ));
        }
        let saturation = s.saturation * if c.enemy { 0.5 } else { 1.0 };
        if saturation != 1.0 || !s.filter.is_empty() {
            f.push(format!("eq=saturation={saturation}{},format=yuv420p", filter(&s.filter))); // game footage only, not the graphics
        }
        if let (false, Some(path), Some((a, b))) = (vertical, &c.beside, c.duel()) {
            // the middle of each picture, where the crosshair is, with a line between them; only my sound
            let bi = input([part.clone(), args!["-i", path.display()]].concat());
            let half = format!("crop={}:{h}", w / 2);
            // the kill feed is out of the middle: it goes over my half, fading into it
            let [x, y, fw, fh] = FEED;
            let [fx, fy, fw, fh] = [x * w as f64, y * h as f64, fw * w as f64, fh * h as f64].map(|v| v as u32 & !1);
            let mask = input(args!["-f", "lavfi", "-t", durs[i], "-i", format!("color=black:s={fw}x{fh}:r={fps}:d=0.1,format=gray,geq=lum='255*clip(X/W*3,0,1)*clip((H-Y)/H*4,0,1)',loop=-1:1")]);
            f.push(format!(
                "split=3[l{i}][j{i}][n{i}];[n{i}]crop={fw}:{fh}:{fx}:{fy}[n{i}a];[n{i}a][{mask}:v]alphamerge[n{i}b];[l{i}]{half}[l{i}b];[l{i}b][n{i}b]overlay={}:{fy},format=yuv420p[l{i}a];[{bi}:v]{time},fps={fps},{fill},setsar=1,format=yuv420p,settb=AVTB,eq=saturation={}{},format=yuv420p,{half}[r{i}];\
                 [l{i}a][r{i}]hstack,drawbox=x=iw/2-2:w=4:h=ih:c=black:t=fill[p{i}];[j{i}][p{i}]overlay=enable='between(t,{a:.3},{b:.3})',format=yuv420p", w / 2 - (w - fx), s.saturation * 0.5, filter(&s.filter)
            ));
        }
        if let (true, false, Some(end)) = (s.bars, vertical, c.cine.map(|t| c.shown(t)).filter(|t| *t > 0.0)) {
            // cinema's 2.39:1 while the camera flies
            let bar = (h.saturating_sub((w as f64 / 2.39) as u32) / 2) & !1;
            if bar > 0 {
                let bi = input(args!["-f", "lavfi", "-i", format!("color=black:s={w}x{bar}:r={fps}:d={:.3}", end + 0.1)]);
                let start = c.shown(c.camera_start);
                let out = format!("(1-pow(clip((t-{start:.3})/0.45,0,1)*clip(({end:.3}-t)/0.35,0,1),0.5))*{bar}"); // how much of them is out of the screen
                f.push(format!(
                    "null[bar{i}];[{bi}:v]split[up{i}][down{i}];[bar{i}][up{i}]overlay=0:'-{out}':eof_action=pass:enable='lt(t,{end:.3})'[half{i}];\
                     [half{i}][down{i}]overlay=0:'H-h+{out}':eof_action=pass:enable='lt(t,{end:.3})',format=yuv420p"
                ));
            }
        }
        if vertical {
            f.push(format!(
                "split[g{i}][b{i}];[b{i}]scale=270:480:force_original_aspect_ratio=increase,crop=270:480,gblur=14,eq=brightness=-0.12,\
                 scale=1080:1920[c{i}];[c{i}][g{i}]overlay=0:{tall_y}[d{i}];\
                 [d{i}][feed{i}]overlay=0:0:enable='gte(t,{:.3})',format=yuv420p", c.kills.first().map_or(1e6, |k| c.shown(*k))
            ));
        }
        let mut cards: Vec<(f64, String)> = c.card_at().zip(c.card).map(|(at, (_, n))| (c.shown(at), format!("1x{n}"))).into_iter().collect();
        cards.extend(c.word.iter().filter(|w| !w.1.is_empty()).map(|w| (c.shown(w.0) + AFTER, w.1.clone())));
        for (n, (a, label)) in cards.into_iter().enumerate() {
            // the game darkens, slowed down or stopped, and the text slams in with a deep hit
            let b = a + crate::card::SECONDS;
            let i = format!("{i}_{n}");
            let (cw, ch) = if vertical { (1080, 1920) } else { (w as usize, h as usize) };
            let file = tmp.path().join(format!("card{label}.mov"));
            if !file.exists() && n == 0 && c.card.is_some() {
                crate::card::make_style(ffmpeg, &text.font_file(Face::Anton)?, &label, cw, ch, fps, &file, &s.clutch_style)?;
            } else if !file.exists() {
                crate::card::make(ffmpeg, &text.font_file(Face::Anton)?, &label, cw, ch, fps, &file)?;
            }
            let ci = input(args!["-i", file.display()]);
            let dim = format!("pow(sin(PI/2*clip((t-{a:.3})/0.14,0,1)*clip(({b:.3}-t)/0.28,0,1)),2)");
            f.push(format!(
                "eq=brightness='-0.08*{dim}':saturation='1-0.35*{dim}':eval=frame:enable='between(t,{a:.3},{b:.3})'[k{i}];\
                 [{ci}:v]setpts=PTS-STARTPTS+{a:.3}/TB[q{i}];[k{i}][q{i}]overlay=eof_action=pass,format=yuv420p"
            ));
            let boom = input(args!["-f", "lavfi", "-t", "0.9", "-i", "aevalsrc='0.48*sin(2*PI*(38+70*exp(-t*9))*t)*exp(-t*5)':s=48000,afade=in:d=0.012,afade=out:st=0.65:d=0.25"]);
            let ms = (a * 1000.0) as i64;
            sound += &format!("[m{i}];[{boom}:a]aformat=channel_layouts=stereo,adelay={ms}|{ms}[b{i}];[m{i}][b{i}]amix=inputs=2:duration=first:normalize=0");
        }
        if let (0, false, Some([title, small])) = (i, vertical, &lines) {
            // The title rolls in like a slot machine, blurred by its own speed, and rolls out just before the kill.
            let end = (c.kills.first().map_or(5.0, |k| c.shown(*k)).min(5.5).min(durs[0]) - 0.75).min(c.card_at().map_or(f64::MAX, |t| c.shown(t) - 0.4)).max(1.2);
            let size = (h as f64 / 7.5).min(w as f64 * 0.84 / (0.46 * title.chars().count().max(1) as f64));
            let band = ((size * 1.3) as u32 + 1) & !1;
            let shade = input(args!["-f", "lavfi", "-i", format!("color=black@0.42:s={w}x{h}:r={fps}:d={:.3},format=rgba", end + 0.5)]);
            let roll = input(args!["-f", "lavfi", "-i", format!("color=white@0:s={w}x{band}:r={}:d={:.3},format=rgba", fps * 4, end + 0.5)]);
            let copies = (0..3).map(|k| {
                let y = format!("{:.1}+{band}*(-{k}+3*pow(1-clip((t-0.1)/0.9,0,1),3)-1.2*pow(clip((t-{end:.3})/0.35,0,1),2))", size * 0.15);
                text.plain(title, Face::Serif, [&format!("{size:.1}"), "(w-tw)/2", &y, "white"])
            }).collect::<Res<Vec<_>>>()?;
            f.push(format!(
                "null[o0];[{shade}:v]fade=in:d=0.25:alpha=1,fade=out:st={end:.3}:d=0.45:alpha=1[o1];\
                 [{roll}:v]{},tmix=frames=4,fps={fps}[o2];\
                 [o0][o1]overlay=eof_action=pass[o3];[o3][o2]overlay=0:(H-h)/2:eof_action=pass,format=yuv420p", copies.join(",")
            ));
            if !small.is_empty() {
                let y = format!("(h+{band})/2+h*0.012");
                f.push(text.draw(small, Face::Bold, ["h/38", "(w-tw)/2", &y, "white"], (0.75, end + 0.1), 0.9)?);
            }
        }
        let frames = (durs[i] * fps as f64).round() as u64;
        let samples = (durs[i] * 48000.0).round() as u64;
        graph.push(format!("[{vi}:v]{},tpad=stop=-1:stop_mode=clone,trim=end_frame={frames}[v{i}]", f.join(",")));
        graph.push(format!("[{ai}:a]{sound},apad=whole_len={samples},atrim=end_sample={samples}[a{i}]"));
    }

    if n == 1 {
        graph.extend(args!["[v0]null[vc]", "[a0]anull[ac]"]);
    } else {
        let (mut v, mut a) = ("v0".to_string(), "a0".to_string());
        for i in 1..n {
            let (xf, offset) = (fades[i], starts[i]);
            let (nv, na) = if i == n - 1 { ("vc".into(), "ac".into()) } else { (format!("xv{i}"), format!("xa{i}")) };
            graph.push(format!("[{v}][v{i}]xfade=transition=fade:duration={xf:.6}:offset={offset:.6}[{nv}]"));
            graph.push(format!("[{a}][a{i}]acrossfade=d={xf:.6}[{na}]"));
            (v, a) = (nv, na);
        }
    }
    let mut joined = "vc";
    if s.weather == "snow" {
        let (cw, ch) = if vertical { (1080, 1920) } else { (w, h) };
        let file = tmp.path().join("weather.mkv");
        crate::weather::make(ffmpeg, cw as usize / 4 * 2, ch as usize / 4 * 2, fps, &file)?;
        let wi = input(args!["-stream_loop", -1, "-i", file.display()]);
        // told to be of the same kind as the video: FFmpeg would convert it, and its zeros would turn everything pink
        graph.push(format!("[{wi}:v]scale={cw}:{ch},setparams=range=tv:colorspace=bt709:color_primaries=bt709:color_trc=bt709,setsar=1,format=yuv420p,settb=AVTB[wt];[vc]settb=AVTB[vw];[vw][wt]blend=all_mode=addition:shortest=1[wx]"));
        joined = "wx";
    }
    let total = frame(end);
    let fo = (total - fade_out).max(0.0);
    let picture_fade = fade_out - 1.0 / fps as f64;
    graph.push(format!(
        "[{joined}]fade=t=in:d=0.2,fade=t=out:st={fo:.3}:d={picture_fade:.5},\
         setparams=range=tv:colorspace=bt709:color_primaries=bt709:color_trc=bt709[vo]"
    ));
    let mut game = "ac";
    if s.weather == "rain" {
        // an update of CS2 may move the file: the video is made without it
        if let Ok(rain) = crate::steam::find_cs2(&s.cs2_dir).and_then(|c| crate::extra::heard(&c)) {
            let file = tmp.path().join("rain.mp3");
            std::fs::write(&file, rain).map_err(err)?;
            let ri = input(args!["-stream_loop", -1, "-t", format!("{total:.3}"), "-i", file.display()]);
            graph.push(format!("[{ri}:a]volume={RAIN}dB,aresample=48000,aformat=channel_layouts=stereo[ra];[ac][ra]amix=inputs=2:duration=first:normalize=0[ar]"));
            game = "ar";
        }
    }
    let loud = |level: i32| if s.normalize_audio { format!("loudnorm=I={level}:TP=-1.5:LRA=11,") } else { String::new() };
    if let Some(m) = music {
        // The song keeps its own ups and downs, moves with the kills and only leans back a little under the shots.
        const BLEND: f64 = 0.3; // between two parts of it
        let mut song = String::new();
        for (j, &(at, from)) in cues.iter().enumerate() {
            let (a, b) = (if j > 0 { BLEND / 2.0 } else { 0.0 }, cues.get(j + 1).map_or(total - at, |c| c.0 - at + BLEND / 2.0));
            let mi = input(args!["-stream_loop", -1, "-t", format!("{:.3}", from + b + 1.0), "-i", m.path.display()]);
            graph.push(format!("[{mi}:a]atrim={:.3}:{:.3},asetpts=PTS-STARTPTS,aformat=sample_rates=48000:channel_layouts=stereo[m{j}]", from - a, from + b));
            song = if j == 0 { "[m0]".into() } else { graph.push(format!("{song}[m{j}]acrossfade=d={BLEND}[n{j}]")); format!("[n{j}]") };
        }
        graph.push(format!("[{game}]{}aresample=48000,asplit[game][key]", loud(-18)));
        graph.push(format!(
            "{song}asetnsamples=240,\
             {}[song];\
             [song][key]sidechaincompress=threshold=0.12:ratio=2:attack=3:release=180[low];\
             [game][low]amix=inputs=2:duration=first:normalize=0,alimiter=limit=0.72:level=0[mix]", swell(m.gain, &hits)
        ));
    }
    let (from, loud) = if music.is_some() { ("mix", String::new()) } else { (game, loud(-14)) };
    graph.push(format!("[{from}]{loud}aresample=48000,afade=t=in:d=0.3,afade=t=out:st={fo:.3}:d={fade_out:.5}[aout]"));

    let script = tmp.path().join("graph.txt");
    std::fs::write(&script, graph.join(";\n")).map_err(err)?;
    let part = out.with_extension("part.mp4"); // never leave a half-written final video behind
    let mut a = args!["-loglevel", "error", "-y"];
    a.extend(inputs);
    a.extend(args!["-/filter_complex", script.display(), "-map", "[vo]", "-map", "[aout]"]);
    a.extend(encoder_args(encoder, &s.bitrate, false));
    a.extend(args![
        "-g", 2 * fps, "-color_range", "tv", "-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709",
        "-c:a", "aac", "-b:a", "192k", "-movflags", "+faststart", part.display()
    ]);
    let done = run(ffmpeg, &a, cancel).and_then(|(ok, log)| {
        if !ok {
            let log: Vec<char> = log.trim().chars().collect();
            let tail: String = log[log.len().saturating_sub(800)..].iter().collect();
            return Err(t!("FFmpeg failed while putting the video together: {tail}", "O FFmpeg falhou ao montar o vídeo: {tail}"));
        }
        std::fs::rename(&part, out).map_err(|e| t!("Could not save {}: {e}", "Não consegui salvar {}: {e}", out.display()))
    });
    let _ = std::fs::remove_file(&part);
    done
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn make(ff: &Path, out: &Path, size: &str, secs: f64, audio: bool) {
        let mut a = args!["-v", "error", "-y", "-f", "lavfi", "-i", format!("testsrc2=s={size}:r=30:d={secs}")];
        if audio {
            a.extend(args!["-f", "lavfi", "-i", format!("sine=d={secs}"), "-shortest"]);
        }
        a.push(out.display().to_string());
        assert!(run(ff, &a, &AtomicBool::new(false)).unwrap().0);
    }

    #[test]
    fn transitions_leave_the_shot_visible() {
        let play = Clip { to: 4.0, kills: vec![3.0], ..Default::default() };
        let victim = Clip { to: 2.75, kills: vec![2.0], enemy: true, ..Default::default() };
        let short = Clip { to: 0.5, kills: vec![0.2], ..victim.clone() };
        let next = Clip { round: 2, ..play.clone() };
        let clips = [play.clone(), victim.clone(), victim.clone(), short, play, next];
        let cross = fades(&clips, 0.3);
        assert_eq!(&cross[..3], &[0.0, 0.25, 0.25]);
        assert!((cross[4] - 0.06).abs() < 1e-6);
        assert_eq!(cross[5], 0.3);
        assert!(fades(&clips, 0.0)[1..].iter().all(|&fade| fade == CUT));
        // a view that ends right after the shot: the fade is over its last picture
        let brief = Clip { to: 2.34, hold: 0.25, ..victim.clone() };
        assert!(brief.length() - fades(&[brief.clone(), victim.clone()], 0.3)[1] >= 2.34 - 1e-6);
        let last = Clip { to: 1.39, kills: vec![1.0], ..victim };
        let (hold, fade) = ending(&last);
        assert!((last.length() + hold - fade - last.shown(1.0) - 0.4).abs() < 1e-6);
    }

    #[test]
    fn overlapping_clutch_and_slow_motion_use_each_frame_once() {
        let c = Clip { from: 2., to: 2.7, card: Some((2., 4)), slow: Some(2.5), kills: vec![2.5], ..Default::default() };
        let mut end = 0.;
        for (a, b, _) in c.pieces() {
            assert_eq!(a, end);
            assert!(b > a);
            end = b;
        }
        assert_eq!(end, c.to - c.from);
    }

    #[test]
    fn a_late_hit_survives_the_closing_fade() {
        let s = Settings { width: 320, height: 180, fps: 60, normalize_audio: false, ..Default::default() };
        let (ff, dir) = (s.ffmpeg_path().unwrap(), tempfile::tempdir().unwrap());
        let (source, out) = (dir.path().join("last.mp4"), dir.path().join("end.mp4"));
        let args = args!["-v", "error", "-f", "lavfi", "-i", "color=white:s=320x180:r=60:d=1.4", source.display()];
        let stop = AtomicBool::new(false);
        assert!(run(&ff, &args, &stop).unwrap().0);
        let victim = Clip { path: source, to: 1.4, kills: vec![1.0], enemy: true, ..Default::default() };
        compile_video(&s, &ff, "libx264", Edit { clips: vec![victim], ..Default::default() }, &out, &stop).unwrap();
        let (duration, audio) = probe(&ff, &out).unwrap();
        assert!(audio && (duration - 1.95).abs() < 0.05);
        let brightness = |time| gray(&ff, &out, time, [80, 40, 100, 60]);
        assert!(brightness(1.3) > 240.0 && brightness(1.68) < 175.0 && brightness(1.9) < 35.0);
    }

    #[test]
    fn the_picture_stops_after_the_last_kill() {
        let c = Clip { from: 1.0, to: 6.0, kills: vec![2.0, 4.0], freeze: true, ..Default::default() };
        assert!((c.length() - 5.0 - FREEZE).abs() < 1e-6 && (c.shown(4.0) - 3.0).abs() < 1e-6);
        assert!((c.shown(4.0 + AFTER + STILL) - 3.0 - AFTER - STILL - FREEZE).abs() < 1e-6);
    }

    /// The opening's camera starts after it became 1 against N: the text comes in with the clip, and never on a kill.
    #[test]
    fn the_clutch_text_is_always_shown() {
        let late = Clip { to: 65., kills: vec![4., 60.], card: Some((55., 2)), ..Default::default() };
        assert_eq!(late.card_at(), Some(55.));
        for (card, from) in [(-0.6, 0.0), (1.0, 2.0), (1.5, 0.5), (9.0, 0.5)] {
            let c = Clip { path: "x".into(), from, to: 8.0, kills: vec![4.0], slow: Some(4.0), card: Some((card, 3)), ..Default::default() };
            let at = c.card_at().unwrap();
            assert!(at >= from && at + CARD < 4.0 - 0.2, "{card}: {at}");
            assert!((c.shown(4.0) - (4.0 - from + CARD + 0.2)).abs() < 1e-6, "its slow moment and the kill's");
        }
    }

    #[test]
    fn swell_takes_a_compilation_of_kills() {
        let ff = Settings::default().ffmpeg_path().unwrap();
        let kills: Vec<f64> = (0..120).map(|i| 2.0 + i as f64 * 1.7).collect();
        let a = args!["-v", "error", "-f", "lavfi", "-i", "anullsrc", "-t", "1", "-af", swell(-3.0, &kills), "-f", "null", "-"];
        assert!(run(&ff, &a, &AtomicBool::new(false)).unwrap().0);
    }

    #[test]
    fn encoder_settings() {
        assert_eq!((mbit("20M"), mbit("8000k"), mbit("junk")), (20.0, 8.0, 20.0));
        assert!(encoder_args("h264_amf", "20M", false).join(" ").contains("-b:v 20M -maxrate 30M"));
    }

    /// In the finished video too, picture and sound: each kill here is a white flash with a beep.
    #[test]
    fn stretched_clip_keeps_time() {
        let s = Settings { width: 640, height: 360, fps: 60, bitrate: "4M".into(), saturation: 1.0, normalize_audio: false, ..Default::default() };
        let (ff, d) = (s.ffmpeg_path().unwrap(), tempfile::tempdir().unwrap());
        let (a, out) = (d.path().join("a.mp4"), d.path().join("out.mp4"));
        let on = |t: &str| [2.0, 4.7, 7.1].map(|k| format!("between({t},{k},{})", k + 0.1)).join("+");
        let make = args!["-v", "error", "-y", "-f", "lavfi", "-i", "color=black:s=640x360:r=60:d=9", "-f", "lavfi", "-i", format!("aevalsrc='sin(6000*t)*({})':d=9", on("t")),
            "-vf", format!("drawbox=c=white:t=fill:enable='{}'", on("t")), "-pix_fmt", "yuv420p", a.display()];
        assert!(run(&ff, &make, &AtomicBool::new(false)).unwrap().0);
        let c = Clip { path: a, from: 0.4, to: 8.5, kills: vec![2.0, 4.7, 7.1], slow: Some(7.1), bends: vec![(2.3, 4.55, 1.12), (5.0, 6.9, 0.87)], round: 1, weight: 1.0, ..Default::default() };
        compile_video(&s, &ff, &pick_encoder(&ff, "h264_amf"), Edit { clips: vec![c.clone()], ..Default::default() }, &out, &AtomicBool::new(false)).unwrap();
        let starts = |filter: &str, what: &str| -> Vec<f64> {
            let log = run(&ff, &args!["-i", out.display(), "-filter_complex", filter, "-f", "null", "-"], &AtomicBool::new(false)).unwrap().1;
            log.split(what).skip(1).filter_map(|l| l.split_whitespace().next()?.trim_end_matches('|').parse().ok()).collect()
        };
        // what ends black or silence is the flash or the beep
        let (seen, heard) = (starts("[0:v]blackdetect=d=0.3:pix_th=0.2", "black_end:"), starts("[0:a]silencedetect=n=-30dB:d=0.3", "silence_end: "));
        for (i, k) in c.kills.iter().enumerate() {
            let want = c.shown(*k);
            assert!((seen[i] - want).abs() < 0.04 && (heard[i] - want).abs() < 0.04, "kill {k}: {want:.3}, {seen:?}, {heard:?}");
        }
    }

    /// The brightness (0 to 255) of a part of the picture at `t` s; `at`: x, y, width and height.
    fn gray(ff: &Path, video: &Path, t: f64, at: [u32; 4]) -> f64 {
        let [x, y, w, h] = at;
        let a = args!["-v", "error", "-ss", format!("{t:.3}"), "-i", video.display(), "-frames:v", "1", "-vf", format!("crop={w}:{h}:{x}:{y},format=gray"), "-f", "rawvideo", "-"];
        let px = command(ff).args(a).output().unwrap().stdout;
        assert!(!px.is_empty());
        px.iter().map(|p| *p as f64).sum::<f64>() / px.len() as f64
    }

    /// My white picture and the enemy's dark one share the screen around the last kill, also in slow motion; my sound stays.
    #[test]
    fn the_screen_splits_at_the_last_kill() {
        let s = Settings { width: 640, height: 360, fps: 30, bitrate: "4M".into(), saturation: 1.0, normalize_audio: false, crossfade: 0.0, ..Default::default() };
        let (ff, d) = (s.ffmpeg_path().unwrap(), tempfile::tempdir().unwrap());
        let (mine, his, out) = (d.path().join("mine.mp4"), d.path().join("his.mp4"), d.path().join("out.mp4"));
        for (file, color) in [(&mine, "white"), (&his, "0x404040")] {
            let a = args!["-v", "error", "-y", "-f", "lavfi", "-i", format!("color={color}:s=640x480:r=60:d=7"), "-f", "lavfi", "-i", "sine=d=7", "-pix_fmt", "yuv420p", "-shortest", file.display()];
            assert!(run(&ff, &a, &AtomicBool::new(false)).unwrap().0);
        }
        let c = Clip { path: mine, beside: Some(his), from: 0.5, to: 6.5, kills: vec![2.0, 5.0], slow: Some(5.0), ..Default::default() };
        let (a, b) = c.duel().unwrap();
        assert!((a - 2.9).abs() < 1e-6 && (b - 5.1).abs() < 1e-6, "{a} {b}");
        compile_video(&s, &ff, "libx264", Edit { clips: vec![c.clone()], ..Default::default() }, &out, &AtomicBool::new(false)).unwrap();
        let (left, right) = ([40, 100, 200, 100], [400, 100, 200, 100]);
        for (t, split) in [(a - 0.3, false), (a + 0.3, true), (b - 0.2, true), (b + 0.2, false)] {
            assert!(gray(&ff, &out, t, left) > 200.0, "mine at {t}");
            assert_eq!(gray(&ff, &out, t, right) < 100.0, split, "his at {t}");
        }
        let (dur, audio) = probe(&ff, &out).unwrap();
        assert!(audio && (dur - c.length()).abs() < 0.1, "{dur} {}", c.length());
        // two kills close together: the screen splits only after the first
        assert!(Clip { kills: vec![4.6, 5.0], slow: None, ..c }.duel().unwrap().0 > 4.3);
    }

    /// A kill shown again 4 times slower, from a clip with 4 times the frames: the right length, sound, and no frame twice.
    #[test]
    fn a_replay_is_slow_without_repeated_frames() {
        let s = Settings { width: 640, height: 360, fps: 30, bitrate: "8M".into(), saturation: 1.0, normalize_audio: false, crossfade: 0.0, ..Default::default() };
        let (ff, d) = (s.ffmpeg_path().unwrap(), tempfile::tempdir().unwrap());
        let (file, out) = (d.path().join("a.mp4"), d.path().join("out.mp4"));
        // a ramp that moves by several pixels with every frame
        let a = args!["-v", "error", "-y", "-f", "lavfi", "-i", "color=black:s=640x360:r=120:d=1,format=gray,geq=lum='mod(X*2+N*24,256)'", "-f", "lavfi", "-i", "sine=d=1", "-pix_fmt", "yuv420p", file.display()];
        assert!(run(&ff, &a, &AtomicBool::new(false)).unwrap().0);
        let frozen = |rate: u32| {
            let c = Clip { path: file.clone(), to: 1.0, kills: vec![0.6], rate, ..Default::default() };
            assert!((c.length() - rate as f64).abs() < 1e-6 && (c.shown(0.6) - 0.6 * rate as f64).abs() < 1e-6);
            compile_video(&s, &ff, "libx264", Edit { clips: vec![c], ..Default::default() }, &out, &AtomicBool::new(false)).unwrap();
            let (dur, audio) = probe(&ff, &out).unwrap();
            assert!(audio && (dur - rate as f64).abs() < 0.1, "{dur}");
            // without the fades of the video, where everything is black
            let log = run(&ff, &args!["-ss", "0.3", "-t", rate as f64 - 1.3, "-i", out.display(), "-vf", "mpdecimate=max=0", "-f", "null", "-"], &AtomicBool::new(false)).unwrap().1;
            let left: f64 = log.rsplit("frame=").next().unwrap().split_whitespace().next().unwrap().parse().unwrap();
            left / ((rate as f64 - 1.3) * 30.0)
        };
        assert!(frozen(4) > 0.95);
        assert!(frozen(8) < 0.6, "with too few frames this check does see the repeated ones");
    }

    #[test]
    fn bars_only_while_the_camera_flies() {
        let s = Settings { width: 640, height: 360, fps: 30, bitrate: "4M".into(), saturation: 1.0, normalize_audio: false, bars: true, ..Default::default() };
        let (ff, d) = (s.ffmpeg_path().unwrap(), tempfile::tempdir().unwrap());
        let (file, out) = (d.path().join("a.mp4"), d.path().join("out.mp4"));
        assert!(run(&ff, &args!["-v", "error", "-y", "-f", "lavfi", "-i", "color=white:s=640x360:r=30:d=5", "-pix_fmt", "yuv420p", file.display()], &AtomicBool::new(false)).unwrap().0);
        let c = Clip { path: file, to: 5.0, kills: vec![3.0], cine: Some(2.0), ..Default::default() };
        let edge = |s: &Settings, t: f64| -> [bool; 3] {
            compile_video(s, &ff, "libx264", Edit { clips: vec![c.clone()], ..Default::default() }, &out, &AtomicBool::new(false)).unwrap();
            [4, 170, 336].map(|y| gray(&ff, &out, t, [100, y, 400, 20]) < 60.0)
        };
        assert_eq!(edge(&s, 1.0), [true, false, true]);
        assert_eq!(edge(&s, 2.3), [false; 3]);
        assert_eq!(edge(&Settings { bars: false, ..s.clone() }, 1.0), [false; 3]);
    }

    #[test]
    fn joins_and_stretches() {
        let s = Settings { width: 1280, height: 720, fps: 30, bitrate: "8M".into(), crossfade: 0.5, ..Default::default() };
        let ff = s.ffmpeg_path().unwrap();
        let d = tempfile::tempdir().unwrap();
        let (a, b, out) = (d.path().join("a b.mp4"), d.path().join("c.mp4"), d.path().join("final.mp4"));
        make(&ff, &a, "640x360", 3.0, true);
        make(&ff, &b, "1280x960", 2.0, false); // 4:3 recording, silent
        let clip = |p: &Path, slow: Option<f64>| Clip { path: p.into(), to: 9.0, kills: std::iter::once(1.0).chain(slow).collect(), slow, least: (0.4, 0.4), weight: 1.0, ..Default::default() };
        let clips: Vec<Clip> = [clip(&a, Some(1.5)), clip(&b, None)].into_iter().enumerate().map(|(i, c)| Clip { round: i as i32, ..c }).collect();
        let enc = pick_encoder(&ff, "h264_amf");
        let go = |s: &Settings, e: Edit| compile_video(s, &ff, &enc, Edit { clips: clips.to_vec(), ..e }, &out, &AtomicBool::new(false));
        let lines = || Some(["Eu - BEST Mirage PLAYS".into(), "it's 100% ok 😀 名前".into()]);
        go(&s, Edit { lines: lines(), ..Default::default() }).unwrap();
        let (dur, audio) = probe(&ff, &out).unwrap();
        assert!(audio && (dur - 5.3).abs() < 0.2, "{dur}"); // clips + slow motion - crossfade
        let size = || run(&ff, &args!["-i", out.display()], &AtomicBool::new(false)).unwrap().1;
        assert!(size().contains("1280x720 [SAR 1:1 DAR 16:9]") && size().contains("yuv420p(tv, bt709"), "{}", size());

        // 120 beats per minute, the first one at 0.2 s: the kills and the cut move to a beat.
        let song = d.path().join("song.wav");
        let beats = args!["-v", "error", "-y", "-f", "lavfi", "-i", "aevalsrc='sin(5000*t)*exp(-30*mod(t+0.3,0.5))':d=20", song.display()];
        assert!(run(&ff, &beats, &AtomicBool::new(false)).unwrap().0);
        let m = Music::load(&ff, &song).unwrap();
        assert!((m.bpm - 120.0).abs() < 1.0, "{}", m.bpm);
        let plain = Settings { crossfade: 0.0, saturation: 1.0, ..s.clone() };
        go(&plain, Edit { lines: lines(), vertical: true, music: Some(&m), ..Default::default() }).unwrap();
        assert!(size().contains("1080x1920"), "{}", size());
        let dur = probe(&ff, &out).unwrap().0;
        assert!(dur > 2.5 && dur < 5.9, "{dur}");
        assert!(Music::load(&ff, &out.with_extension("txt")).is_err());
        // The viewmodel matte travels through the same cuts and slow motion as the clip.
        make(&ff, &d.path().join("matte.mp4"), "320x180", 3.0, false);
        std::fs::rename(d.path().join("matte.mp4"), a.with_extension("wet")).unwrap();
        for (filter, weather, vertical) in [("cinema", "rain", false), ("", "rain", true), ("noir", "snow", true), ("warm", "", false), ("cold", "", false)] {
            go(&Settings { filter: filter.into(), weather: weather.into(), ..s.clone() }, Edit { vertical, ..Default::default() }).unwrap();
        }
        // the snow is only light: it once turned the whole video pink
        let color = |weather: &str| {
            go(&Settings { weather: weather.into(), ..s.clone() }, Edit::default()).unwrap();
            let one = d.path().join("one.rgb");
            assert!(run(&ff, &args!["-v", "error", "-y", "-i", out.display(), "-vf", "scale=1:1:flags=area", "-frames:v", 1, "-pix_fmt", "rgb24", "-f", "rawvideo", one.display()], &AtomicBool::new(false)).unwrap().0);
            std::fs::read(one).unwrap()
        };
        let (clear, snow) = (color(""), color("snow"));
        assert!(clear.iter().zip(&snow).all(|(a, b)| a.abs_diff(*b) < 12), "{clear:?} {snow:?}");
        // Every small effect at once, with the picture stopped at the last kill of the first clip.
        let all = Settings { shake: true, crossfade: 0.0, ..s.clone() };
        for vertical in [false, true] {
            let mut clips = clips.clone();
            let c = &mut clips[0];
            (c.freeze, c.slow, c.cine, c.hard, c.word) = (true, None, Some(0.8), c.kills.clone(), Some((1.5, "ACE".into())));
            compile_video(&all, &ff, &enc, Edit { clips, vertical, vary: Some(3), ..Default::default() }, &out, &AtomicBool::new(false)).unwrap();
            let dur = probe(&ff, &out).unwrap().0;
            assert!((dur - (5.0 + FREEZE - CUT)).abs() < 0.2, "{dur}");
        }
        let stop = compile_video(&s, &ff, &enc, Edit { clips: clips.to_vec(), ..Default::default() }, &out, &AtomicBool::new(true));
        assert_eq!(stop.unwrap_err(), cancelled());
        assert!(std::fs::read_dir(d.path()).unwrap().flatten().all(|f| !f.file_name().to_string_lossy().contains(".part")));
    }
}

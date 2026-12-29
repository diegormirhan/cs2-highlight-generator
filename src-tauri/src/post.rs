//! Post-processing with FFmpeg: encoder probing, overlays, intro card, crossfades, loudness, final encode.
use crate::config::{err, Res, Settings};
use crate::music::{self, Music};
use crate::transitions::{self, Join, Kind};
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
/// The most slow motion takes, in seconds of the game, to come and to go: half of it on each side of where it would start at once.
pub const EASE: (f64, f64) = (0.2, 0.25);

const BT709: &str = "colorspace=bt709:color_primaries=bt709:color_trc=bt709";
const START: &str = "setpts=PTS-STARTPTS";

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
    static CACHE: crate::file_cache::FileCache<(f64, bool)> = std::sync::Mutex::new(Vec::new());
    crate::file_cache::cached(&CACHE, 512, path, &ffmpeg.to_string_lossy(), || probe_file(ffmpeg, path))
}

fn probe_file(ffmpeg: &Path, path: &Path) -> Res<(f64, bool)> {
    // With no output this reads only the header. Wait for process completion
    // directly instead of writing a temp log and polling at 50 ms intervals.
    static DURATION: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(||
        Regex::new(r"Duration: (\d+):(\d+):([\d.]+)").unwrap());
    let result = command(ffmpeg).args(["-hide_banner", "-i"]).arg(path).output()
        .map_err(|e| t!("Could not run FFmpeg: {e}", "Não consegui rodar o FFmpeg: {e}"))?;
    let log = String::from_utf8_lossy(&result.stderr);
    let c = DURATION.captures(&log)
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
pub(crate) fn fpath(p: &Path) -> String {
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

/// The frames of a clip under its "1x3": they are read on their own, changed, and put back.
struct Stretch { from: f64, skip: f64, first: u64, frames: u64, fps: u32 } // from, skip: seconds of the file

impl Stretch {
    /// Arguments that give them in RGBA, with `gun` in the alpha, from the `inputs` and the filters `f` of the clip, whose first
    /// input is `vi` in the whole video. Everything before `skip` is left unread: a round can be minutes long.
    fn read(&self, ffmpeg: &Path, inputs: &[String], vi: usize, f: &[String], gun: Option<&str>) -> Res<Vec<String>> {
        static INPUT: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| Regex::new(r"\[(\d+):v\](setpts=PTS-STARTPTS|setparams=[^,]+,setpts=PTS-STARTPTS)?").unwrap());
        // Where each file really starts. With -copyts the times are the ones of the file, wherever it is read from.
        let (mut args, mut starts) = (args!["-copyts"], vec![]);
        for (k, a) in inputs.iter().enumerate() {
            let after = |name: &str| k > 0 && inputs[k - 1] == name;
            let file = after("-i") && inputs.get(k.wrapping_sub(5)).is_some_and(|x| x == "-ss");
            args.push(if after("-ss") { format!("{:.3}", self.from + self.skip) } else { a.clone() });
            if after("-i") { starts.push(if file { first_pts(ffmpeg, Path::new(a), &inputs[k - 4])? } else { 0 }) }
        }
        let begin = |n: usize| format!("setpts=PTS-({})", starts[n]);
        let (fps, a, b) = (self.fps, (self.first as f64 - 0.5).max(0.0) / self.fps as f64, (self.first + self.frames) as f64 - 0.5);
        let cut = format!("tpad=stop=-1:stop_mode=clone,trim=start={a:.6}:end={:.6},settb=AVTB,setpts=N/{fps}/TB", b / fps as f64);
        let rgba = format!("scale=flags={},format=rgba", crate::clutch::EXACT);
        // the zoom goes by the number of the frame: it is told where it begins
        let zero = self.first.saturating_sub(fps as u64 / 10);
        let f = f.iter().map(|x| if x.starts_with("perspective=") {
            format!("select='gte(t,{:.6})',{}", (zero as f64 - 0.5) / fps as f64, x.replace("in/", &format!("(in+{zero})/")))
        } else { x.clone() }).collect::<Vec<_>>().join(",");
        let own = |x: &str| INPUT.replace_all(x, |c: &regex::Captures| {
            let n = c[1].parse::<usize>().unwrap() - vi;
            format!("[{n}:v]{}", c.get(2).map_or(String::new(), |s| s.as_str().replace(START, &begin(n))))
        }).into_owned();
        let picture = own(&format!("[{vi}:v]")) + &own(&f).replace(START, &begin(0));
        args.extend(args!["-filter_complex", match gun {
            Some(gun) => format!("{picture},{cut},{rgba}[a];{},{cut}[b];[a][b]alphamerge[o]", own(gun)),
            None => format!("{picture},{cut},{rgba}[o]"),
        }, "-map", "[o]"]);
        Ok(args)
    }

    /// The filters that put input `ci` in their place, in clip `i`. `interleave` has no frame rate, which `xfade` asks for, and `fps`
    /// may lose the last frame: there is one more.
    fn replace(&self, ci: usize, i: usize) -> String {
        let (fps, first) = (self.fps, self.first);
        let at = |n: u64| (n as f64 - 0.5) / fps as f64;
        format!("setsar=1,tpad=stop=1:stop_mode=clone,select='lt(t,{:.6})+gte(t,{:.6})'[k{i}];[{ci}:v]setparams=range=tv:{BT709},setsar=1,settb=AVTB,setpts=(N+{first})/{fps}/TB[q{i}];\
            [k{i}][q{i}]interleave,fps={fps},settb=AVTB", at(first), at(first + self.frames))
    }
}

/// The time of the first frame from second `from` on, in the units of the file.
fn first_pts(ffmpeg: &Path, file: &Path, from: &str) -> Res<i64> {
    static PTS: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| Regex::new(r" pts:\s*(-?\d+)").unwrap());
    let log = run(ffmpeg, &args!["-copyts", "-ss", from, "-i", file.display(), "-an", "-frames:v", 1, "-vf", "showinfo", "-f", "null", "-"], &AtomicBool::new(false))?.1;
    PTS.captures(&log).and_then(|c| c[1].parse().ok()).ok_or_else(|| t!("Unreadable clip: {}", "Clipe ilegível: {}", file.display()))
}

/// drawtext filters; each string goes to its own file (textfile= avoids escaping player names).
struct Text<'a> {
    dir: &'a Path,
    n: usize,
}

#[derive(Clone, Copy)]
enum Face {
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

/// Part of a clip: seconds after its `from`, and how many times longer it is shown at its start and at its end.
pub(crate) type Piece = (f64, f64, f64, f64);

/// How long the first `t` seconds of a piece are shown for. Between two speeds the curve is soft at both ends.
fn stretched(&(a, b, from, to): &Piece, t: f64) -> f64 {
    let (long, t) = (b - a, t.clamp(0.0, b - a));
    let u = t / long;
    from * t + (to - from) * long * (u.powi(3) - u.powi(4) / 2.0)
}

#[derive(Clone, Default)]
pub struct Clip {
    pub pov: Option<(i32, i32)>, // first local demo tick and slot for a map title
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
    pub(crate) fn card_at(&self) -> Option<f64> {
        let (start, _) = self.card?;
        // In a continuous round the player may have kills before going 1xN.
        let next = self.kills.iter().find(|&&k| k >= start).or(self.kills.last())?;
        Some(start.max(self.from + 0.3).min(next - CARD - 0.3).max(self.from))
    }

    /// How many times longer than recorded it is shown, outside of its slow moments.
    pub fn pace(&self) -> f64 {
        self.rate.max(1) as f64
    }

    /// The slow moments, in seconds after `self.from`: where each starts to slow down, is slow, starts to speed up and is over.
    /// Each curve goes as far out of the moment as into it, so they last what they would with steps: the kill stays on its hit.
    pub fn slowed(&self) -> Vec<[f64; 4]> {
        let end = self.to - self.from;
        let mut all: Vec<(f64, f64)> = self.card_at().map(|a| (a - self.from, (a - self.from + CARD).min(end))).into_iter().chain(self.slow.map(|k| slow_part(self, k))).collect();
        all.sort_by(|a, b| a.0.total_cmp(&b.0));
        // A short lead-in can put the clutch card over the slow motion: each source frame belongs to exactly one.
        let mut at = 0.0;
        for s in &mut all { (s.0, at) = (s.0.max(at), s.1.max(at)) }
        all.retain(|s| s.1 > s.0);
        (0..all.len()).map(|i| {
            let ((a, b), kills) = (all[i], self.kills.iter().map(|k| k - self.from));
            // no curve reaches another kill, whose time would change, nor the next slow moment
            let mut before = a - kills.clone().filter(|k| *k <= a).fold(0.0, f64::max);
            let mut after = kills.filter(|k| *k >= b).fold(end, f64::min) - b;
            if i > 0 { before = before.min((a - all[i - 1].1) / 2.0) }
            if let Some(next) = all.get(i + 1) { after = after.min((next.0 - b) / 2.0) }
            let (x, y) = (EASE.0.min(before).min((b - a) / 2.0), EASE.1.min(after).min((b - a) / 2.0));
            [a - x, a + x, b - y, b + y]
        }).collect()
    }

    /// The used part as stretches, in order.
    pub(crate) fn pieces(&self) -> Vec<Piece> {
        let mut marks: Vec<Piece> = self.bends.iter().map(|b| (b.0 - self.from, b.1 - self.from, b.2, b.2)).collect();
        marks.extend(self.slowed().iter().flat_map(|s| [(s[0], s[1], 1.0, 2.0), (s[1], s[2], 2.0, 2.0), (s[2], s[3], 2.0, 1.0)]));
        marks.extend(freeze_part(self).map(|(a, b)| (a, b, 1.0 + FREEZE / STILL, 1.0 + FREEZE / STILL)));
        marks.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (mut out, mut at) = (vec![], 0.0);
        for (a, b, from, to) in marks {
            let (a, b) = (a.max(at), b.min(self.to - self.from));
            if b - a < 1e-6 { continue }
            if a - at > 1e-6 {
                out.push((at, a, self.pace(), self.pace()));
            }
            out.push((a, b, from, to));
            at = b;
        }
        if self.to - self.from - at > 1e-6 {
            out.push((at, self.to - self.from, self.pace(), self.pace()));
        }
        out
    }

    /// Where second `t` of the file falls after the start of the clip in the video.
    pub fn shown(&self, t: f64) -> f64 {
        let t = t - self.from;
        self.pieces().iter().map(|p| stretched(p, t - p.0)).sum()
    }

    pub fn length(&self) -> f64 {
        self.shown(self.to) + self.hold
    }

    /// When the clutch's text comes in, after the start of the clip in the video.
    pub fn text_at(&self) -> Option<f64> {
        self.card_at().map(|a| self.shown(a))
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
    pub vary: u32, // the zoom of each kill changes with it
    pub nth_title: u32, // the "1x3" made before this video
    pub scene: Option<&'a dyn Fn(&Clip) -> Option<crate::clutch::Scene>>, // the camera and the floor of a map title, read where it is drawn
    pub joins: Vec<Kind>, // how each clip after the first comes in; empty = chosen here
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

// Keep the last hit fully visible for 0.7 s. A demo can end at the kill,
// so hold its final picture just long enough to finish the fade in that case.
pub(crate) fn ending(c: &Clip) -> (f64, f64) {
    let tail = c.kills.last().map_or(c.length(), |k| c.length() - c.shown(*k));
    ((0.7 + FADE_OUT - tail).max(0.0), FADE_OUT)
}

/// The sound of a slow moment of `c`, read at the speed of its picture: it gets deep as that slows down, and comes back.
/// Two channels of 48000 floats a second. Returns how many of each: counted from the same sample as the sound around it, or the joins would click.
fn slow_sound(ffmpeg: &Path, c: &Clip, pieces: &[Piece], out: &Path) -> Res<usize> {
    use std::io::{BufWriter, Write};

    let (first, last) = (samples(pieces[0].0), samples(pieces[pieces.len() - 1].1));
    let skip = first.saturating_sub(1); // the one before is used too
    let pcm = command(ffmpeg).args(args!["-v", "error", "-ss", format!("{:.3}", c.from), "-i", c.path.display(), "-vn",
        "-af", format!("{SOUND},atrim=start_sample={skip}:end_sample={}", last + 4), "-f", "f32le", "-"]).output().map_err(err)?.stdout;
    let (pcm, _) = pcm.as_chunks::<4>();
    let at = |i: usize, side: usize| {
        let index = (i * 2 + side).min(pcm.len().saturating_sub(2) + side);
        pcm.get(index).copied().map(f32::from_le_bytes).unwrap_or(0.0) as f64
    };
    let n = samples(pieces.iter().map(|p| stretched(p, p.1 - p.0)).sum());
    let pace = |t: f64| {
        let (start, end, from, to) = pieces.iter().find(|p| t < p.1).unwrap_or(&pieces[pieces.len() - 1]);
        let u = ((t - start) / (end - start)).clamp(0.0, 1.0);
        from + (to - from) * u * u * (3.0 - 2.0 * u)
    };
    let step = pieces.iter().map(|p| stretched(p, p.1 - p.0)).sum::<f64>() / n as f64;
    let mut sound = BufWriter::new(std::fs::File::create(out).map_err(err)?);
    let mut t = first as f64 / 48000.0;
    for _ in 0..n {
        let i = (t * 48000.0 - skip as f64).max(0.0);
        let (n, f) = (i as usize, i.fract());
        for side in 0..2 {
            let [p, q, r, s] = [n.saturating_sub(1), n, n + 1, n + 2].map(|k| at(k, side));
            let v = q + f / 2.0 * (r - p + f * (2.0 * p - 5.0 * q + 4.0 * r - s + f * (3.0 * (q - r) + s - p)));
            sound.write_all(&(v as f32).to_le_bytes()).map_err(err)?;
        }
        t += step / pace(t + step / pace(t) / 2.0);
    }
    sound.flush().map_err(err)?;
    Ok(n)
}

/// How many samples of sound `t` seconds are.
fn samples(t: f64) -> usize { (t * 48000.0).round() as usize }

/// The first filters of the sound of a clip.
const SOUND: &str = "aformat=sample_rates=48000:channel_layouts=stereo,asetpts=PTS-STARTPTS";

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

fn no_memory(log: &str) -> bool {
    let lower = log.to_ascii_lowercase();
    ["cannot allocate memory", "out of memory", "not enough memory", "error code: -12 (", "return code -12 ("]
        .iter().any(|msg| lower.contains(msg))
}

// A retry only reruns the final FFmpeg command, with the very same cuts and effects.
fn assemble(cancel: &AtomicBool, mut encode: impl FnMut(bool) -> Res<(bool, String)>) -> Res<(bool, String)> {
    if cancel.load(Relaxed) { return Err(cancelled().into()); }
    let first = encode(false)?;
    if first.0 || !no_memory(&first.1) { return Ok(first); }
    if cancel.load(Relaxed) { return Err(cancelled().into()); }
    encode(true)
}

pub fn compile_video(s: &Settings, ffmpeg: &Path, encoder: &str, edit: Edit, out: &Path, cancel: &AtomicBool) -> Res<()> {
    let Edit { mut clips, lines, vertical, music, vary, mut nth_title, scene, joins } = edit;
    let tmp = tempfile::tempdir().map_err(err)?;
    let mut text = Text::new(tmp.path());
    let fps = s.fps;
    // In a vertical video the game is stretched to 16:9 and larger than the screen, so the sides stay out.
    let tall = 1500; // gameplay height on the 1080 x 1920 canvas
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
    let mut cues = music.filter(|_| vertical || !s.continuous()).map_or(vec![], |m| music::arrange(&mut clips, m, &fades, !vertical));
    let follows = !cues.is_empty();
    if !follows { cues.push((0.0, 0.0)) } // the song just plays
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
    let in_frames = |t: f64| (t * fps as f64).round() as usize;
    // How each round comes in. Every cut is where it was: only what is seen around it changes.
    let mut changes: Vec<Option<Join>> = clips.iter().map(|_| None).collect();
    let own: Vec<usize> = (1..n).filter(|i| clips[i - 1].round != clips[*i].round && fades[*i] >= 0.2).collect();
    // Each scene probe launches a decoder. Keep at most two alive even for compilations.
    let mut used = vec![];
    for pair in own.chunks(2) {
        if cancel.load(Relaxed) { return Err(cancelled().into()); }
        let seen = std::thread::scope(|scope| {
            let see = |i: usize| transitions::see(ffmpeg, &clips[i - 1], &clips[i], fades[i]);
            let second = pair.get(1).map(|&i| scope.spawn(move || see(i)));
            let first = see(pair[0]);
            std::iter::once(first).chain(second.map(|job| job.join().unwrap()))
        });
        for (&i, scenes) in pair.iter().zip(seen) {
            let beat = music.filter(|_| follows).map(|m| m.mark(cues[0].1 + starts[i] + fades[i] / 2.0));
            let kind = joins.get(i - 1).copied().unwrap_or_else(|| transitions::choose(beat, &scenes.0, &scenes.1, &used));
            used.push(kind);
            changes[i] = Some(Join::new(kind, in_frames(fades[i]), fps, scenes));
        }
    }
    let hits: Vec<f64> = clips.iter().zip(&starts).flat_map(|(c, at)| c.kills.iter().map(move |k| at + c.shown(*k))).collect();
    let mut nth_kill = 0;
    let (inputs, mut graph, mut n_in) = (std::cell::RefCell::new(Vec::<String>::new()), Vec::<String>::new(), 0);
    let mut decoders = vec![];
    let mut input = |args: Vec<String>| {
        let mut inputs = inputs.borrow_mut();
        // Put the decoder limit before -ss so Stretch::read still recognizes the seek.
        if !args.iter().any(|v| matches!(v.as_str(), "-vn" | "-f")) {
            inputs.push("-threads:v".into());
            decoders.push(inputs.len());
            inputs.push(if n > 8 { "1" } else { "2" }.into());
        }
        inputs.extend(args);
        n_in += 1;
        n_in - 1
    };

    for (i, (c, (_, audio))) in clips.iter().zip(&sounds).enumerate() {
        let own = inputs.borrow().len(); // where its inputs begin
        let part = args!["-ss", format!("{:.3}", c.from), "-t", format!("{:.3}", c.to - c.from)];
        let vi = input([part.clone(), args!["-i", c.path.display()]].concat());
        // The sound is read apart: the filters ask for it seconds before its picture, and in one input all the pictures up to there would wait in the memory.
        // Without any, silence so that everything lines up.
        let ai = if *audio { input([part.clone(), args!["-vn", "-i", c.path.display()]].concat()) } else { input(args!["-f", "lavfi", "-t", format!("{:.3}", c.to - c.from), "-i", "anullsrc=r=48000:cl=stereo"]) };
        // told its colors, as the "1x3" that goes in it is: FFmpeg would convert one of them
        let mut f = vec![format!("setparams={BT709},{START}")];
        let mut sound = SOUND.to_string();
        let pieces = c.pieces();
        if pieces.iter().any(|p| p.2 != 1.0) {
            // the last piece has no end: the clip may be a frame longer than asked
            let (mut pts, mut at) = (String::new(), 0.0);
            for (k, p) in pieces.iter().enumerate() {
                let (a, b, from, to) = p;
                let curve = if from == to { String::new() } else { let u = format!("((T-{a:.4})/{:.5})", b - a); format!("+{:.5}*(pow({u},3)-pow({u},4)/2)", (to - from) * (b - a)) };
                let time = format!("({at:.4}+(T-{a:.4})*{from:.5}{curve})/TB");
                pts += &if k + 1 < pieces.len() { format!("if(lt(T,{b:.4}),{time},") } else { time + &")".repeat(k) };
                at += stretched(p, b - a);
            }
            f.push(format!("setpts='{pts}'"));
            // deep sound in slow motion, the same pitch elsewhere: the first is read apart, as a filter cannot change its speed
            let slow = if *audio { c.slowed() } else { vec![] };
            let of = |p: &Piece| slow.iter().position(|s| p.2 + p.3 >= 3.0 && p.0 > s[0] - 1e-6 && p.1 < s[3] + 1e-6);
            let parts: Vec<&[Piece]> = pieces.chunk_by(|a, b| of(a).is_some() && of(a) == of(b)).collect();
            let plain: Vec<usize> = (0..parts.len()).filter(|k| of(&parts[*k][0]).is_none()).collect();
            if !plain.is_empty() { sound += &format!(",asplit={}{};", plain.len(), plain.iter().map(|k| format!("[s{i}i{k}]")).collect::<String>()) } else { sound += ",anullsink;" }
            for (k, part) in parts.iter().enumerate() {
                let long: f64 = part.iter().map(|p| stretched(p, p.1 - p.0)).sum();
                let (a, b, factor) = (part[0].0, part[part.len() - 1].1, long / (part[part.len() - 1].1 - part[0].0));
                if of(&part[0]).is_some() {
                    let file = tmp.path().join(format!("slow{i}_{k}.f32"));
                    let count = slow_sound(ffmpeg, c, part, &file)?;
                    let si = input(args!["-f", "f32le", "-ar", "48000", "-ac", "2", "-i", file.display()]);
                    sound += &format!("[{si}:a]aformat=sample_rates=48000:channel_layouts=stereo,apad=whole_len={count},atrim=end_sample={count}[s{i}o{k}];");
                    continue;
                }
                let speed = match factor { 1.0 => String::new(), x if x > 9.0 => ",volume=0".into(), x if x >= 2.0 => format!(",asetrate={:.0},aresample=48000", 48000.0 / x), x => format!(",atempo={:.5}", 1.0 / x) };
                let (a, b) = (samples(a), samples(b));
                let count = if factor == 1.0 { b - a } else { samples(long) };
                sound += &format!("[s{i}i{k}]atrim=start_sample={a}:end_sample={b},asetpts=PTS-STARTPTS{speed},apad=whole_len={count},atrim=end_sample={count}[s{i}o{k}];");
            }
            sound += &format!("{}concat=n={}:v=0:a=1", (0..parts.len()).map(|k| format!("[s{i}o{k}]")).collect::<String>(), parts.len());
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
            let much = 0.03 + 0.01 * crate::card::noise(vary.wrapping_mul(997).wrapping_add(nth_kill));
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
        let mut moves = String::new();
        if !zoom.is_empty() {
            let z = format!("({})", zoom.join("+"));
            moves = format!(
                "perspective=x0='W*({z}+{dx})':y0='H*({z}+{dy})':x1='W-W*({z}-({dx}))':y1='H*({z}+{dy})':x2='W*({z}+{dx})':y2='H-H*({z}-({dy}))':x3='W-W*({z}-({dx}))':y3='H-H*({z}-({dy}))'\
                 :eval=frame:enable='{}',", when.join("+")
            );
            f.push(moves.trim_end_matches(',').into());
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
        // The weapon and my hands. What is dark in them is missing there: growing and shrinking back closes the holes and keeps the outline.
        let cut_out = |mi: usize| {
            let place = if vertical { format!("pad=1080:1920:0:{tall_y}:black,") } else { String::new() };
            format!("[{mi}:v]{time},fps={fps},format=gray,{}{}{fill},setsar=1,{place}format=gray", "dilation,".repeat(5), "erosion,".repeat(4))
        };
        let size = if vertical { (1080, 1920) } else { (w as usize, h as usize) };
        if let Some((at, (_, enemies))) = c.card_at().zip(c.card) {
            // one cut short before the title has no picture to give: the text goes over the weapon
            let gun = (matte.is_file() && probe(ffmpeg, &matte).is_ok_and(|(long, _)| long > at + 0.1)).then(|| {
                let mi = input([part.clone(), args!["-i", matte.display()]].concat());
                format!("{},lut=y='255-clip((val-110)*3,0,255)'", cut_out(mi))
            });
            let scene = scene.filter(|_| crate::clutch::uses_map(&s.clutch_style, nth_title)).and_then(|read| read(c));
            let stage = crate::clutch::Stage { ffmpeg, dir: tmp.path(), label: &format!("1x{enemies}"), w: size.0, h: size.1, scene: scene.as_ref() };
            let effect = crate::clutch::effect(&s.clutch_style, nth_title, &stage)?;
            nth_title += 1;
            let first = (c.shown(at) * fps as f64).round() as u64;
            let stretch = Stretch { from: c.from, skip: (at - c.from - 0.3).max(0.0), first, frames: (crate::card::SECONDS * fps as f64).round() as u64, fps };
            let read = stretch.read(ffmpeg, &inputs.borrow()[own..], vi, &f, gun.as_deref())?;
            let film = tmp.path().join(format!("1xn{i}.mkv"));
            crate::clutch::play(ffmpeg, &read, &effect, size, fps, &film, cancel)?;
            let ci = input(args!["-i", film.display()]);
            f.push(stretch.replace(ci, i));
        }
        let cards = c.word.iter().filter(|w| !w.1.is_empty()).map(|w| (c.shown(w.0) + AFTER, w.1.clone()));
        for (n, (a, label)) in cards.enumerate() {
            // the game darkens, slowed down or stopped, and the text comes in with a deep hit
            let b = a + crate::card::SECONDS;
            let i = format!("{i}_{n}");
            let file = tmp.path().join(format!("card{label}.mov"));
            if !file.exists() {
                crate::card::make(ffmpeg, &text.font_file(Face::Serif)?, &label, size, fps, &file)?;
            }
            let ci = input(args!["-i", file.display()]);
            let dim = format!("pow(sin(PI/2*clip((t-{a:.3})/0.14,0,1)*clip(({b:.3}-t)/0.28,0,1)),2)");
            f.push(format!(
                "eq=brightness='-0.08*{dim}':saturation='1-0.35*{dim}':eval=frame:enable='between(t,{a:.3},{b:.3})'[k{i}];\
                 [{ci}:v]setpts=PTS-STARTPTS+{a:.3}/TB[q{i}];[k{i}][q{i}]overlay=eof_action=pass,format=yuv420p"
            ));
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
        if let Some(j) = changes.get(i + 1).and_then(Option::as_ref).filter(|j| j.kind == Kind::Weapon && matte.is_file()) {
            let mi = input([part.clone(), args!["-i", matte.display()]].concat());
            graph.push(format!("{},{moves}lut=y='clip((val-110)*3,0,255)',tpad=stop=-1:stop_mode=clone,trim=start_frame={}:end_frame={frames},setpts=PTS-STARTPTS,settb=AVTB[gun{i}]", cut_out(mi), frames - (j.before + j.cross) as u64));
        }
        graph.push(format!("[{ai}:a]{sound},apad=whole_len={samples},atrim=end_sample={samples}[a{i}]"));
    }

    if n == 1 {
        graph.extend(args!["[v0]null[vc]", "[a0]anull[ac]"]);
    } else {
        // Each clip in up to three: what comes in over the one before it, what is alone, and what the next one comes in over.
        // The short parts are joined by themselves, so an effect works only on its own frames.
        let shape = transitions::Shape {
            size: if vertical { (1080.0, 1920.0) } else { (w as f64, h as f64) }, fps,
            game: (if vertical { tall_y as f64 } else { 0.0 } + h as f64 / 2.0, h as f64),
        };
        let all: Vec<usize> = durs.iter().map(|d| in_frames(*d)).collect();
        for i in 1..n { changes[i].get_or_insert_with(|| Join::new(Kind::Fade, in_frames(fades[i]), fps, Default::default())); }
        for i in 0..n {
            // never more frames than the clip has
            let spare = all[i].saturating_sub([i, i + 1].iter().filter_map(|k| changes.get(*k)?.as_ref()).map(|j| j.cross).sum());
            let after = changes[i].as_mut().map_or(0, |j| { j.after = j.after.min(spare); j.after });
            if let Some(Some(j)) = changes.get_mut(i + 1) { j.before = j.before.min(spare - after) }
        }
        let mut parts = vec![];
        for i in 0..n {
            let head = changes[i].as_ref().map_or(0, |j| j.cross + j.after);
            let tail = all[i] - changes.get(i + 1).and_then(Option::as_ref).map_or(0, |j| j.before + j.cross);
            let cut: Vec<_> = [("h", 0, head), ("b", head, tail), ("t", tail, all[i])].into_iter().filter(|c| c.2 > c.1).collect();
            graph.push(format!("[v{i}]split={}{}", cut.len(), cut.iter().map(|c| format!("[{}{i}x]", c.0)).collect::<String>()));
            for (name, a, b) in &cut { graph.push(format!("[{name}{i}x]trim=start_frame={a}:end_frame={b},setpts=N/{fps}/TB,fps={fps},setsar=1[{name}{i}]")) }
            if let Some(j) = &changes[i] {
                let gun = format!("gun{}", i - 1);
                let gun = Some(gun.as_str()).filter(|_| j.kind == Kind::Weapon && clips[i - 1].path.with_extension("wet").is_file());
                graph.push(j.graph([&format!("t{}", i - 1), &format!("h{i}"), &format!("j{i}")], gun, &shape, tmp.path(), i)?);
                parts.push(format!("[j{i}]"));
            }
            if tail > head { parts.push(format!("[b{i}]")) }
        }
        graph.push(format!("{}concat=n={}:v=1:a=0,setpts=N/{fps}/TB,fps={fps}[vc]", parts.concat(), parts.len()));
        let mut a = "a0".to_string();
        for i in 1..n {
            let na = if i == n - 1 { "ac".into() } else { format!("xa{i}") };
            graph.push(format!("[{a}][a{i}]acrossfade=d={:.6}[{na}]", fades[i]));
            a = na;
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
    let mut a = inputs.into_inner();
    let mut encode = |low: bool| {
        if low {
            crate::log("FFmpeg ran out of memory. Retrying assembly with fewer threads.");
            for &i in &decoders { a[i] = "1".into(); }
        }
        let mut cmd = args!["-loglevel", "error", "-y", "-filter_complex_threads", if low { 1 } else if n > 8 { 2 } else { 4 }];
        cmd.extend_from_slice(&a);
        cmd.extend(args!["-/filter_complex", script.display(), "-map", "[vo]", "-map", "[aout]"]);
        cmd.extend(encoder_args(encoder, &s.bitrate, false));
        if low && encoder == "libx264" { cmd.extend(args!["-threads:v", 2]); }
        cmd.extend(args![
            "-g", 2 * fps, "-color_range", "tv", "-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709",
            "-c:a", "aac", "-b:a", "192k", "-movflags", "+faststart", part.display()
        ]);
        run(ffmpeg, &cmd, cancel)
    };
    let done = assemble(cancel, &mut encode).and_then(|(ok, log)| {
        if !ok {
            if no_memory(&log) {
                return Err(tr!("Not enough memory to finish the video. Your clips are saved. Close other apps and try again.",
                    "Faltou memória para montar o vídeo. Seus clipes estão salvos. Feche outros aplicativos e tente de novo.").into());
            }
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

    #[test]
    fn only_memory_errors_retry_assembly_once() {
        let cancel = AtomicBool::new(false);
        let oom = "[fc#0] Error while filtering: Cannot allocate memory".to_string();
        for (error, retry) in [(oom.clone(), true), ("No space left on device".into(), false)] {
            let mut calls = vec![];
            let result = assemble(&cancel, |low| {
                calls.push(low);
                Ok((low, error.clone()))
            }).unwrap();
            assert_eq!(result.0, retry);
            assert_eq!(calls, if retry { vec![false, true] } else { vec![false] });
        }
        let mut attempts = 0;
        assert!(!assemble(&cancel, |_| { attempts += 1; Ok((false, oom.clone())) }).unwrap().0);
        assert_eq!(attempts, 2);
        assert_eq!(assemble(&cancel, |low| {
            assert!(!low);
            cancel.store(true, Relaxed);
            Ok((false, oom.clone()))
        }).unwrap_err(), cancelled());
    }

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
        assert!((last.length() + hold - fade - last.shown(1.0) - 0.7).abs() < 1e-6);
    }

    #[test]
    fn overlapping_clutch_and_slow_motion_use_each_frame_once() {
        let c = Clip { from: 2., to: 2.7, card: Some((2., 4)), slow: Some(2.5), kills: vec![2.5], ..Default::default() };
        let mut end = 0.;
        for (a, b, ..) in c.pieces() {
            assert_eq!(a, end);
            assert!(b > a);
            end = b;
        }
        assert_eq!(end, c.to - c.from);
    }

    /// The speed changes little by little, and everything else falls where it did with steps.
    #[test]
    fn slow_motion_comes_and_goes_in_a_curve() {
        let c = Clip { from: 1.0, to: 9.0, kills: vec![3.0, 6.0], slow: Some(6.0), card: Some((3.6, 3)), ..Default::default() };
        assert_eq!(c.slowed().len(), 2);
        assert!((c.shown(3.0) - 2.0).abs() < 1e-9 && (c.shown(6.0) - 5.0 - CARD - 0.2).abs() < 1e-6 && (c.length() - 8.0 - CARD - SLOW).abs() < 1e-6);
        let speed = |t: f64| (c.shown(t + 0.005) - c.shown(t)) / 0.005;
        assert!((speed(6.0) - 2.0).abs() < 0.01 && (speed(8.0) - 1.0).abs() < 0.01);
        let all: Vec<f64> = (100..895).map(|i| speed(i as f64 / 100.0)).collect();
        assert!(all.windows(2).all(|w| (w[1] - w[0]).abs() < 0.12), "{:?}", all.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f64::max));
        // with no room around it, it is as long as before
        let short = Clip { from: 5.9, to: 6.65, card: None, ..c.clone() };
        assert!((short.length() - 0.75 - 0.7).abs() < 1e-6, "{}", short.length());
        // twice the frames where it is slow, as CS2 records it: none is seen twice
        let s = Settings { width: 640, height: 360, fps: 30, bitrate: "8M".into(), saturation: 1.0, normalize_audio: false, crossfade: 0.0, ..Default::default() };
        let (ff, d) = (s.ffmpeg_path().unwrap(), tempfile::tempdir().unwrap());
        let (file, out) = (d.path().join("a.mp4"), d.path().join("out.mp4"));
        let a = args!["-v", "error", "-y", "-f", "lavfi", "-i", "color=black:s=640x360:r=60:d=6,format=gray,geq=lum='mod(X*2+N*24,256)'", "-f", "lavfi", "-i", "sine=440:d=6:r=48000", "-pix_fmt", "yuv420p", file.display()];
        assert!(run(&ff, &a, &AtomicBool::new(false)).unwrap().0);
        // a start that is no whole number of milliseconds, as most are
        let clip = Clip { path: file, from: 1.23446, to: 5.23446, kills: vec![3.23446], slow: Some(3.23446), ..Default::default() };
        compile_video(&s, &ff, "libx264", Edit { clips: vec![clip.clone()], ..Default::default() }, &out, &AtomicBool::new(false)).unwrap();
        let log = run(&ff, &args!["-ss", "0.4", "-t", "3", "-i", out.display(), "-vf", "mpdecimate=max=0", "-f", "null", "-"], &AtomicBool::new(false)).unwrap().1;
        let left: f64 = log.rsplit("frame=").next().unwrap().split_whitespace().next().unwrap().parse().unwrap();
        assert!(left >= 89.0, "{left}");
        // the sound goes down one octave with it, without a click
        let pcm = command(&ff).args(args!["-v", "error", "-i", out.display(), "-ac", "1", "-ar", "48000", "-f", "f32le", "-"]).output().unwrap().stdout;
        let pcm: Vec<f32> = pcm.chunks_exact(4).map(|x| f32::from_le_bytes([x[0], x[1], x[2], x[3]])).collect();
        let part = |t: f64, long: f64| &pcm[(t * 48000.0) as usize..((t + long) * 48000.0) as usize];
        let deep = clip.shown(3.28);
        let turns = |t: f64| part(t, 0.1).windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count();
        assert!(turns(1.0).abs_diff(44) < 2 && turns(deep).abs_diff(22) < 2 && turns(3.8).abs_diff(44) < 2, "{} {} {}", turns(1.0), turns(deep), turns(3.8));
        let step = |p: &[f32]| p.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
        assert!(step(part(1.2, 2.4)) < step(part(0.6, 0.5)) * 1.1, "{} {}", step(part(1.2, 2.4)), step(part(0.6, 0.5)));
    }

    /// Whatever joins them, the video is as long, the scene changes in the middle of the crossfade and nothing is all white.
    #[test]
    fn each_transition_changes_the_scene_on_the_cut() {
        let s = Settings { width: 640, height: 360, fps: 60, bitrate: "8M".into(), saturation: 1.0, normalize_audio: false, ..Default::default() };
        let (ff, d) = (s.ffmpeg_path().unwrap(), tempfile::tempdir().unwrap());
        let (a, b, out) = (d.path().join("a.mp4"), d.path().join("b.mp4"), d.path().join("out.mp4"));
        // both have lights and shadows; the lower half of the first is dark and the one of the second is bright
        for (file, low) in [(&a, 40), (&b, 150)] {
            let look = format!("nullsrc=s=640x480:r=60:d=3,format=gray,geq=lum='if(gt(Y,H/2),{low},60+150*between(mod(X,160),20,60))'");
            assert!(run(&ff, &args!["-v", "error", "-y", "-f", "lavfi", "-i", look, "-f", "lavfi", "-i", "sine=d=3", "-pix_fmt", "yuv420p", "-shortest", file.display()], &AtomicBool::new(false)).unwrap().0);
        }
        let matte = args!["-v", "error", "-y", "-f", "lavfi", "-i", "color=black:s=320x240:r=60:d=3,drawbox=y=180:w=120:h=60:c=white:t=fill", "-pix_fmt", "yuv420p", "-f", "mp4", a.with_extension("wet").display()];
        assert!(run(&ff, &matte, &AtomicBool::new(false)).unwrap().0);
        let clip = |path: &Path, round| Clip { path: path.into(), to: 3.0, kills: vec![1.8], round, ..Default::default() };
        let clips = vec![clip(&a, 1), clip(&b, 2), clip(&a, 3)];
        let all = [Kind::Cut, Kind::Fade, Kind::Scope, Kind::Wide, Kind::Flash, Kind::Turn, Kind::Weapon, Kind::Focus];
        for (vertical, kinds) in [(false, &all[..]), (true, &[Kind::Scope, Kind::Wide, Kind::Weapon][..])] {
            for &kind in kinds {
                compile_video(&s, &ff, "libx264", Edit { clips: clips.clone(), vertical, joins: vec![kind; 2], ..Default::default() }, &out, &AtomicBool::new(false)).unwrap();
                let (w, h) = if vertical { (1080, 1920) } else { (640, 360) };
                let raw = command(&ff).args(args!["-v", "error", "-i", out.display(), "-vf", format!("scale=out_range=pc,crop={w}/4:{h}/2:{w}*3/8:{h}/4,format=gray,scale=32:32:flags=area"), "-f", "rawvideo", "-"]).output().unwrap().stdout;
                let frames: Vec<&[u8]> = raw.chunks_exact(1024).collect();
                assert!(frames.len().abs_diff(3 * 180 - 2 * 18 + 21) < 4, "{kind:?} {vertical}: {}", frames.len()); // 0.35 s are held at the end
                let low = |f: usize| frames[f][640..].iter().map(|p| *p as f64).sum::<f64>() / 384.0;
                assert!(low(120) < 70.0 && low(165) < 100.0 && low(200) > 110.0 && low(230) > 110.0, "{kind:?} {vertical}: {} {} {} {}", low(120), low(165), low(200), low(230));
                for (i, f) in frames.iter().enumerate() { assert!(f.iter().filter(|p| **p > 235).count() < 700, "{kind:?} {vertical} {i}") }
            }
        }
        let short = Clip { to: 0.8, kills: vec![], ..clips[1].clone() };
        let (eyes, there) = transitions::see(&ff, &clips[0], &short, 0.3);
        assert_eq!(transitions::choose(None, &eyes, &there, &[]), Kind::Fade, "no time for more between two changes");
        assert_eq!(transitions::see(&ff, &clips[0], &clips[1], 0.3).0.gun, false, "the colors under the weapon are others");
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
        assert!(audio && (duration - 2.5).abs() < 0.05);
        let brightness = |time| gray(&ff, &out, time, [80, 40, 100, 60]);
        assert!(brightness(1.65) > 240.0 && brightness(2.12) < 175.0 && brightness(2.45) < 35.0);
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

    /// The matte says the weapon is on the left half: the title shows only on the right one, in both shapes of video.
    #[test]
    fn the_clutch_title_stays_behind_the_weapon() {
        // The brightness thresholds below were measured with Waves. The first
        // style in the rotation can change and Lightning darkens the whole scene.
        let s = Settings { clutch_style: "waves".into(), width: 640, height: 360, fps: 30, bitrate: "4M".into(), saturation: 1.0, normalize_audio: false, crossfade: 0.0, ..Default::default() };
        let (ff, d) = (s.ffmpeg_path().unwrap(), tempfile::tempdir().unwrap());
        let (file, matte, out) = (d.path().join("a.mp4"), d.path().join("matte.mp4"), d.path().join("out.mp4"));
        for (to, look) in [(&file, "color=0x303030:s=640x480:r=60:d=7"), (&matte, "color=black:s=320x240:r=60:d=7,drawbox=w=160:h=240:c=white:t=fill")] {
            assert!(run(&ff, &args!["-v", "error", "-y", "-f", "lavfi", "-i", look, "-pix_fmt", "yuv420p", to.display()], &AtomicBool::new(false)).unwrap().0);
        }
        let c = Clip { path: file.clone(), to: 7.0, kills: vec![5.0], card: Some((2.0, 4)), ..Default::default() };
        let sides = |vertical: bool| {
            compile_video(&s, &ff, "libx264", Edit { clips: vec![c.clone()], vertical, ..Default::default() }, &out, &AtomicBool::new(false)).unwrap();
            let boxes = if vertical { [[100, 700, 400, 400], [580, 700, 400, 400]] } else { [[60, 80, 240, 170], [340, 80, 240, 170]] };
            boxes.map(|b| gray(&ff, &out, c.shown(2.0) + 1.0, b))
        };
        for vertical in [false, true] {
            let [left, right] = sides(vertical);
            assert!(left > 52.0 && right > 52.0, "over everything without a matte: {left} {right}");
        }
        std::fs::rename(&matte, file.with_extension("wet")).unwrap();
        for vertical in [false, true] {
            let [left, right] = sides(vertical);
            assert!(left < 45.0 && right > 52.0, "{vertical}: {left} {right}");
        }
    }

    /// The stretch of a "1x3" is read from the middle of the file and put back: every frame outside it is the same, and every one
    /// inside it is itself, not the one beside it.
    #[test]
    fn a_title_that_does_nothing_leaves_every_frame_in_its_place() {
        let (ff, d, stop) = (Settings::default().ffmpeg_path().unwrap(), tempfile::tempdir().unwrap(), AtomicBool::new(false));
        let (file, film) = (d.path().join("a.mp4"), d.path().join("film.mkv"));
        assert!(run(&ff, &args!["-v", "error", "-f", "lavfi", "-i", "testsrc2=s=320x180:r=60:d=6,hue=s=0.3", "-pix_fmt", "yuv420p", file.display()], &stop).unwrap().0);
        let input = args!["-ss", "0.350", "-t", "5.500", "-i", file.display()];
        for (fps, skip, first) in [(30, 2.4, 81), (60, 2.4, 162), (60, 0.0, 0)] {
            let f = [format!("setparams={BT709},{START}"), "setpts='if(lt(T,2.7),T,2.7+(T-2.7)*2)/TB'".into(), format!("fps={fps},scale=320:180:out_range=tv,setsar=1,format=yuv420p,settb=AVTB"),
                format!("perspective=x0='W*0.1*sin(in/{fps})':y0=0:x1=W:y1=0:x2=0:y2=H:x3=W:y3=H:eval=frame")];
            let stretch = Stretch { from: 0.35, skip, first, frames: (crate::card::SECONDS * fps as f64).round() as u64, fps };
            let read = stretch.read(&ff, &input, 0, &f, None).unwrap();
            crate::clutch::play(&ff, &read, &(Box::new(|_: &mut crate::clutch::Shot, _: f32| ()) as crate::clutch::Effect), (320, 180), fps, &film, &stop).unwrap();
            let frames = |inputs: Vec<String>, filter: String| -> Vec<Vec<u8>> {
                let out = command(&ff).args(["-v", "error"]).args(inputs).args(["-filter_complex", &filter, "-f", "rawvideo", "-"]).output().unwrap();
                assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
                out.stdout.chunks(320 * 180 * 3 / 2).map(|f| f.to_vec()).collect()
            };
            let plain = frames(input.clone(), format!("[0:v]{}", f.join(",")));
            let titled = frames([input.clone(), args!["-i", film.display()]].concat(), format!("[0:v]{},{}", f.join(","), stretch.replace(1, 0)));
            assert!(titled.len() >= plain.len());
            let apart = |a: &[u8], b: &[u8]| a.iter().zip(b).map(|(a, b)| a.abs_diff(*b) as f64).sum::<f64>() / a.len() as f64;
            for i in 0..plain.len() {
                let gap = apart(&plain[i], &titled[i]);
                if (first..first + stretch.frames).contains(&(i as u64)) {
                    let beside = [i.wrapping_sub(1), i + 1].into_iter().filter_map(|k| plain.get(k)).map(|f| apart(f, &titled[i])).fold(f64::MAX, f64::min);
                    assert!(gap < 0.8 && gap < beside / 2.0, "{fps} {i}: {gap} {beside}");
                } else { assert!(gap == 0.0, "{fps} {i}: {gap}") }
            }
        }
    }

    /// Two clutches in a video: each has its title, over its own clip, even close to the end of it.
    #[test]
    fn each_clutch_has_its_title() {
        let s = Settings { width: 640, height: 360, fps: 30, bitrate: "4M".into(), saturation: 1.0, normalize_audio: false, crossfade: 0.0, ..Default::default() };
        let (ff, d) = (s.ffmpeg_path().unwrap(), tempfile::tempdir().unwrap());
        let (file, out) = (d.path().join("a.mp4"), d.path().join("out.mp4"));
        assert!(run(&ff, &args!["-v", "error", "-y", "-f", "lavfi", "-i", "color=0x303030:s=640x480:r=60:d=7", "-pix_fmt", "yuv420p", file.display()], &AtomicBool::new(false)).unwrap().0);
        let one = Clip { path: file.clone(), to: 7.0, kills: vec![5.0], card: Some((2.0, 4)), round: 1, ..Default::default() };
        let two = Clip { from: 1.0, to: 3.6, kills: vec![3.5], card: Some((2.2, 10)), round: 2, ..one.clone() };
        let at = [one.shown(2.0) + 1.0, one.length() - CUT + two.shown(2.2) + 1.0];
        let make = |stop| compile_video(&s, &ff, "libx264", Edit { clips: vec![one.clone(), two.clone()], ..Default::default() }, &out, &AtomicBool::new(stop));
        assert_eq!(make(true).unwrap_err(), cancelled());
        make(false).unwrap();
        // A storm darkens the background, so the mean luminance can fall even
        // with the title visible. Check for both the light fill and its colored edge.
        let title_at = |t: f64, [x,y,w,h]: [u32;4]| {
            let a = args!["-v", "error", "-ss", format!("{t:.3}"), "-i", out.display(), "-frames:v", "1", "-vf", format!("crop={w}:{h}:{x}:{y},format=rgb24"), "-f", "rawvideo", "-"];
            let pixels = command(&ff).args(a).output().unwrap().stdout;
            let area = (w*h) as usize;
            assert_eq!(pixels.len(), 3*area);
            let mut light = 0;
            let mut edge = 0;
            for p in pixels.chunks_exact(3) {
                if p.iter().all(|&c| c > 200) { light += 1; }
                // Storm and Shatter both use a violet edge.
                if p[2] > 150 && p[2].saturating_sub(p[1]) > 35 && p[0] > p[1] { edge += 1; }
            }
            light > area / 15 && edge > area / 250
        };
        for (t, title) in [(at[0] - 1.2, false), (at[0], true), (at[0] + 1.0, false), (at[1] - 1.2, false), (at[1], true)] {
            assert_eq!(title_at(t, [120, 80, 400, 170]), title, "{t}");
        }
        // with everything else that adds files to a clip
        let matte = args!["-v", "error", "-f", "lavfi", "-i", "color=black:s=320x240:r=120:d=7", "-pix_fmt", "yuv420p", "-f", "mp4", file.with_extension("wet").display()];
        assert!(run(&ff, &matte, &AtomicBool::new(false)).unwrap().0);
        let all = Clip { beside: Some(file.clone()), cine: Some(1.0), ..one.clone() };
        let s = Settings { weather: "rain".into(), bars: true, ..s.clone() };
        for vertical in [false, true] {
            compile_video(&s, &ff, "libx264", Edit { clips: vec![two.clone(), all.clone()], vertical, ..Default::default() }, &out, &AtomicBool::new(false)).unwrap();
            let (start, at) = (two.length() - CUT + all.shown(2.0), if vertical { [140, 600, 800, 600] } else { [120, 80, 400, 170] });
            assert!(gray(&ff, &out, start - 0.2, at) < 60.0 && title_at(start + 0.9, at), "{vertical}");
        }
    }

    /// The first title waits for the opening: a map title reads its scene there, not where it was planned.
    #[test]
    fn a_map_title_reads_its_scene_where_it_is_drawn() {
        let s = Settings { width: 320, height: 180, fps: 30, bitrate: "1M".into(), clutch_style: "street".into(), ..Default::default() };
        let (ff, d) = (s.ffmpeg_path().unwrap(), tempfile::tempdir().unwrap());
        let (path, out) = (d.path().join("a.mp4"), d.path().join("out.mp4"));
        make(&ff, &path, "320x180", 9.0, false);
        let clips = vec![Clip { path, to: 9.0, kills: vec![8.0], card: Some((2.0, 2)), ..Default::default() }];
        let read = std::cell::RefCell::new(vec![]);
        let scene = |c: &Clip| { read.borrow_mut().push(c.card_at()); None };
        compile_video(&s, &ff, "libx264", Edit { clips, lines: Some(["a".into(), "b".into()]), scene: Some(&scene), ..Default::default() }, &out, &AtomicBool::new(false)).unwrap();
        assert_eq!(read.into_inner(), [Some(5.5)]);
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
        assert!(audio && (dur - 5.8).abs() < 0.2, "{dur}"); // clips + slow motion - crossfade + the last picture held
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
            compile_video(&all, &ff, &enc, Edit { clips, vertical, vary: 3, ..Default::default() }, &out, &AtomicBool::new(false)).unwrap();
            let dur = probe(&ff, &out).unwrap().0;
            assert!((dur - (5.5 + FREEZE - CUT)).abs() < 0.2, "{dur}");
        }
        let stop = compile_video(&s, &ff, &enc, Edit { clips: clips.to_vec(), ..Default::default() }, &out, &AtomicBool::new(true));
        assert_eq!(stop.unwrap_err(), cancelled());
        assert!(std::fs::read_dir(d.path()).unwrap().flatten().all(|f| !f.file_name().to_string_lossy().contains(".part")));
    }
}

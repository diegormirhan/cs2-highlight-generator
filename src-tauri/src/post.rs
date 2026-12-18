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
const ACCENT: &str = "0xFFE11A"; // the yellow of the thumbnails
/// The game in a vertical video: stretched to 16:9 and larger than the screen, so the sides stay out.
const TALL: u32 = 1240;
const TALL_Y: u32 = 440;
const FADE_OUT: f64 = 0.8;
pub const SLOW: f64 = 0.8; // seconds of game shown at half speed
/// A straight cut: the fade of the pictures is too short to be seen. Inside a round, as a fade would slow it down.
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

#[derive(Clone)]
pub struct Clip {
    pub path: PathBuf,
    pub title: String, // over a vertical video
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
}

impl Clip {
    /// Second of the file where the clutch's text comes in: never before the shown part, as when the opening's camera starts later, nor on a kill.
    fn card_at(&self) -> Option<f64> {
        self.card.map(|c| c.0.max(self.from + 0.3).min(self.kills[0] - CARD - 0.3).max(self.from))
    }

    /// The used part as stretches (from, to, factor), in seconds after `self.from`.
    fn pieces(&self) -> Vec<(f64, f64, f64)> {
        let mut marks: Vec<(f64, f64, f64)> = self.bends.iter().map(|b| (b.0 - self.from, b.1 - self.from, b.2)).collect();
        marks.extend(self.slow.map(|k| slow_part(self, k)).map(|(a, b)| (a, b, 2.0)));
        marks.extend(self.card_at().map(|a| (a - self.from, a - self.from + CARD, 2.0)));
        marks.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (mut out, mut at) = (vec![], 0.0);
        for (a, b, factor) in marks {
            if a > at {
                out.push((at, a, 1.0));
            }
            out.push((a, b, factor));
            at = b;
        }
        if self.to - self.from > at {
            out.push((at, self.to - self.from, 1.0));
        }
        out
    }

    /// Where second `t` of the file falls after the start of the clip in the video.
    pub fn shown(&self, t: f64) -> f64 {
        let t = t - self.from;
        self.pieces().iter().map(|(a, b, factor)| (t.min(*b) - a).max(0.0) * factor).sum()
    }

    pub fn length(&self) -> f64 {
        self.shown(self.to)
    }
}

#[derive(Default)]
pub struct Edit<'a> {
    pub clips: Vec<Clip>,
    pub lines: Option<[String; 2]>, // title and a smaller line over the first seconds; always on in a vertical video
    pub vertical: bool,
    pub music: Option<&'a Music>,
}

/// Seconds that each clip fades in over the one before it.
pub fn fades(clips: &[Clip], xf: f64) -> Vec<f64> {
    (0..clips.len()).map(|i| if i == 0 { 0.0 } else if clips[i].round == clips[i - 1].round { CUT } else { xf.max(CUT) }).collect()
}

/// Second of the video of every kill.
fn kills(clips: &[Clip], fades: &[f64]) -> Vec<f64> {
    let mut start = 0.0;
    clips.iter().zip(fades).flat_map(|(c, fade)| {
        start -= fade;
        let from = start;
        start += c.length();
        c.kills.iter().map(move |k| from + c.shown(*k))
    }).collect()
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
    let Edit { mut clips, lines, vertical, music } = edit;
    let tmp = tempfile::tempdir().map_err(err)?;
    let mut text = Text::new(tmp.path());
    let fps = s.fps;
    let (w, h) = if vertical { (1080, TALL) } else { (s.width, s.height) }; // the game's picture
    let fill = if vertical { format!("scale={}:{h}:out_range=tv,crop={w}:{h}", (TALL * 16 / 9 + 1) & !1) } else { format!("scale={w}:{h}:out_range=tv") };
    let sounds = clips.iter().map(|c| probe(ffmpeg, &c.path)).collect::<Res<Vec<_>>>()?;
    for (c, (d, _)) in clips.iter_mut().zip(&sounds) {
        c.to = c.to.min(*d);
        c.from = c.from.max(0.0);
    }
    let n = clips.len();
    let shortest = clips.iter().map(Clip::length).fold(f64::MAX, f64::min);
    let fades = fades(&clips, if shortest > 2.0 * s.crossfade { s.crossfade } else { 0.0 });
    let cues = music.map_or(vec![], |m| music::arrange(&mut clips, m, &fades, !vertical));
    if let (Some(_), false, Some(k)) = (&lines, vertical, clips[0].kills.first().copied()) {
        if let Some(card) = &mut clips[0].card { card.0 = k } // as late as it can be: the title comes first
    }
    let hits = kills(&clips, &fades);
    let durs: Vec<f64> = clips.iter().map(Clip::length).collect();
    let (mut inputs, mut graph, mut n_in): (Vec<String>, Vec<String>, usize) = (vec![], vec![], 0);
    let mut input = |args: Vec<String>| {
        inputs.extend(args);
        n_in += 1;
        n_in - 1
    };

    for (i, (c, (_, audio))) in clips.iter().zip(&sounds).enumerate() {
        let part = args!["-ss", format!("{:.3}", c.from), "-t", format!("{:.3}", c.to - c.from)];
        let vi = input([part, args!["-i", c.path.display()]].concat());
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
                let speed = match *factor { 1.0 => String::new(), 2.0 => ",asetrate=24000,aresample=48000".into(), x => format!(",atempo={:.5}", 1.0 / x) };
                let long = (b - a) * factor;
                sound += &format!("[s{i}i{k}]atrim={a:.4}:{b:.4},asetpts=PTS-STARTPTS{speed},apad=whole_dur={long:.4},atrim=end={long:.4}[s{i}o{k}];");
            }
            sound += &format!("{}concat=n={}:v=0:a=1", names("o"), pieces.len());
        }
        f.push(format!("fps={fps},{fill},setsar=1,format=yuv420p,settb=AVTB"));
        // A small push towards the crosshair with each kill, and a longer one while slow motion lasts.
        let t = format!("in/{fps}");
        let (mut zoom, mut when) = (vec![], vec![]);
        for k in c.kills.iter().map(|k| c.shown(*k)) {
            zoom.push(format!("0.03*between({t},{0:.3},{1:.3})*clip(({t}-{0:.3})/0.05,0,1)*exp(({k:.3}-{t})*5)*clip(({1:.3}-{t})/0.2,0,1)", k - 0.05, k + 0.6));
            when.push(format!("between(t,{:.3},{:.3})", k - 0.05, k + 0.6));
        }
        if let Some((a, b)) = c.slow.map(|k| slow_part(c, k)) {
            let (a, end) = (c.shown(c.from + a), c.shown(c.from + b) + 0.4);
            zoom.push(format!("0.055*clip(({t}-{a:.3})/0.35,0,1)*clip(({end:.3}-{t})/0.45,0,1)"));
            when.push(format!("between(t,{a:.3},{end:.3})"));
        }
        if !zoom.is_empty() {
            let z = format!("({})", zoom.join("+"));
            f.push(format!(
                "perspective=x0='W*{z}':y0='H*{z}':x1='W-W*{z}':y1='H*{z}':x2='W*{z}':y2='H-H*{z}':x3='W-W*{z}':y3='H-H*{z}'\
                 :eval=frame:enable='{}'", when.join("+")
            ));
        }
        let saturation = s.saturation * if c.enemy { 0.5 } else { 1.0 };
        if saturation != 1.0 || !s.filter.is_empty() {
            f.push(format!("eq=saturation={saturation}{},format=yuv420p", filter(&s.filter))); // game footage only, not the graphics
        }
        if vertical {
            f.push(format!(
                "split[g{i}][b{i}];[b{i}]scale=270:480:force_original_aspect_ratio=increase,crop=270:480,gblur=14,eq=brightness=-0.12,\
                 scale=1080:1920[c{i}];[c{i}][g{i}]overlay=0:{TALL_Y},format=yuv420p"
            ));
            if !c.title.is_empty() {
                let size: usize = (2500 / c.title.chars().count()).min(210); // fits the width
                f.push(text.draw(&c.title, Face::Anton, [&size.to_string(), "(w-tw)/2", "330-th", ACCENT], (-1.0, 1e6), 1.0)?);
            }
        }
        if let (Some(at), Some((_, enemies))) = (c.card_at(), c.card) {
            // the game darkens and slows down, the text slams in with a deep hit
            let (a, b) = (c.shown(at), c.shown(at) + crate::card::SECONDS);
            let (cw, ch) = if vertical { (1080, 1920) } else { (w as usize, h as usize) };
            let file = tmp.path().join(format!("card{enemies}.mov"));
            if !file.exists() {
                crate::card::make(ffmpeg, &text.font_file(Face::Anton)?, &format!("1x{enemies}"), cw, ch, fps, &file)?;
            }
            let ci = input(args!["-i", file.display()]);
            f.push(format!(
                "eq=brightness=-0.1:saturation=0.5:enable='between(t,{a:.3},{b:.3})',null[k{i}];\
                 [{ci}:v]setpts=PTS-STARTPTS+{a:.3}/TB[q{i}];[k{i}][q{i}]overlay=eof_action=pass,format=yuv420p"
            ));
            let boom = input(args!["-f", "lavfi", "-t", "0.9", "-i", "aevalsrc='0.9*sin(2*PI*(38+70*exp(-t*9))*t)*exp(-t*5)':s=48000"]);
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
        graph.push(format!("[{vi}:v]{}[v{i}]", f.join(",")));
        graph.push(format!("[{ai}:a]{sound}[a{i}]"));
    }

    if n == 1 {
        graph.extend(args!["[v0]null[vc]", "[a0]anull[ac]"]);
    } else {
        let (mut v, mut a, mut offset) = ("v0".to_string(), "a0".to_string(), 0.0);
        for i in 1..n {
            let xf = fades[i];
            offset += durs[i - 1] - xf;
            let (nv, na) = if i == n - 1 { ("vc".into(), "ac".into()) } else { (format!("xv{i}"), format!("xa{i}")) };
            graph.push(format!("[{v}][v{i}]xfade=transition=fade:duration={xf}:offset={offset:.3}[{nv}]"));
            graph.push(format!("[{a}][a{i}]acrossfade=d={xf}[{na}]"));
            (v, a) = (nv, na);
        }
    }
    let mut joined = "vc";
    if ["rain", "snow"].contains(&s.weather.as_str()) {
        let (cw, ch) = if vertical { (1080, 1920) } else { (w, h) };
        let file = tmp.path().join("weather.mkv");
        crate::weather::make(ffmpeg, s.weather == "snow", cw as usize / 4 * 2, ch as usize / 4 * 2, fps, &file)?;
        let wi = input(args!["-stream_loop", -1, "-i", file.display()]);
        graph.push(format!("[{wi}:v]scale={cw}:{ch},setsar=1,format=yuv420p,settb=AVTB[wt];[vc]settb=AVTB[vw];[vw][wt]blend=all_mode=addition:shortest=1[wx]"));
        joined = "wx";
    }
    let total = durs.iter().sum::<f64>() - fades.iter().sum::<f64>();
    let fo = (total - FADE_OUT).max(0.0);
    if vertical {
        let mut f = vec![];
        if let Some([_, who]) = &lines {
            f.push(text.draw(who, Face::Bold, [&(1500 / who.chars().count().max(1)).min(50).to_string(), "(w-tw)/2", "362", "white"], (0.0, 1e6), 1.0)?);
        }
        graph.push(format!("[{joined}]{}[vt]", if f.is_empty() { "null".into() } else { f.join(",") }));
    } else {
        graph.push(format!("[{joined}]null[vt]"));
    }
    graph.push(format!(
        "[vt]fade=t=in:d=0.2,fade=t=out:st={fo:.3}:d={FADE_OUT},\
         setparams=range=tv:colorspace=bt709:color_primaries=bt709:color_trc=bt709[vo]"
    ));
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
        graph.push(format!("[ac]{}aresample=48000,asplit[game][key]", loud(-18)));
        graph.push(format!(
            "{song}asetnsamples=240,\
             {}[song];\
             [song][key]sidechaincompress=threshold=0.12:ratio=2:attack=3:release=180[low];\
             [game][low]amix=inputs=2:duration=first:normalize=0,alimiter=limit=0.84:level=0[mix]", swell(m.gain, &hits)
        ));
    }
    let (from, loud) = if music.is_some() { ("mix", String::new()) } else { ("ac", loud(-14)) };
    graph.push(format!("[{from}]{loud}aresample=48000,afade=t=in:d=0.3,afade=t=out:st={fo:.3}:d={FADE_OUT}[aout]"));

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

    /// The opening's camera starts after it became 1 against N: the text comes in with the clip, and never on a kill.
    #[test]
    fn the_clutch_text_is_always_shown() {
        for (card, from) in [(-0.6, 0.0), (1.0, 2.0), (1.5, 0.5), (9.0, 0.5)] {
            let c = Clip { path: "x".into(), title: String::new(), enemy: false, from, to: 8.0, kills: vec![4.0], slow: Some(4.0), bends: vec![], card: Some((card, 3)), least: (1.0, 0.6), round: 1, weight: 1.0 };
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
        let c = Clip { path: a, title: String::new(), enemy: false, from: 0.4, to: 8.5, kills: vec![2.0, 4.7, 7.1], slow: Some(7.1), bends: vec![(2.3, 4.55, 1.12), (5.0, 6.9, 0.87)], card: None, least: (0.0, 0.0), round: 1, weight: 1.0 };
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

    #[test]
    fn joins_and_stretches() {
        let s = Settings { width: 1280, height: 720, fps: 30, bitrate: "8M".into(), crossfade: 0.5, ..Default::default() };
        let ff = s.ffmpeg_path().unwrap();
        let d = tempfile::tempdir().unwrap();
        let (a, b, out) = (d.path().join("a b.mp4"), d.path().join("c.mp4"), d.path().join("final.mp4"));
        make(&ff, &a, "640x360", 3.0, true);
        make(&ff, &b, "1280x960", 2.0, false); // 4:3 recording, silent
        let clip = |p: &Path, t: &str, slow: Option<f64>| Clip { bends: vec![], card: None, path: p.into(), title: t.into(), enemy: false, from: 0.0, to: 9.0, kills: std::iter::once(1.0).chain(slow).collect(), slow, least: (0.4, 0.4), round: 1, weight: 1.0 };
        let clips: Vec<Clip> = [clip(&a, "POV: it's 100% ok 😀 名前", Some(1.5)), clip(&b, "", None)].into_iter().enumerate().map(|(i, c)| Clip { round: i as i32, ..c }).collect();
        let enc = pick_encoder(&ff, "h264_amf");
        let go = |s: &Settings, e: Edit| compile_video(s, &ff, &enc, Edit { clips: clips.to_vec(), ..e }, &out, &AtomicBool::new(false));
        let lines = || Some(["Eu - BEST Mirage PLAYS".into(), "4 kills".into()]);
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
        for (filter, weather, vertical) in [("cinema", "rain", false), ("noir", "snow", true), ("warm", "", false), ("cold", "", false)] {
            go(&Settings { filter: filter.into(), weather: weather.into(), ..s.clone() }, Edit { vertical, ..Default::default() }).unwrap();
        }
        let stop = compile_video(&s, &ff, &enc, Edit { clips: clips.to_vec(), ..Default::default() }, &out, &AtomicBool::new(true));
        assert_eq!(stop.unwrap_err(), cancelled());
        assert!(std::fs::read_dir(d.path()).unwrap().flatten().all(|f| !f.file_name().to_string_lossy().contains(".part")));
    }
}

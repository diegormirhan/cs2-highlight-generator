//! Replay: films the window of one program, with its sound, while the person leaves it on. Only the last minutes
//! are kept, on the disk, and saving them writes one file. The recorder and its pieces are the ones of the clips; the
//! sound goes apart, because a window that stands still (a call without video) gives no pictures and would hold it.
use crate::audio::{self, clock, Source, RATE};
use crate::clips::{camera, fitted, free, pick_encoder, Data, Film, Piece, Recorder, Way};
use crate::config::{app_dir, err, Res, Settings};
use crate::post::{args, command};
use crate::{plan, post, win};
use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReplayOptions {
    pub on: bool,
    pub app: String, // name of its .exe
    pub voice: bool, // the microphone too
    pub minutes: u32, // 1 to 120
    pub height: u32,
    pub fps: u32,
    pub mbps: u32,
    pub key: String,
    pub dir: String, // empty = Replays inside the videos folder
}

impl Default for ReplayOptions {
    fn default() -> Self {
        Self { on: false, app: "Discord.exe".into(), voice: true, minutes: 5, height: 1080, fps: 30, mbps: 10, key: "F9".into(), dir: String::new() }
    }
}

impl ReplayOptions {
    fn seconds(&self) -> f64 {
        self.minutes.clamp(1, 120) as f64 * 60.0
    }

    /// What was filmed with another one of these cannot be in the same file.
    fn picture(&self) -> impl PartialEq {
        (self.app.to_lowercase(), self.height, self.fps, self.mbps)
    }
}

pub fn folder(s: &Settings) -> PathBuf {
    if s.replay.dir.is_empty() { Path::new(&s.output_dir).join("Replays") } else { PathBuf::from(&s.replay.dir) }
}

/// Where what Record makes goes.
pub fn recordings(s: &Settings) -> PathBuf {
    if s.record.dir.is_empty() { Path::new(&s.output_dir).join("Recordings") } else { PathBuf::from(&s.record.dir) }
}

/// Where the last minutes wait.
fn waiting() -> PathBuf {
    app_dir().join("replay")
}

// ---------- the sound ----------

const FRAME: usize = 4; // bytes: 16-bit stereo
const CHUNK: usize = 10 * RATE * FRAME;

/// 10 seconds of sound, as it came.
struct Chunk {
    at: f64, // on `clock`
    path: PathBuf,
}

impl Drop for Chunk {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

type Chunks = Arc<Mutex<VecDeque<Arc<Chunk>>>>;

/// Gets the sound of one source and leaves it in chunks.
struct Tape {
    dir: PathBuf,
    zero: f64,
    keep: f64,
    at: usize, // bytes so far
    file: Option<fs::File>,
    chunks: Chunks,
}

impl Write for Tape {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        let room = CHUNK - self.at % CHUNK;
        if room == CHUNK {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let path = self.dir.join(format!("{}.pcm", NEXT.fetch_add(1, Relaxed)));
            self.file = fs::File::create(&path).ok();
            let at = self.zero + (self.at / FRAME) as f64 / RATE as f64;
            let mut chunks = self.chunks.lock().unwrap();
            chunks.push_back(Arc::new(Chunk { at, path }));
            while chunks.get(1).is_some_and(|c| c.at < at - self.keep) {
                chunks.pop_front();
            }
        }
        let n = b.len().min(room);
        if self.file.as_mut().is_some_and(|f| f.write_all(&b[..n]).is_err()) {
            self.file = None; // disk full: silence until the next chunk
        }
        self.at += n;
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The sound between two moments in one file; what is missing is silence.
fn splice(chunks: &[Arc<Chunk>], from: f64, to: f64, out: &Path) -> Res<()> {
    let samples = |t: f64| (t * RATE as f64).round() as i64;
    let (all, mut file) = (samples(to - from).max(0), fs::File::create(out).map_err(err)?);
    file.set_len(all as u64 * FRAME as u64).map_err(err)?;
    for c in chunks {
        let start = samples(c.at - from);
        let (skip, place) = ((-start).max(0), start.max(0));
        let Ok(mut part) = fs::File::open(&c.path) else { continue };
        let has = part.metadata().map_err(err)?.len() as i64 / FRAME as i64;
        let n = (has - skip).min(all - place);
        if n > 0 {
            part.seek(SeekFrom::Start(skip as u64 * FRAME as u64)).map_err(err)?;
            file.seek(SeekFrom::Start(place as u64 * FRAME as u64)).map_err(err)?;
            std::io::copy(&mut part.take(n as u64 * FRAME as u64), &mut file).map_err(err)?;
        }
    }
    Ok(())
}

/// One source of sound being recorded.
struct Ear {
    stop: Arc<AtomicBool>,
    chunks: Chunks,
}

impl Ear {
    fn open(source: Source, dir: &Path, zero: f64, keep: f64, problem: Arc<Mutex<String>>) -> Self {
        let (stop, chunks) = (Arc::new(AtomicBool::new(false)), Chunks::default());
        let tape = Tape { dir: dir.into(), zero, keep, at: 0, file: None, chunks: chunks.clone() };
        let done = stop.clone();
        std::thread::spawn(move || {
            let _ = audio::pump(source, zero, tape, &done, &|e| {
                *problem.lock().unwrap() = if source == Source::Microphone {
                    t!("Recording without your voice: no microphone available. {e}", "Gravando sem a sua voz: nenhum microfone disponível. {e}")
                } else {
                    t!("Recording without the app's sound: {e}", "Gravando sem o som do app: {e}")
                };
            });
        });
        Self { stop, chunks }
    }
}

impl Drop for Ear {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}

// ---------- the last minutes ----------

/// The window being filmed now.
struct Live {
    recorder: Recorder,
    shape: (u32, u32), // the room its picture has in the frame
    minimized_since: Option<f64>,
    ears: Vec<Ear>,
    warning: Arc<Mutex<String>>,
}

impl Live {
    fn start(ffmpeg: &Path, o: &ReplayOptions, encoder: Way, w: &win::Window, dir: &Path, keep: f64) -> Res<Self> {
        let film = Film { height: o.height, fps: o.fps, mbps: o.mbps, fit: "scale_aspect", sound: None, keep, disk: Some(dir.into()), only_disk: true };
        let recorder = Recorder::start(ffmpeg, film, encoder, w.window, false)?; // never the screen
        let warning = Arc::new(Mutex::new(String::new()));
        let sources = [Some(Source::Program(w.pid)), o.voice.then_some(Source::Microphone)];
        let ears = sources.into_iter().flatten().map(|s| Ear::open(s, dir, recorder.started, keep, warning.clone())).collect();
        Ok(Self { recorder, shape: shape(w.window, o.height), minimized_since: w.minimized.then(clock), ears, warning })
    }

    fn until(&self, end: f64) -> f64 {
        self.minimized_since.map_or(end, |since| end.min(self.recorder.last_picture().unwrap_or(since).max(since)))
    }

    /// What there is up to `end`.
    fn take(&self, end: f64) -> Take {
        let end = self.until(end);
        let pieces = self.recorder.all();
        let from = pieces.first().map_or(end, |p| p.at);
        Take { pieces, sounds: self.ears.iter().map(|e| e.chunks.lock().unwrap().iter().cloned().collect()).collect(), from, end }
    }
}

fn shape(window: isize, height: u32) -> (u32, u32) {
    fitted(win::inside(window), height * 16 / 9, height)
}

fn source(app: &str) -> Option<win::Window> {
    win::windows().into_iter().find(|w| w.exe.eq_ignore_ascii_case(app))
}

// A still call can legitimately have no new pictures for a long time. Only pause if
// the window is minimized, allowing the encoder to finish any frames in flight.
fn stalled(minimized_since: Option<f64>, last: Option<f64>, now: f64) -> bool {
    minimized_since.is_some_and(|since| now - since.max(last.unwrap_or(since)) >= 2.0)
}

/// Filmed without stopping, from one opening of the window to its closing.
#[derive(Clone)]
pub(crate) struct Take {
    pieces: Vec<Arc<Piece>>,
    sounds: Vec<Vec<Arc<Chunk>>>,
    from: f64,
    end: f64,
}

/// Leaves only the last `seconds` of the takes. The first piece kept is the one on screen at that moment.
pub(crate) fn trim(mut takes: Vec<Take>, mut seconds: f64) -> Vec<Take> {
    takes.retain(|t| t.end > t.from);
    let mut start = takes.len();
    while start > 0 && seconds > 0.0 {
        start -= 1;
        let t = &mut takes[start];
        let duration = t.end - t.from;
        t.from = t.from.max(t.end - seconds);
        seconds -= duration;
        t.pieces.drain(..t.pieces.iter().rposition(|p| p.at <= t.from).unwrap_or(0));
        for s in &mut t.sounds {
            s.retain(|c| c.at + (CHUNK / FRAME / RATE) as f64 > t.from);
        }
    }
    takes.drain(..start);
    takes
}

/// Puts the takes in one .mp4, without compressing the picture again.
pub(crate) fn write(takes: &[Take], ffmpeg: &Path, dir: &Path, kind: &str, app: &str, when: DateTime<Local>) -> Res<PathBuf> {
    fs::create_dir_all(dir).map_err(err)?;
    let tmp = tempfile::tempdir_in(dir).map_err(err)?; // on the same disk: up to 18 GB
    let mut list = String::new();
    for (i, t) in takes.iter().enumerate() {
        let part = tmp.path().join(format!("{i}.mp4"));
        let mut a = args!["-hide_banner", "-loglevel", "error", "-y", "-f", "mpegts", "-i", "pipe:0"];
        for (n, sound) in t.sounds.iter().enumerate() {
            let file = tmp.path().join(format!("{n}.pcm"));
            splice(sound, t.from, t.end, &file)?;
            a.extend(args!["-f", "s16le", "-ar", RATE, "-ac", 2, "-i", file.display()]);
        }
        if t.sounds.len() == 2 {
            a.extend(args!["-filter_complex", "[1:a][2:a]amix=inputs=2:normalize=0[a]", "-map", "0:v", "-map", "[a]"]);
        } else {
            a.extend(args!["-map", "0:v", "-map", "1:a"]);
        }
        // The first piece starts before the moment asked for: its early pictures all go to the very start.
        let early = ((t.from - t.pieces[0].at).max(0.0) * 90000.0) as i64;
        a.extend(args!["-c:v", "copy", "-bsf:v", format!("setts=pts='max(PTS-{early},N)':dts='max(DTS-{early},N)'"), "-c:a", "aac", "-b:a", "192k", part.display()]);
        let log = tempfile::NamedTempFile::new().map_err(err)?;
        let mut p = command(ffmpeg).args(&a).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(log.reopen().map_err(err)?).spawn().map_err(err)?;
        let mut to = p.stdin.take().unwrap();
        let fed = t.pieces.iter().try_for_each(|piece| match &piece.data {
            Data::Ram(b) => to.write_all(b),
            Data::Disk(from) => std::io::copy(&mut fs::File::open(from)?, &mut to).map(drop),
        });
        drop(to);
        let ok = p.wait().map_err(err)?.success();
        if !ok || fed.is_err() {
            let why = fs::read_to_string(log.path()).unwrap_or_default();
            return Err(t!("Could not save the video: {} {}", "Não consegui salvar o vídeo: {} {}", why.trim(), fed.err().map(err).unwrap_or_default()));
        }
        list += &format!("file '{i}.mp4'\n");
    }
    let mut whole = tmp.path().join("0.mp4");
    if takes.len() > 1 {
        let names = tmp.path().join("list.txt");
        fs::write(&names, list).map_err(err)?;
        whole = tmp.path().join("whole.mp4");
        let (ok, log) = post::run(ffmpeg, &args!["-loglevel", "error", "-y", "-f", "concat", "-i", names.display(), "-c", "copy", whole.display()], &AtomicBool::new(false))?;
        if !ok {
            return Err(t!("Could not save the video: {log}", "Não consegui salvar o vídeo: {log}"));
        }
    }
    let seconds = takes.iter().map(|t| t.end - t.from).sum::<f64>().round() as u64;
    let app = plan::safe(Path::new(app).file_stem().unwrap_or_default().to_string_lossy().as_ref());
    let out = free(dir, &format!("{kind}_{}_{app}_{}m{:02}s", when.format("%Y-%m-%d_%H-%M-%S"), seconds / 60, seconds % 60));
    fs::rename(&whole, &out).map_err(err)?;
    Ok(out)
}

// ---------- the files ----------

/// How the name of each file starts, and how the app knows its own.
pub const REPLAY: &str = "Replay";
pub const RECORDING: &str = "Recording";

#[derive(Serialize)]
pub struct Saved {
    pub path: PathBuf,
    app: String,
    date: i64, // ms
    size: u64,
    seconds: u64,
}

fn read(path: &Path, kind: &str) -> Option<Saved> {
    static NAME: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"^(Replay|Recording)_\d{4}-\d\d-\d\d_\d\d-\d\d-\d\d_(.*)_(\d+)m(\d\d)s( \(\d+\))?\.mp4$").unwrap());
    let c = NAME.captures(path.file_name()?.to_str()?).filter(|c| &c[1] == kind)?;
    let m = path.metadata().ok().filter(|m| m.is_file())?;
    let date = DateTime::<Local>::from(m.modified().ok()?).timestamp_millis();
    Some(Saved { path: path.into(), app: c[2].into(), date, size: m.len(), seconds: c[3].parse::<u64>().ok()? * 60 + c[4].parse::<u64>().ok()? })
}

/// The files of one kind in the folder, newest first.
pub fn list(dir: &Path, kind: &str) -> Vec<Saved> {
    let mut out: Vec<Saved> = fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|e| read(&e.path(), kind)).collect();
    out.sort_by_key(|c| std::cmp::Reverse(c.date));
    out
}

/// Made by the app, right inside the folder.
pub fn ours(dir: &Path, path: &Path, kind: &str) -> bool {
    path.parent() == Some(dir) && read(path, kind).is_some()
}

// ---------- the thread that runs it all ----------

#[derive(Clone, Default, PartialEq, Serialize)]
pub struct Status {
    state: &'static str, // off | waiting (for the window) | paused (no pictures while minimized) | recording
    problem: String,
    saving: bool,
    ready: bool, // there is something to save
}

#[derive(Default)]
pub(crate) struct Buffer {
    pub takes: Vec<Take>, // the window closed or was minimized after each
    live: Option<Live>,
}

impl Buffer {
    /// Seconds filmed so far.
    pub fn seconds(&self) -> f64 {
        self.takes.iter().map(|t| t.end - t.from).sum::<f64>() + self.live.as_ref().map_or(0.0, |l| {
            let end = l.until(clock());
            end - l.recorder.first_picture().unwrap_or(end)
        })
    }

    /// Stops filming; what was filmed stays.
    pub fn stop(&mut self, now: f64) {
        self.takes.extend(self.live.take().map(|l| l.take(now)).filter(|t| !t.pieces.is_empty()));
    }
}

#[derive(Default)]
pub struct Replay {
    pub status: Mutex<Status>,
    buffer: Mutex<Buffer>,
    failed: Mutex<String>, // the last save
    saving: AtomicBool,
    quit: AtomicBool,
    gone: AtomicBool,
}

impl Replay {
    /// Stops, once what is being saved is whole.
    pub fn finish(&self) {
        self.quit.store(true, Relaxed);
        for _ in 0..600 {
            if self.gone.load(Relaxed) && !self.saving.load(Relaxed) {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

/// The preview: the window as a replay would have it, in small JPEGs, until `stop` or another preview. It is apart from the
/// recording, so it also shows what turning it on would film.
#[derive(Default)]
pub struct Preview(AtomicU64);

impl Preview {
    pub fn stop(&self) {
        self.0.fetch_add(1, Relaxed);
    }

    pub fn show(&self, app: &str, shown: impl Fn() -> bool, send: impl Fn(Vec<u8>) + Send + Clone + 'static) -> Res<()> {
        let turn = self.0.fetch_add(1, Relaxed) + 1;
        while self.0.load(Relaxed) == turn && shown() {
            let window = source(app);
            let Some(w) = window else {
                send(vec![]); // nothing to see
                std::thread::sleep(Duration::from_millis(700));
                continue;
            };
            if win::minimized(w.window) { send(vec![1]); }
            let started = clock();
            let shaped = shape(w.window, 540);
            let filter = camera(&format!("hwnd={}", w.window), win::inside(w.window), (960, 540), 15, "scale_aspect", false) + "[v]";
            let mut child = command(&Settings::load().ffmpeg_path()?)
                .args(args!["-loglevel", "error", "-filter_complex", filter, "-map", "[v]", "-fps_mode", "passthrough", "-c:v", "mjpeg", "-threads", "1", "-q:v", 4, "-pix_fmt", "yuvj420p", "-f", "mjpeg", "-flush_packets", 1, "pipe:1"])
                .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(err)?;
            let _tied = win::Contained::adopt(&child);
            let (mut from, picture) = (std::io::BufReader::new(child.stdout.take().unwrap()), send.clone());
            let received = Arc::new(Mutex::new(None));
            let latest = received.clone();
            let reader = std::thread::spawn(move || {
                let mut jpeg = vec![];
                // each one ends in FF D9, that never shows up inside
                while std::io::BufRead::read_until(&mut from, 0xd9, &mut jpeg).is_ok_and(|n| n > 0) {
                    if jpeg.ends_with(&[0xff, 0xd9]) {
                        *latest.lock().unwrap() = Some(clock());
                        picture(std::mem::take(&mut jpeg));
                    }
                }
            });
            let mut since = None;
            while self.0.load(Relaxed) == turn && child.try_wait().is_ok_and(|e| e.is_none()) && shown() {
                if win::minimized(w.window) {
                    since.get_or_insert_with(clock);
                    if stalled(since, *received.lock().unwrap(), clock()) { break; }
                } else {
                    since = None;
                    if !win::showing(w.window) || shape(w.window, 540) != shaped { break; }
                    if clock() - started > 5. && received.lock().unwrap().is_none() { break; }
                }
                std::thread::sleep(Duration::from_millis(300));
            }
            let _ = child.kill();
            let _ = child.wait();
            let _ = reader.join();
            if self.0.load(Relaxed) != turn || !shown() { break; }
            if win::minimized(w.window) {
                send(vec![1]);
                while self.0.load(Relaxed) == turn && shown() && win::minimized(w.window) {
                    std::thread::sleep(Duration::from_millis(300));
                }
            } else if received.lock().unwrap().is_none() && win::showing(w.window) && shape(w.window, 540) == shaped {
                return Err(tr!("No frames received. Try again.", "A janela não enviou imagens. Tente novamente.").into());
            }
        }
        Ok(())
    }
}

/// Writes the last minutes to a file, while the recording goes on.
pub fn save(handle: &AppHandle, log: fn(&str)) -> Res<PathBuf> {
    let shared = handle.state::<Replay>();
    if shared.saving.swap(true, Relaxed) {
        return Err(tr!("The last replay is still being saved.", "O último replay ainda está sendo salvo.").into());
    }
    let s = Settings::load();
    let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let takes = {
            let buffer = shared.buffer.lock().unwrap();
            let now = buffer.live.as_ref().map(|l| l.take(clock())).filter(|t| !t.pieces.is_empty());
            buffer.takes.iter().cloned().chain(now).collect()
        };
        let takes = trim(takes, s.replay.seconds());
        if takes.is_empty() {
            return Err(tr!("There is nothing recorded yet.", "Ainda não há nada gravado.").into());
        }
        win::chime(&s.clips.chime);
        write(&takes, &s.ffmpeg_path()?, &folder(&s), REPLAY, &s.replay.app, Local::now())
    }));
    let made = made.unwrap_or_else(|_| Err(tr!("The app ran into an unexpected error. The log has the details.", "O app encontrou um erro inesperado. O log tem os detalhes.").into()));
    if let Err(e) = &made {
        log(e);
    }
    *shared.failed.lock().unwrap() = made.as_ref().err().cloned().unwrap_or_default();
    shared.saving.store(false, Relaxed);
    if made.is_ok() {
        let _ = handle.emit("replay", ());
    }
    made
}

pub fn run(handle: AppHandle, log: fn(&str)) {
    std::thread::spawn(move || {
        let _ = fs::remove_dir_all(waiting());
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&handle, log)));
        let shared = handle.state::<Replay>();
        *shared.buffer.lock().unwrap_or_else(|e| e.into_inner()) = Buffer::default(); // also stops the recording
        if result.is_err() {
            *shared.status.lock().unwrap_or_else(|e| e.into_inner()) = Status { state: "off", problem: tr!("The recording stopped because of an error. Reopen the app.", "A gravação parou por um erro. Reabra o app.").into(), ..Default::default() };
            let _ = handle.emit("replay", ());
        }
        shared.gone.store(true, Relaxed);
    });
}

/// Films the window of the app whenever it is there, in takes: one for the last minutes, another for Record.
pub(crate) struct Filming {
    dir: PathBuf, // of the pieces
    turn: f64,
    tried: f64,
    encoder: Option<Way>,
    pub trouble: String,
    shaped: (u32, u32), // the shape of the window in the last look
    paused: Option<isize>,
    recipe: Option<(u32, bool)>,
}

impl Filming {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir, turn: clock(), tried: -100.0, encoder: None, trouble: String::new(), shaped: (0, 0), paused: None, recipe: None }
    }

    /// One look at the window, five times a second. `slow`: also at its size, every 2 s. `keep`: seconds.
    pub fn step(&mut self, buffer: &mut Buffer, s: &Settings, o: &ReplayOptions, keep: f64, slow: bool, log: fn(&str)) {
        let now = clock();
        let before = std::mem::replace(&mut self.turn, now);
        self.paused = self.paused.filter(|w| win::minimized(*w));
        if let Some(live) = &mut buffer.live {
            let asleep = now - before > 10.0; // the PC slept: that time is not part of the recording
            let died = live.recorder.child.try_wait().is_ok_and(|e| e.is_some());
            let old = now - live.recorder.started > 12.0 * 3600.0; // the time in the pieces goes back to zero after 26 h
            let minimized = win::minimized(live.recorder.window);
            if minimized {
                live.minimized_since.get_or_insert(now);
                if died || stalled(live.minimized_since, live.recorder.last_picture(), now) {
                    self.paused = Some(live.recorder.window);
                }
            } else {
                live.minimized_since = None;
            }
            if died && !minimized && win::showing(live.recorder.window) {
                let why = live.recorder.problem.lock().unwrap().trim().to_string();
                log(&format!("Recording of the window stopped: {why}"));
                self.trouble = why.lines().next().unwrap_or_default().into(); // all of it would fill the page
                if !live.recorder.has_picture() { self.encoder = s.ffmpeg_path().ok().map(|f| pick_encoder(&f, &[])) }
            }
            // Resized: another start puts it back in the middle, once the person has let it go.
            let moved = slow && !minimized && {
                let seen = shape(live.recorder.window, o.height);
                std::mem::replace(&mut self.shaped, seen) == seen && seen != live.shape
            };
            if died || old || asleep || moved || self.paused.is_some() || (!minimized && !win::showing(live.recorder.window)) || self.recipe != Some((o.minutes, o.voice)) {
                buffer.stop(if asleep { before } else { now });
                self.tried = if died && !minimized { now } else { -100.0 };
            }
        }
        if buffer.live.is_none() && self.paused.is_none() && now - self.tried > 3.0 {
            self.tried = now - 2.0; // looks for the window every second
            if let Some(w) = source(&o.app) {
                self.tried = now;
                let made = fs::create_dir_all(&self.dir).map_err(err).and_then(|_| s.ffmpeg_path()).and_then(|f| {
                    // not HEVC: a long replay would take minutes to become H.264
                    let e = *self.encoder.get_or_insert_with(|| pick_encoder(&f, &["h264_amf", "h264_nvenc"]));
                    Live::start(&f, o, e, &w, &self.dir, keep)
                });
                match made {
                    Ok(l) => (buffer.live, self.recipe) = (Some(l), Some((o.minutes, o.voice))),
                    Err(e) => {
                        log(&e);
                        self.trouble = e;
                    }
                }
            }
        }
        if let Some(l) = buffer.live.as_ref().filter(|l| l.recorder.has_picture()) {
            self.trouble = l.recorder.problem.lock().unwrap().lines().next().unwrap_or_default().into(); // it works again, or the disk is full
        }
    }

    pub fn state(&self, buffer: &Buffer) -> &'static str {
        if self.paused.is_some() { "paused" }
        else if buffer.live.as_ref().is_some_and(|l| l.recorder.has_picture() || l.minimized_since.is_none()) { "recording" } else { "waiting" }
    }
}

/// What the person has to know about the window being filmed now: a missing sound, and that there is no picture yet.
pub(crate) fn warnings(buffer: &Buffer) -> [String; 2] {
    let Some(l) = &buffer.live else { return Default::default() };
    let still = !l.recorder.has_picture() && clock() - l.recorder.started > 10.0;
    [l.warning.lock().unwrap().clone(), if still { tr!("The window has not given any picture yet.", "A janela ainda não deu nenhuma imagem.").into() } else { String::new() }]
}

fn work(handle: &AppHandle, log: fn(&str)) {
    let shared = handle.state::<Replay>();
    let (mut s, mut checked, mut film) = (Settings::load(), -100.0, Filming::new(waiting()));
    let (mut key, mut key_problem) = (String::new(), String::new());
    let mut picture = s.replay.picture();
    while !shared.quit.load(Relaxed) {
        std::thread::sleep(Duration::from_millis(200));
        let now = clock();
        let slow = now - checked > 2.0;
        if slow {
            checked = now;
            s = Settings::load();
        }
        let o = &s.replay;
        let mut guard = shared.buffer.lock().unwrap();
        let buffer = &mut *guard;

        if !o.on || picture != o.picture() {
            *buffer = Buffer::default(); // its files go with it
            picture = o.picture();
            (film.trouble, film.paused) = (String::new(), None);
        }
        if o.on { film.step(buffer, &s, o, o.seconds() + 10.0, slow, log) }
        if slow && !buffer.takes.is_empty() {
            let filmed = buffer.live.as_ref().map_or(0.0, |l| {
                let end = l.until(now);
                end - l.recorder.first_picture().unwrap_or(end)
            });
            buffer.takes = trim(std::mem::take(&mut buffer.takes), o.seconds() - filmed);
        }

        let ready = buffer.live.as_ref().is_some_and(|l| l.recorder.has_picture()) || !buffer.takes.is_empty();
        let [warning, still] = warnings(buffer);
        let state = if o.on { film.state(buffer) } else { "off" };
        drop(guard); // registering waits for the main thread

        // The shortcut belongs to this app only while there is something to save.
        let key_now = if o.on && ready { o.key.as_str() } else { "" };
        if key != key_now {
            if !key.is_empty() && key_problem.is_empty() {
                let _ = handle.global_shortcut().unregister(key.as_str()); // the one of the clips stays
            }
            (key, key_problem) = (key_now.into(), String::new());
            if !key.is_empty() {
                let done = handle.global_shortcut().on_shortcut(key.as_str(), move |h, _, e| {
                    if e.state == ShortcutState::Pressed {
                        let h = h.clone();
                        std::thread::spawn(move || save(&h, log));
                    }
                });
                if let Err(e) = done {
                    log(&format!("Shortcut {key}: {e}"));
                    key_problem = tr!("Another program, or Clips, already uses that shortcut. Choose another key.", "Outro programa, ou a aba Clips, já usa esse atalho. Escolha outra tecla.").into();
                }
            }
        }

        let failed = shared.failed.lock().unwrap().clone();
        let problem = [&failed, &film.trouble, &key_problem, &warning, &still].into_iter().find(|p| !p.is_empty()).map(|p| p.to_string()).unwrap_or_default();
        let status = Status { state, problem: if o.on { problem } else { String::new() }, saving: shared.saving.load(Relaxed), ready };
        let mut previous = shared.status.lock().unwrap();
        if *previous != status {
            *previous = status;
            drop(previous);
            let _ = handle.emit("replay", ());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_minimized_window_without_fresh_frames_pauses() {
        assert!(!stalled(None, None, 120.0));
        assert!(!stalled(Some(20.0), Some(1.0), 20.4));
        assert!(!stalled(Some(20.0), Some(49.5), 50.0));
        assert!(stalled(Some(20.0), None, 22.0));
        assert!(stalled(Some(20.0), Some(49.5), 52.0));
    }

    /// Films a window of ffplay (a flash and a beep every second), closed and opened again halfway, without the microphone.
    /// CS2HL_DATA=<empty folder> OUT=<folder> cargo test --release real_replay -- --ignored --nocapture
    #[test]
    #[ignore]
    fn real_replay() {
        let out = PathBuf::from(std::env::var("OUT").unwrap());
        let ff = Settings::default().ffmpeg_path().unwrap();
        let o = ReplayOptions { app: "ffplay.exe".into(), voice: false, minutes: 1, ..Default::default() };
        let t = clock();
        let encoder = pick_encoder(&ff, &["h264_amf", "h264_nvenc"]);
        eprintln!("{} {encoder:?} in {:.1} s", ff.display(), clock() - t);
        fs::create_dir_all(waiting()).unwrap();
        let mut buffer = Buffer::default();
        for turn in 0..2 {
            let source = "color=black:s=640x360:r=60[b];color=white:s=640x360:r=60[w];[b][w]overlay=enable='lt(mod(t,1),0.1)'[out0];sine=f=1000:r=48000,volume='if(lt(mod(t,1),0.1),1,0)':eval=frame,asetnsamples=480[out1]";
            // the second one stands up: it goes in the middle
            let size = [["-x", "640", "-y", "360"], ["-x", "400", "-y", "600"]][turn];
            let mut window = command(&crate::tools::program("ffmpeg", "ffplay.exe").unwrap()).args(["-loglevel", "error", "-volume", "12"]).args(size).args(["-f", "lavfi", "-i", source]).spawn().unwrap();
            let w = (0..50).find_map(|_| { std::thread::sleep(Duration::from_millis(200)); win::windows().into_iter().find(|w| w.pid == window.id()) }).expect("no window");
            buffer.live = Some(Live::start(&ff, &o, encoder, &w, &waiting(), o.seconds() + 10.0).unwrap());
            std::thread::sleep(Duration::from_secs(12));
            // never the window of the person: the settings of CS2HL_DATA have to name ffplay
            assert_eq!(Settings::load().replay.app, o.app);
            let (preview, seen) = (Preview::default(), std::sync::Arc::new(Mutex::new(vec![])));
            std::thread::scope(|scope| {
                let seen = seen.clone();
                scope.spawn(|| preview.show(&o.app, || true, move |jpeg| seen.lock().unwrap().push(jpeg)).unwrap());
                std::thread::sleep(Duration::from_secs(4));
                preview.stop();
            });
            let seen = seen.lock().unwrap();
            eprintln!("preview: {} pictures in 4 s", seen.iter().filter(|j| j.len() > 99).count());
            for (i, jpeg) in seen.iter().enumerate() { fs::write(out.join(format!("preview_{turn}_{i:03}.jpg")), jpeg).unwrap() }
            let live = buffer.live.as_ref().unwrap();
            eprintln!("turn {turn}: {encoder:?}, picture {}, problem {:?} {:?}", live.recorder.has_picture(), live.recorder.problem.lock().unwrap(), live.warning.lock().unwrap());
            buffer.stop(clock());
            let _ = window.kill();
            let _ = window.wait();
        }
        for (name, seconds) in [("all", 60.0), ("part", 15.0)] { // the second one starts in the middle of a take
            let made = write(&trim(buffer.takes.clone(), seconds), &ff, &out.join(name), REPLAY, &o.app, Local::now()).unwrap();
            eprintln!("{}", made.display());
        }
    }

    #[test]
    fn the_last_minutes_come_from_the_last_takes() {
        let spans = [(0.0, 100.0), (150.0, 150.0), (200.0, 260.0), (400.0, 430.0)];
        let last = |seconds| {
            let takes = spans.map(|(from, end)| Take { from, end, pieces: vec![], sounds: vec![] });
            trim(takes.into(), seconds).into_iter().map(|t| (t.from, t.end)).collect::<Vec<_>>()
        };
        assert_eq!(last(20.0), [(410.0, 430.0)]);
        assert_eq!(last(100.0), [(90.0, 100.0), (200.0, 260.0), (400.0, 430.0)]); // time without the window does not count
        assert_eq!(last(999.0).len(), 3);
        assert!(last(-5.0).is_empty() && trim(vec![], 60.0).is_empty());
    }

    #[test]
    fn trimming_reuses_the_piece_list_and_keeps_the_picture_at_the_cut() {
        let pieces: Vec<_> = [0.0, 1.0, 3.0].map(|at| Arc::new(Piece::of(at, vec![]))).into();
        let storage = pieces.as_ptr();
        let take = Take { from: 0.0, end: 4.0, pieces, sounds: vec![] };
        let kept = trim(vec![take], 2.0);
        assert_eq!(kept[0].pieces.as_ptr(), storage);
        assert_eq!(kept[0].from, 2.0);
        assert_eq!(kept[0].pieces.iter().map(|p| p.at).collect::<Vec<_>>(), [1.0, 3.0]);
        let kept = trim(kept, 1.0);
        assert_eq!(kept[0].pieces[0].at, 3.0);
    }

    #[test]
    fn only_our_files_are_listed_and_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let (d, name) = (dir.path(), "Replay_2026-12-21_10-00-00_Discord_5m03s.mp4");
        fs::create_dir(d.join("sub")).unwrap();
        for f in [name, "Recording_2026-12-21_11-00-00_Discord_125m00s.mp4", "holiday.mp4", "2026-12-16_19-24-40_Dust2_3K.mp4", "sub/Replay_2026-12-21_10-00-00_Discord_5m03s.mp4"] {
            fs::write(d.join(f), "x").unwrap();
        }
        let all = list(d, REPLAY);
        assert_eq!(all.iter().map(|s| (s.app.as_str(), s.seconds, s.size)).collect::<Vec<_>>(), [("Discord", 303, 1)]);
        assert!(ours(d, &d.join(name), REPLAY) && !ours(d, &d.join(name), RECORDING));
        assert_eq!(list(d, RECORDING).iter().map(|s| s.seconds).collect::<Vec<_>>(), [7500]);
        for bad in [d.join("holiday.mp4"), d.join("sub").join(name), d.join("sub").join("..").join(name), d.join("Replay_2026-12-21_10-00-00_X_1m00s.mp4"), PathBuf::from(name)] {
            assert!(!ours(d, &bad, REPLAY), "{}", bad.display());
        }
    }

    /// A tone of 25 s on the tape of the program and silence on the one of the microphone.
    fn tapes(dir: &Path, zero: f64, seconds: usize) -> Vec<Vec<Arc<Chunk>>> {
        [8000i16, 0].map(|loud| {
            let mut t = Tape { dir: dir.into(), zero, keep: 1000.0, at: 0, file: None, chunks: Chunks::default() };
            let sound: Vec<u8> = (0..seconds * RATE).flat_map(|i| [if i / 50 % 2 == 0 { loud } else { -loud }; 2]).flat_map(i16::to_le_bytes).collect();
            sound.chunks(4096).for_each(|c| t.write_all(c).unwrap());
            let out = t.chunks.lock().unwrap().iter().cloned().collect();
            out
        }).into()
    }

    #[test]
    fn the_sound_is_cut_to_the_sample() {
        let dir = tempfile::tempdir().unwrap();
        let mut tape = tapes(dir.path(), 100.0, 25).remove(0);
        assert_eq!(tape.iter().map(|c| c.at).collect::<Vec<_>>(), [100.0, 110.0, 120.0]);
        tape.remove(1);
        let out = dir.path().join("out");
        splice(&tape, 99.0, 121.0, &out).unwrap();
        let b = fs::read(&out).unwrap();
        assert_eq!(b.len(), 22 * RATE * FRAME);
        let loud = |second: f64| b[(second * RATE as f64) as usize * FRAME..][..FRAME].iter().any(|x| *x != 0);
        assert_eq!([0.5, 1.0, 10.9, 11.0, 20.9, 21.0, 21.9].map(loud), [false, true, true, false, false, true, true]);
        drop(tape);
        assert!(!dir.path().join("0.pcm").exists() && fs::read_dir(dir.path()).unwrap().count() == 1); // the chunks clean up after themselves
    }

    /// Two takes made by FFmpeg, the first one still for most of its time, become one file with the length asked for.
    #[test]
    fn takes_become_a_file() {
        let Ok(ffmpeg) = Settings::default().ffmpeg_path() else { return };
        let dir = tempfile::tempdir().unwrap();
        let take = |zero: f64, filmed: usize, end: f64| {
            let ts = dir.path().join("a.ts");
            let a = args!["-loglevel", "error", "-y", "-f", "lavfi", "-i", format!("testsrc=s=320x180:r=30:d={filmed}"), "-c:v", "libx264", "-pix_fmt", "yuv420p", "-g", 300, "-bf", 0, "-f", "mpegts", "-muxdelay", 0, "-muxpreload", 0, ts.display()];
            assert!(post::run(&ffmpeg, &a, &AtomicBool::new(false)).unwrap().0);
            Take { pieces: vec![Arc::new(Piece::of(zero, fs::read(&ts).unwrap()))], sounds: tapes(dir.path(), zero, (end - zero) as usize), from: zero, end }
        };
        let takes = trim(vec![take(100.0, 3, 120.0), take(200.0, 4, 204.0)], 14.0);
        assert_eq!(takes.iter().map(|t| (t.from, t.sounds[0].len())).collect::<Vec<_>>(), [(110.0, 1), (200.0, 1)]);
        let out = write(&takes, &ffmpeg, dir.path(), REPLAY, "Discord.exe", Local::now()).unwrap();
        let (seconds, audio) = post::probe(&ffmpeg, &out).unwrap();
        assert!(audio && (seconds - 14.0).abs() < 0.2, "{seconds}");
        assert_eq!(list(dir.path(), REPLAY)[0].seconds, 14);
        // the second take starts at 10 s: another picture than the still one before it
        let shot = |t: f64| { let p = dir.path().join("f.png"); post::grab(&ffmpeg, &out, t, "scale=320:-2", &p).unwrap(); fs::read(p).unwrap() };
        assert!(shot(2.0) == shot(9.0) && shot(9.0) != shot(11.0));
        assert_eq!(fs::read_dir(dir.path()).unwrap().flatten().filter(|e| e.path().is_dir()).count(), 0);
    }
}

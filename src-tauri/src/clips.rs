//! Clips made while the user plays. FFmpeg films the CS2 window with the video card's encoder and this module keeps the
//! last moments, already compressed, one second per piece. A clip is just a list of those pieces, so making one costs
//! nothing during the match. Who decides: the kills CS2 reports (live.rs) and a keyboard shortcut.
use crate::audio::{self, clock, Source};
use crate::config::{app_dir, err, Res, Settings};
use crate::discord::{self, Discord};
use crate::live::{self, Live};
use crate::post::{args, command};
use crate::{optimize, plan, post, steam, win};
use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};
use std::fs;
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    pub on: bool,
    pub auto: Vec<String>, // 2K, 3K, 4K, ACE, FACA
    pub before: f64,       // seconds around each kill
    pub after: f64,
    pub key: String,
    pub chime: String, // sound of a saved clip: marimba | cristal | kalimba | piano
    pub length: f64, // of a clip made with the shortcut
    pub height: u32,
    pub fps: u32,
    pub mbps: u32,
    pub sound: String, // game | all | none
    pub dir: String,   // empty = Clips inside the videos folder
    pub at_end: bool,  // files are written when the match ends or CS2 closes
    pub disk: bool,    // the last moments wait on the disk and not in memory
    pub discord: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            on: false,
            auto: ["3K", "4K", "ACE"].map(String::from).into(),
            before: 6.0,
            after: 3.0,
            key: "F8".into(),
            chime: "marimba".into(),
            length: 30.0,
            height: 1080,
            fps: 60,
            mbps: 20,
            sound: "game".into(),
            dir: String::new(),
            at_end: true,
            disk: false,
            discord: false,
        }
    }
}

impl Options {
    /// What changes the recording itself.
    fn recording(&self) -> impl PartialEq {
        (self.before.to_bits(), self.after.to_bits(), self.length.to_bits(), self.height, self.fps, self.mbps, self.sound.clone(), self.disk)
    }
}

pub fn folder(s: &Settings) -> PathBuf {
    if s.clips.dir.is_empty() { Path::new(&s.output_dir).join("Clips") } else { PathBuf::from(&s.clips.dir) }
}

// ---------- the last moments ----------

pub(crate) enum Data {
    Ram(Vec<u8>),
    Disk(PathBuf),
}

/// One second of video and sound (MPEG-TS), starting with a full picture.
pub(crate) struct Piece {
    n: u64,
    pub(crate) at: f64, // on `clock`
    pub(crate) data: Data,
}

#[cfg(test)]
impl Piece {
    pub(crate) fn of(at: f64, bytes: Vec<u8>) -> Self {
        Self { n: 0, at, data: Data::Ram(bytes) }
    }
}

impl Drop for Piece {
    fn drop(&mut self) {
        if let Data::Disk(p) = &self.data {
            let _ = fs::remove_file(p);
        }
    }
}

type Pieces = BTreeMap<u64, Arc<Piece>>;
static NEXT: AtomicU64 = AtomicU64::new(0);

/// Cuts FFmpeg's stream where each full picture starts.
#[derive(Default)]
struct Cutter {
    tables: [Vec<u8>; 2], // the stream's own index: every piece starts with it
    current: Option<(f64, Vec<u8>)>,
    last_picture: Option<f64>,
}

impl Cutter {
    /// The piece that ended, if this packet starts another: (its first moment, in seconds; its bytes).
    fn feed(&mut self, p: &[u8]) -> Option<(f64, Vec<u8>)> {
        let id = u16::from_be_bytes([p[1], p[2]]) & 0x1fff;
        if id == 0 || id == 0x1000 {
            self.tables[(id != 0) as usize] = p.to_vec();
            return None;
        }
        let (video, starts, extra) = (id == 0x100, p[1] & 0x40 != 0, p[3] & 0x20 != 0);
        if video && starts { self.last_picture = Some(clock()); }
        let mut done = None;
        if video && starts && extra && p[4] > 0 && p[5] & 0x40 != 0 {
            if let Some(t) = p.get(5 + p[4] as usize + 9..).filter(|t| t.len() >= 5) {
                let ticks = ((t[0] as u64 >> 1 & 7) << 30) | ((t[1] as u64) << 22) | ((t[2] as u64 >> 1) << 15) | ((t[3] as u64) << 7) | (t[4] as u64 >> 1);
                done = self.current.replace((ticks as f64 / 90000.0, self.tables.concat()));
            }
        }
        if let Some((_, bytes)) = &mut self.current {
            bytes.extend_from_slice(p);
        }
        done
    }
}

/// Read MPEG-TS in batches, including packets split across pipe reads. Never wait
/// for input under the lock. Publish under it so `all` cannot miss a completed piece.
fn read_pieces(mut input: impl Read, cut: &Mutex<Cutter>, mut publish: impl FnMut(f64, Vec<u8>)) {
    const PACKET: usize = 188;
    let mut buffer = [0; PACKET * 336];
    let mut tail = 0;
    loop {
        let n = match input.read(&mut buffer[tail..]) {
            Ok(0) => break,
            Ok(n) => n + tail,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        tail = n % PACKET;
        let mut cutter = cut.lock().unwrap();
        for packet in buffer[..n - tail].chunks_exact(PACKET) {
            if let Some((at, bytes)) = cutter.feed(packet) {
                publish(at, bytes);
            }
        }
        buffer.copy_within(n - tail..n, 0);
    }
}

/// What a recorder films, and how.
pub(crate) struct Film {
    pub height: u32,
    pub fps: u32,
    pub mbps: u32,
    pub fit: &'static str, // how gfxcapture puts the window in the 16:9 frame
    pub sound: Option<Source>,
    pub keep: f64, // seconds
    pub disk: Option<PathBuf>, // the folder of the pieces; none = memory
    pub only_disk: bool, // too long for the memory: with the disk full, pieces are lost instead
}

pub(crate) struct Recorder {
    pub(crate) child: Child,
    stop: Arc<AtomicBool>,
    ring: Arc<Mutex<VecDeque<Arc<Piece>>>>,
    cutter: Arc<Mutex<Cutter>>,
    pub(crate) problem: Arc<Mutex<String>>,
    pub(crate) started: f64,
    pub(crate) window: isize,
    screen: bool, // films the monitor: the window gave no picture
}

/// The largest picture of a window that fits in `w`x`h`; the black bars go around it.
pub(crate) fn fitted((a, b): (i32, i32), w: u32, h: u32) -> (u32, u32) {
    if a <= 0 || b <= 0 { return (w, h) }
    let k = (w as f64 / a as f64).min(h as f64 / b as f64);
    let even = |x: i32, most: u32| ((x as f64 * k / 2.0).round() as u32 * 2).clamp(2, most);
    (even(a, w), even(b, h))
}

/// What FFmpeg films: a window (`hwnd=`) or a monitor, in the middle of a picture of `w`x`h`. gfxcapture leaves it at the corner.
/// `direct`: the pictures stay in the video card, if they need no bars.
pub(crate) fn camera(source: &str, inside: (i32, i32), (w, h): (u32, u32), fps: u32, fit: &str, direct: bool) -> String {
    let (a, b) = if fit == "scale_aspect" { fitted(inside, w, h) } else { (w, h) };
    // Asked for exactly `fps`, gfxcapture misses some of them (52 of 60 on a 75 Hz screen): it looks 3 times as often, and one of each 3 is kept.
    let film = format!("gfxcapture={source}:capture_cursor=0:max_framerate={}:width={a}:height={b}:resize_mode={fit},select='if(gte(t,ld(0)-0.003),st(0,max(ld(0)+1/{fps},t))*0+1)'", fps * 3);
    if (a, b) != (w, h) {
        format!("{film},hwdownload,format=bgra,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2")
    } else if direct {
        film
    } else {
        // No borders: pass the downloaded surface on without a padding filter.
        format!("{film},hwdownload,format=bgra")
    }
}

impl Recorder {
    pub(crate) fn start(ffmpeg: &Path, o: Film, (encoder, direct): Way, window: isize, screen: bool) -> Res<Self> {
        let (w, h) = (o.height * 16 / 9 / 2 * 2, o.height);
        let source = if screen { format!("hmonitor={}", win::monitor_of(window)) } else { format!("hwnd={window}") };
        let zero = clock();
        let unix = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(err)?.as_micros();
        // Frames count from `zero`, like the sound: the first one is stamped with the time that really passed.
        let filter = format!(
            "{},setpts='PTS-STARTPTS+if(eq(N,0),st(0,(RTCTIME-{unix})/1000000/TB),ld(0))'[v]",
            camera(&source, if screen { (0, 0) } else { win::inside(window) }, (w, h), o.fps, o.fit, direct)
        );
        let mute = o.sound.is_none();
        let mut a = args!["-hide_banner", "-loglevel", "error"];
        if !mute {
            a.extend(args!["-f", "s16le", "-ar", audio::RATE, "-ac", 2, "-thread_queue_size", 1024, "-i", "pipe:0"]);
        }
        if direct { a.extend(on_card()) }
        // Capture, selection and timestamps run one after the other: a pool of threads per core would stand idle.
        if encoder.ends_with("_amf") {
            a.extend(args!["-filter_complex_threads", 1]);
        }
        a.extend(args!["-filter_complex", filter, "-map", "[v]"]);
        if !mute {
            a.extend(args!["-map", "0:a", "-c:a", "aac", "-b:a", "192k"]);
        }
        let peak = format!("{}M", o.mbps * 3 / 2);
        // vfr: after a while minimized, the game must not come with thousands of repeated pictures to compress.
        // The time base: without it each picture is stamped on the coarse grid of max_framerate, 11 ms at 30 fps.
        a.extend(args!["-fps_mode", "vfr", "-enc_time_base:v", "1:90000", "-g", o.fps, "-force_key_frames", "expr:if(isnan(prev_forced_t),1,gte(t,prev_forced_t+1))", "-bf", 0, "-c:v", encoder, "-b:v", format!("{}M", o.mbps), "-maxrate", peak, "-bufsize", peak]);
        a.extend(live_encoder(encoder));
        a.extend(args!["-f", "mpegts", "-muxdelay", 0, "-muxpreload", 0, "-mpegts_flags", "+pat_pmt_at_frames", "-flush_packets", 1, "pipe:1"]);
        // Below normal, a busy processor leaves it without pictures, and gfxcapture gives up after 1 s. Only without a card to
        // compress is it heavy enough for the game to come first.
        const NO_WINDOW: u32 = 0x0800_0000;
        let priority = if encoder == "libx264" { 0x4000 } else { 0x20 };
        let mut child = command(ffmpeg)
            .args(&a)
            .creation_flags(priority | NO_WINDOW)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(err)?;
        let stop = Arc::new(AtomicBool::new(false));
        let problem = Arc::new(Mutex::new(String::new()));
        if let Some(source) = o.sound {
            let (stdin, stop, problem) = (child.stdin.take().unwrap(), stop.clone(), problem.clone());
            std::thread::spawn(move || {
                if let Err(e) = audio::pump(source, zero, stdin, &stop, &|_| ()) {
                    *problem.lock().unwrap() = t!("The clips have no sound: {e}", "Os clipes estão sem som: {e}");
                }
            });
        }
        let (mut stderr, to) = (child.stderr.take().unwrap(), problem.clone());
        std::thread::spawn(move || {
            let mut text = String::new();
            let _ = stderr.read_to_string(&mut text);
            if !text.is_empty() {
                *to.lock().unwrap() = text;
            }
        });
        let ring = Arc::new(Mutex::new(VecDeque::new()));
        let cutter = Arc::new(Mutex::new(Cutter::default()));
        let (stdout, to, cut, full) = (child.stdout.take().unwrap(), ring.clone(), cutter.clone(), problem.clone());
        std::thread::spawn(move || {
            NEXT.fetch_add(1, Relaxed); // not a continuation of an earlier recording
            read_pieces(stdout, &cut, |at, mut bytes| {
                let n = NEXT.fetch_add(1, Relaxed);
                let file = o.disk.as_ref().map(|d| d.join(format!("{n}.ts")));
                let data = match file {
                    Some(f) if fs::write(&f, &bytes).is_ok() => Data::Disk(f),
                    Some(f) if o.only_disk => {
                        let _ = fs::remove_file(f); // half of it
                        *full.lock().unwrap() = tr!("Could not write to the disk. Check whether it is full.", "Não consegui gravar no disco. Veja se ele está cheio.").into();
                        return;
                    }
                    _ => {
                        bytes.shrink_to_fit(); // only RAM pieces retain spare capacity
                        Data::Ram(bytes)
                    }
                };
                let mut ring: std::sync::MutexGuard<VecDeque<Arc<Piece>>> = to.lock().unwrap();
                ring.push_back(Arc::new(Piece { n, at: zero + at, data }));
                // by the next one: a window that stands still gives one piece for all that time
                while ring.get(1).is_some_and(|p| p.at < zero + at - o.keep) {
                    ring.pop_front();
                }
            });
        });
        Ok(Self { child, stop, ring, cutter, problem, started: zero, window, screen })
    }

    fn filming(&self) -> bool {
        !self.ring.lock().unwrap().is_empty()
    }

    /// There is some picture, even if the window stands still.
    pub(crate) fn has_picture(&self) -> bool {
        self.filming() || self.cutter.lock().unwrap().current.is_some()
    }

    pub(crate) fn last_picture(&self) -> Option<f64> {
        self.cutter.lock().unwrap().last_picture
    }

    /// Same start as `all`, without copying the unfinished piece just to measure the recording.
    pub(crate) fn first_picture(&self) -> Option<f64> {
        let cutter = self.cutter.lock().unwrap();
        let ring = self.ring.lock().unwrap();
        ring.front().map(|p| p.at).or_else(|| cutter.current.as_ref().map(|(at, _)| self.started + at))
    }

    /// All there is, with the piece still being filmed: a window that stands still never ends it.
    pub(crate) fn all(&self) -> Vec<Arc<Piece>> {
        let cutter = self.cutter.lock().unwrap();
        let mut out: Vec<_> = self.ring.lock().unwrap().iter().cloned().collect();
        if let Some((at, bytes)) = &cutter.current {
            out.push(Arc::new(Piece { n: u64::MAX, at: self.started + at, data: Data::Ram(bytes.clone()) }));
        }
        out
    }

    /// The pieces that show the moments from `from` to `to`.
    fn take(&self, from: f64, to: f64) -> Pieces {
        between(self.ring.lock().unwrap().iter(), from, to)
    }
}

fn between<'a>(pieces: impl Iterator<Item = &'a Arc<Piece>>, from: f64, to: f64) -> Pieces {
    pieces.filter(|p| p.at + 1.0 > from && p.at < to).map(|p| (p.n, p.clone())).collect()
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn live_encoder(encoder: &str) -> Vec<String> {
    match encoder {
        "libx264" => args!["-preset", "ultrafast", "-pix_fmt", "yuv420p"],
        "hevc_amf" => args!["-usage", "transcoding", "-quality", "speed", "-rc", "vbr_peak", "-header_insertion_mode", "idr"], // each piece starts alone
        // no B frames nor lookahead here: 4 pictures of the card waiting are enough
        "h264_amf" => args!["-usage", "transcoding", "-quality", "speed", "-rc", "vbr_peak", "-async_depth", 4],
        e if e.ends_with("_nvenc") => args!["-preset", "p2", "-rc", "vbr"],
        _ => vec![],
    }
}

/// How to compress: the encoder, and whether it takes the pictures straight from the video card, without the trip to the memory and back.
pub(crate) type Way = (&'static str, bool);

/// Pictures that the shaders of the card can read: newer AMD cards refuse the others in H.264 (error 18).
fn on_card() -> Vec<String> {
    args!["-init_hw_device", "d3d11va=card,SHADER=1", "-filter_hw_device", "card"]
}

/// The first of `direct` that takes the pictures from the card; then the first encoder of the card; the processor is the last choice.
pub(crate) fn pick_encoder(ffmpeg: &Path, direct: &[&'static str]) -> Way {
    let works = |e: &str, input: Vec<String>| {
        let mut a = args!["-loglevel", "error"];
        a.extend(input);
        a.extend(args!["-frames:v", 5, "-c:v", e]);
        a.extend(live_encoder(e));
        a.extend(args!["-f", "null", "-"]);
        post::run(ffmpeg, &a, &AtomicBool::new(false)).is_ok_and(|r| r.0)
    };
    // the picture of the screen is only to try the encoder: it goes nowhere
    let card = direct.iter().find(|e| works(e, [on_card(), args!["-filter_complex", "ddagrab=framerate=30:video_size=640x480"]].concat())).map(|e| (*e, true));
    let memory = || ["h264_amf", "h264_nvenc", "h264_qsv"].into_iter().find(|e| works(e, args!["-f", "lavfi", "-i", "color=black:s=1280x720:r=30,format=bgra"])).unwrap_or("libx264");
    card.unwrap_or_else(|| (memory(), false))
}

/// Where the last moments wait when they are kept on the disk.
fn waiting() -> PathBuf {
    app_dir().join("clips")
}

// ---------- what deserves a clip ----------

struct Clip {
    label: String,
    map: String,
    when: DateTime<Local>,
    pieces: Pieces,
}

/// The kills of the current round, with what was filmed around each.
#[derive(Default)]
struct Round {
    kills: Vec<(f64, bool)>, // when; with the knife
    taken: usize,
    pieces: Pieces,
}

impl Round {
    /// Holds what was filmed around the kills, once it has all been filmed (`force`: what there is by now).
    fn hold(&mut self, now: f64, o: &Options, force: bool, film: &dyn Fn(f64, f64) -> Pieces) {
        while let Some((at, _)) = self.kills.get(self.taken).copied().filter(|k| force || now > k.0 + o.after + 2.0) {
            let mut from = at - o.before;
            if self.taken > 0 {
                let last = self.kills[self.taken - 1].0 + o.after;
                if from - last < 6.0 {
                    from = from.min(last); // too close to cut between them
                }
            }
            self.pieces.extend(film(from, at + o.after));
            self.taken += 1;
        }
    }

    fn end(self, auto: &[String], map: &str) -> Option<Clip> {
        let streak = match self.kills.len() { 0 | 1 => "", 2 => "2K", 3 => "3K", 4 => "4K", _ => "ACE" };
        let knife = if self.kills.iter().any(|k| k.1) { "FACA" } else { "" };
        let label = [streak, knife].into_iter().find(|l| auto.iter().any(|a| a == l))?;
        (!self.pieces.is_empty()).then(|| Clip { label: label.into(), map: plan::map_name(map), when: Local::now(), pieces: self.pieces })
    }
}

/// Follows what CS2 reports and turns it into clips.
#[derive(Default)]
struct Match {
    live: Live,
    counted: Option<i64>, // my kills so far
    round: Round,
    ready: Vec<Clip>, // to be written
    over: bool,       // the match ended: time to write
}

impl Match {
    fn close(&mut self, o: &Options, film: &dyn Fn(f64, f64) -> Pieces) {
        self.round.hold(clock(), o, true, film);
        self.ready.extend(std::mem::take(&mut self.round).end(&o.auto, &self.live.map));
    }

    /// True if another match started.
    fn hear(&mut self, at: f64, new: Live, o: &Options, film: &dyn Fn(f64, f64) -> Pieces) -> bool {
        let fresh = new.map != self.live.map;
        let ended = new.phase == "gameover" && self.live.phase != "gameover";
        if fresh || ended || (new.round == "freezetime" && self.live.round != "freezetime") {
            self.close(o, film);
        }
        self.over |= fresh || ended;
        if fresh {
            self.counted = None; // the app may have opened in the middle of it
        }
        if new.phase == "warmup" || new.side.is_empty() {
            self.counted = None;
        } else {
            let more = new.kills - self.counted.unwrap_or(new.kills);
            self.round.kills.extend((0..more).map(|_| (at, new.knife)));
            self.counted = Some(new.kills);
        }
        self.live = new;
        fresh
    }
}

/// A path for this clip that no file has yet.
pub(crate) fn free(dir: &Path, name: &str) -> PathBuf {
    let first = dir.join(format!("{name}.mp4"));
    if !first.exists() {
        return first;
    }
    (2..).map(|n| dir.join(format!("{name} ({n}).mp4"))).find(|p| !p.exists()).unwrap()
}

/// Joins the pieces into an .mp4. Where pieces are missing, the clip cuts. `again`: what was filmed in HEVC becomes H.264, which
/// opens anywhere, with these Mbps; else nothing is compressed again.
fn write(clip: &Clip, ffmpeg: &Path, dir: &Path, again: Option<u32>) -> Res<PathBuf> {
    fs::create_dir_all(dir).map_err(err)?;
    let tmp = tempfile::tempdir().map_err(err)?;
    let mut runs: Vec<Vec<&Piece>> = vec![];
    for p in clip.pieces.values() {
        match runs.last_mut().filter(|r| r.last().unwrap().n + 1 == p.n) {
            Some(run) => run.push(p),
            None => runs.push(vec![p]),
        }
    }
    let mut list = String::new();
    for (i, run) in runs.iter().enumerate() {
        let mut file = fs::File::create(tmp.path().join(format!("{i}.ts"))).map_err(err)?;
        for p in run {
            match &p.data {
                Data::Ram(b) => std::io::Write::write_all(&mut file, b).map_err(err)?,
                Data::Disk(from) => { std::io::copy(&mut fs::File::open(from).map_err(err)?, &mut file).map_err(err)?; }
            }
        }
        list += &format!("file '{i}.ts'\n");
    }
    let names = tmp.path().join("list.txt");
    fs::write(&names, list).map_err(err)?;
    let place = if clip.map.is_empty() { "CS2".into() } else { plan::safe(&clip.map) };
    let name = format!("{}_{place}_{}", clip.when.format("%Y-%m-%d_%H-%M-%S"), clip.label);
    let out = free(dir, &name);
    let join = |before: Vec<String>, how: Vec<String>| {
        let mut a = args!["-loglevel", "error", "-y"];
        a.extend(before);
        a.extend(args!["-f", "concat", "-i", names.display(), "-c", "copy"]);
        a.extend(how);
        a.extend(args!["-movflags", "+faststart", out.display()]);
        post::run(ffmpeg, &a, &AtomicBool::new(false))
    };
    if let Some(mbps) = again {
        let peak = format!("{}M", mbps * 3 / 2);
        // The AMF queue holds decoded D3D11 surfaces. Bound the in-flight work without
        // reducing the decoder's reference pool, bitrate or quality preset.
        let convert = |bounded: bool| {
            let mut how = args!["-c:v", "h264_amf", "-usage", "transcoding", "-quality", "quality", "-rc", "vbr_peak", "-bf", 0, "-b:v", format!("{mbps}M"), "-maxrate", peak, "-bufsize", peak];
            if bounded { how.extend(args!["-async_depth", 4]); }
            join(args!["-hwaccel", "d3d11va", "-hwaccel_output_format", "d3d11", "-extra_hw_frames", 24], how)
        };
        let mut done = convert(true);
        if matches!(&done, Ok((false, why)) if why.contains("async_depth")) {
            done = convert(false); // older custom FFmpeg
        }
        if done.is_ok_and(|d| d.0) { return Ok(out) } // if not, better in HEVC than lost
    }
    let (ok, log) = join(vec![], vec![])?;
    if ok { Ok(out) } else { Err(t!("Could not save a clip: {log}", "Não consegui salvar um clipe: {log}")) }
}

#[derive(Serialize)]
pub struct Saved {
    pub path: PathBuf,
    map: String,
    label: String,
    date: i64, // ms
}

/// The clips of the folder, newest first.
pub fn list(s: &Settings) -> Vec<Saved> {
    saved(&folder(s))
}

pub fn saved(dir: &Path) -> Vec<Saved> {
    static NAME: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"^\d{4}-\d\d-\d\d_\d\d-\d\d-\d\d_(.+)_([^_ ]+)( \(\d+\))?\.mp4$").unwrap());
    let read = |e: fs::DirEntry| {
        let file = e.file_name().to_string_lossy().into_owned();
        let c = NAME.captures(&file)?;
        let date = DateTime::<Local>::from(e.metadata().ok()?.modified().ok()?).timestamp_millis();
        Some(Saved { path: e.path(), map: c[1].into(), label: c[2].into(), date })
    };
    let mut out: Vec<Saved> = fs::read_dir(dir).into_iter().flatten().flatten().filter_map(read).collect();
    out.sort_by_key(|c| std::cmp::Reverse(c.date));
    out
}

/// Takes clips or replays to a folder, also on another disk, and returns how many. One with the same name there gets a number.
pub fn relocate(files: Vec<PathBuf>, to: &Path, tx: &mut crate::folders::Transfer) -> usize {
    files.iter().filter(|f| {
        let stem = f.file_stem().unwrap().to_string_lossy();
        let name = stem.strip_suffix(')').and_then(|s| s.rsplit_once(" (")).map_or(&*stem, |s| s.0);
        tx.take(f, &free(to, name))
    }).count()
}

// ---------- the thread that runs it all ----------

#[derive(Clone, Default, PartialEq, Serialize)]
pub struct Status {
    state: &'static str, // off | waiting (for CS2) | idle (not a competitive match) | starting | recording
    problem: String,
    heard: bool,    // CS2 is reporting the match
    pending: usize, // clips to be written when the match ends
    live: Live,
}

#[derive(Default)]
pub struct Clips {
    pub status: Mutex<Status>,
    pressed: Mutex<Vec<f64>>,
    quit: AtomicBool,
    gone: AtomicBool,
}

impl Clips {
    /// Writes what is pending and stops.
    pub fn finish(&self) {
        self.quit.store(true, Relaxed);
        for _ in 0..600 {
            if self.gone.load(Relaxed) {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

pub fn run(handle: AppHandle, busy: impl Fn() -> bool + Send + 'static, log: fn(&str)) {
    std::thread::spawn(move || {
        let _ = fs::remove_dir_all(waiting());
        let _ = fs::create_dir_all(waiting());
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&handle, &busy, log)));
        let clips = handle.state::<Clips>();
        if result.is_err() {
            optimize::game(None); // nobody will tell when CS2 closes
            *clips.status.lock().unwrap_or_else(|e| e.into_inner()) = Status { state: "off", problem: tr!("Clip recording stopped because of an error. Reopen the app.", "A gravação de clipes parou por um erro. Reabra o app.").into(), ..Default::default() };
            let _ = handle.emit("clips", ());
        }
        clips.gone.store(true, Relaxed);
    });
}

/// The Discord status, on a thread of its own: its pipe may make us wait. Gets (application id, status).
fn discord_thread(log: fn(&str)) -> std::sync::mpsc::Sender<Option<(String, serde_json::Value)>> {
    let (send, wanted) = channel::<Option<(String, serde_json::Value)>>();
    std::thread::spawn(move || {
        let (mut link, mut want, mut shown, mut said) = (None::<Discord>, None, None, String::new());
        loop {
            // Only a failed update needs a timer to retry.
            let next = if want == shown {
                wanted.recv().map_err(|_| RecvTimeoutError::Disconnected)
            } else {
                wanted.recv_timeout(Duration::from_secs(4))
            };
            match next {
                Ok(w) => want = wanted.try_iter().last().unwrap_or(w),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            if want == shown {
                continue;
            }
            let result = match &want {
                None => link.take().map_or(Ok(()), |mut d| d.show(None)),
                Some((id, what)) => {
                    if link.as_ref().is_none_or(|d| d.id != *id) {
                        link = None;
                        match Discord::connect(id) {
                            Ok(d) => link = Some(d),
                            Err(e) => {
                                if e != said {
                                    log(&e);
                                    said = e;
                                }
                                continue;
                            }
                        }
                    }
                    link.as_mut().unwrap().show(Some(what.clone()))
                }
            };
            match result {
                Ok(()) => shown = want.clone(),
                Err(e) => {
                    log(&e);
                    (link, shown) = (None, None);
                }
            }
            std::thread::sleep(Duration::from_secs(4));
        }
    });
    send
}

fn work(handle: &AppHandle, busy: &dyn Fn() -> bool, log: fn(&str)) {
    let shared = handle.state::<Clips>();
    // Tests film another program.
    let game = std::env::var("CS2HL_GAME").unwrap_or("cs2.exe".into());
    let (send, posts) = channel();
    let mut send = Some(send);
    let presence = discord_thread(log);
    let card = crate::presence::Card::default();
    card.follow();
    let mut game_now = Match::default();
    let (mut s, mut checked, mut pid, mut tried, mut since) = (Settings::load(), -100.0, None::<u32>, -100.0, 0);
    let (mut recorder, mut made_with, mut encoder, mut blind) = (None::<Recorder>, None, None::<Way>, false);
    let mut earlier = Vec::<Arc<Piece>>::new(); // filmed before the recording stopped by itself and started again
    let (mut key, mut key_problem, mut manual, mut installed) = (String::new(), String::new(), Vec::<f64>::new(), None::<bool>);
    let mut own = None::<u32>; // the CS2 the person opened
    let mut moved = false; // the game changed windows: films the new one
    let (mut status, mut setup_problem, mut presented) = (Status::default(), String::new(), None);
    loop {
        let (quit, now) = (shared.quit.load(Relaxed), clock());
        // Slow checks: the settings, and whether CS2 is open.
        if now - checked > 2.0 {
            checked = now;
            s = Settings::load();
            let wanted = s.clips.on || s.clips.discord;
            // an app under test leaves the file of the real one alone
            let mine = std::env::var_os("CS2HL_DATA").is_none() || !s.cs2_dir.is_empty();
            if mine && installed != Some(wanted) {
                let done = steam::find_cs2(&s.cs2_dir).and_then(|cs2| live::install(&cs2, wanted));
                installed = Some(wanted);
                setup_problem = done.err().unwrap_or_default();
                if !setup_problem.is_empty() {
                    log(&setup_problem);
                }
            }
            if let Some(to) = if wanted { send.take() } else { None } {
                if let Err(e) = live::listen(move |v| { let _ = to.send((clock(), v)); }) {
                    log(&e);
                    setup_problem = e;
                }
            }
            // This app's own CS2 has no window on this desktop. `busy` alone does not tell: a video may be waiting for the match to end.
            let open = win::pids(&game);
            own = open.iter().copied().find(|p| own == Some(*p) || win::window_of(*p).is_some());
            optimize::game(own);
            let found = if busy() { own } else { open.first().copied() };
            if found != pid {
                pid = found;
                status.heard = false;
                since = Local::now().timestamp();
            }
            moved = recorder.as_ref().zip(pid.and_then(win::window_of)).is_some_and(|(r, w)| r.window != w);
        }
        let o = &s.clips;
        let film = |from: f64, to: f64| {
            let mut pieces = between(earlier.iter(), from, to);
            pieces.extend(recorder.as_ref().map(|r: &Recorder| r.take(from, to)).unwrap_or_default());
            pieces
        };

        // The match.
        let held = game_now.ready.len();
        let mut heard = vec![];
        match posts.recv_timeout(Duration::from_millis(100)) {
            Ok(first) => heard = [first].into_iter().chain(posts.try_iter()).collect(),
            Err(RecvTimeoutError::Disconnected) => std::thread::sleep(Duration::from_millis(100)),
            Err(RecvTimeoutError::Timeout) => {}
        }
        for (at, v) in heard.into_iter().filter(|_| pid.is_some()) {
            status.heard = true;
            let new = game_now.live.next(&v);
            if game_now.hear(at, new, o, &film) {
                since = Local::now().timestamp();
                if !game_now.live.map.is_empty() {
                    optimize::new_match();
                }
            }
        }
        game_now.round.hold(now, o, false, &film);
        if pid.is_none() && !game_now.live.map.is_empty() {
            game_now.hear(now, Live::default(), o, &film);
        }

        if game_now.ready.len() > held {
            win::chime(&o.chime);
        }

        // Only competitive matches: the game reports Premier with this same name.
        let wanted = pid.filter(|_| o.on && !quit && game_now.live.mode == "competitive");

        // The shortcut. Waits for the last second to be filmed.
        manual.extend(shared.pressed.lock().unwrap().drain(..));
        let due: Vec<f64> = manual.iter().copied().filter(|at| now > at + 2.0 || wanted.is_none()).collect();
        manual.retain(|at| !due.contains(at));
        for at in due {
            let pieces = film(at - o.length, at + 0.5);
            if !pieces.is_empty() {
                game_now.ready.push(Clip { label: "Clipe".into(), map: plan::map_name(&game_now.live.map), when: Local::now(), pieces });
            }
        }

        // Recording.
        if wanted.is_none() && recorder.is_some() {
            game_now.close(o, &film);
            game_now.over = true;
        }
        let died = recorder.as_mut().is_some_and(|r| r.child.try_wait().is_ok_and(|e| e.is_some()));
        if died {
            log(&format!("Clip recording stopped ({}): {}", optimize::last_load(), recorder.as_ref().unwrap().problem.lock().unwrap().trim()));
            if !recorder.as_ref().unwrap().filming() {
                encoder = s.ffmpeg_path().ok().map(|f| pick_encoder(&f, &[]));
                earlier.clear(); // another encoder: the two do not go in one file
            }
        }
        // No picture although the game is in front: films the whole monitor instead.
        let black = recorder.as_ref().is_some_and(|r| !r.screen && now - r.started > 10.0 && !r.filming() && win::in_front(r.window));
        if black {
            log("The CS2 window gave no picture: recording the monitor.");
        }
        blind = (blind || black) && wanted.is_some();
        let recipe = (o.recording(), s.stretched);
        let other = wanted.is_none() || made_with.as_ref().is_some_and(|m| *m != recipe);
        let keep = o.length.max(o.before + o.after) + 10.0;
        if other || died || black || std::mem::take(&mut moved) {
            if let Some(r) = recorder.take() { earlier.extend(r.ring.lock().unwrap().iter().cloned()) }
            made_with = None;
        }
        earlier.retain(|p| !other && p.at > now - keep);
        if let Some(p) = wanted.filter(|_| recorder.is_none() && now - tried > 3.0) {
            tried = now;
            if let Some(window) = win::window_of(p) {
                let made = s.ffmpeg_path().and_then(|f| {
                    let e = *encoder.get_or_insert_with(|| pick_encoder(&f, &["h264_amf", "h264_nvenc", "hevc_amf"]));
                    let film = Film {
                        height: o.height, fps: o.fps, mbps: if e.0 == "hevc_amf" { o.mbps * 5 / 4 } else { o.mbps }, fit: if s.stretched { "scale" } else { "scale_aspect" },
                        sound: match o.sound.as_str() { "none" => None, "all" => Some(Source::AllBut(std::process::id())), _ => Some(Source::Program(p)) },
                        keep, disk: o.disk.then(waiting), only_disk: false,
                    };
                    Recorder::start(&f, film, e, window, blind)
                });
                match made {
                    Ok(r) => (recorder, made_with) = (Some(r), Some(recipe)),
                    Err(e) => log(&e),
                }
            }
        }

        // The shortcut belongs to this app only while CS2 is open.
        let key_now = if wanted.is_some() { o.key.as_str() } else { "" };
        if key != key_now {
            if !key.is_empty() && key_problem.is_empty() {
                let _ = handle.global_shortcut().unregister(key.as_str()); // only its own: Replay Buffer has another
            }
            key = key_now.into();
            key_problem = String::new();
            if !key.is_empty() {
                let done = handle.global_shortcut().on_shortcut(key.as_str(), |h, _, e| {
                    if e.state == ShortcutState::Pressed {
                        h.state::<Clips>().pressed.lock().unwrap().push(clock());
                        win::chime(&Settings::load().clips.chime);
                    }
                });
                if let Err(e) = done {
                    log(&format!("Shortcut {key}: {e}"));
                    key_problem = tr!("Another program already uses that shortcut. Choose another key in the settings of the Clips tab.", "Outro programa já usa esse atalho. Escolha outra tecla nos ajustes da aba Clips.").into();
                }
            }
        }

        // Writing, on another thread: nothing filmed meanwhile is missed.
        let size = |c: &Clip| c.pieces.values().map(|p| if let Data::Ram(b) = &p.data { b.len() } else { 0 }).sum::<usize>();
        let full = game_now.ready.iter().map(size).sum::<usize>() > 1 << 30;
        let over = std::mem::take(&mut game_now.over);
        if !game_now.ready.is_empty() && (!o.at_end || over || full || quit || game_now.live.map.is_empty()) {
            let (clips, s, handle) = (std::mem::take(&mut game_now.ready), s.clone(), handle.clone());
            let again = encoder.filter(|e| e.0 == "hevc_amf").map(|_| o.mbps * 3 / 2);
            let job = std::thread::spawn(move || {
                for c in &clips {
                    if let Err(e) = s.ffmpeg_path().and_then(|f| write(c, &f, &folder(&s), again)) {
                        log(&e);
                    }
                }
                let _ = handle.emit("clips", ());
            });
            if quit {
                let _ = job.join();
            }
        }

        let telling = o.discord && pid.is_some() && !quit;
        let on_steam = card.text(telling);
        let show = telling.then(|| (discord::ID.to_string(), discord::activity(&game_now.live, &on_steam, since)));
        if presented != show {
            presented = show.clone();
            let _ = presence.send(show);
        }

        let filming = recorder.as_ref().is_some_and(Recorder::filming);
        let sound = recorder.as_ref().map(|r| r.problem.lock().unwrap().lines().next().unwrap_or_default().to_string()).unwrap_or_default();
        status.problem = [&setup_problem, &key_problem, &sound].into_iter().find(|p| !p.is_empty()).cloned().unwrap_or_default();
        status.state = if !o.on { "off" } else if pid.is_none() { "waiting" } else if wanted.is_none() { "idle" } else if filming { "recording" } else { "starting" };
        status.pending = game_now.ready.len();
        if status.live != game_now.live { status.live.clone_from(&game_now.live); }
        let mut previous = shared.status.lock().unwrap();
        if *previous != status {
            previous.clone_from(&status);
            drop(previous);
            let _ = handle.emit("clips", ());
        }
        if quit {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_frame_capture_skips_padding_but_preserves_the_download_fallback() {
        let filter = |size, direct| camera("hwnd=1", size, (1920, 1080), 30, "scale_aspect", direct);
        let gpu = filter((2560, 1440), true);
        assert!(!gpu.contains("hwdownload"));
        assert_eq!(filter((2560, 1440), false), format!("{gpu},hwdownload,format=bgra"));
        for direct in [true, false] {
            let narrow = filter((1280, 960), direct);
            assert!(narrow.contains("width=1440:height=1080"));
            assert!(narrow.ends_with("hwdownload,format=bgra,pad=1920:1080:(ow-iw)/2:(oh-ih)/2"));
        }
    }

    /// Films a window of ffplay (a flash and a beep every second), as it does CS2, and FFmpeg dies halfway: OUT=<folder> cargo test --release real_clip -- --ignored --nocapture
    #[test]
    #[ignore]
    fn real_clip() {
        let ff = Settings::default().ffmpeg_path().unwrap();
        let source = "color=black:s=640x480:r=60[b];color=white:s=640x480:r=60[w];[b][w]overlay=enable='lt(mod(t,1),0.1)'[out0];sine=f=1000:r=48000,volume='if(lt(mod(t,1),0.1),1,0)':eval=frame,asetnsamples=480[out1]";
        let mut window = command(&crate::tools::program("ffmpeg", "ffplay.exe").unwrap()).args(["-loglevel", "error", "-volume", "12", "-f", "lavfi", "-i", source]).spawn().unwrap();
        let w = (0..50).find_map(|_| { std::thread::sleep(Duration::from_millis(200)); win::windows().into_iter().find(|w| w.pid == window.id()) }).expect("no window");
        let film = || Film { height: 1080, fps: 60, mbps: 20, fit: "scale", sound: Some(Source::Program(w.pid)), keep: 30.0, disk: None, only_disk: false };
        let way = pick_encoder(&ff, &["h264_amf", "h264_nvenc", "hevc_amf"]);
        let mut r = Recorder::start(&ff, film(), way, w.window, false).unwrap();
        std::thread::sleep(Duration::from_secs(7));
        let _ = r.child.kill();
        let earlier: Vec<_> = r.ring.lock().unwrap().iter().skip(3).cloned().collect();
        let r = Recorder::start(&ff, film(), way, w.window, false).unwrap();
        std::thread::sleep(Duration::from_secs(8));
        let problem = r.problem.lock().unwrap().clone();
        let (mut pieces, after) = (between(earlier.iter(), 0.0, clock()), r.take(0.0, clock()));
        assert!(pieces.len() > 2 && after.len() > 4 && pieces.keys().max() < after.keys().min());
        pieces.extend(after);
        drop(r);
        let _ = window.kill();
        let made = write(&Clip { label: "4K".into(), map: "Test".into(), when: Local::now(), pieces }, &ff, &PathBuf::from(std::env::var("OUT").unwrap()), (way.0 == "hevc_amf").then_some(30));
        eprintln!("{way:?} {problem:?} {made:?}");
        assert!(problem.is_empty() && made.is_ok());
    }

    fn film(a: f64, b: f64) -> Pieces {
        let piece = |n: u64| Arc::new(Piece { n, at: n as f64, data: Data::Ram(vec![]) });
        (0..200).map(piece).filter(|p| p.at + 1.0 > a && p.at < b).map(|p| (p.n, p)).collect()
    }

    #[test]
    fn a_round_keeps_what_surrounds_its_kills() {
        let o = Options { before: 4.0, after: 2.0, ..Default::default() };
        let mut r = Round { kills: vec![(20.0, false), (27.0, false), (60.0, true)], ..Default::default() };
        r.hold(23.0, &o, false, &film);
        assert_eq!(r.taken, 0); // still being filmed
        r.hold(70.0, &o, false, &film);
        let kept: Vec<u64> = r.pieces.keys().copied().collect();
        assert_eq!(kept, (16..29).chain(56..62).collect::<Vec<_>>()); // the first two in one go, then a cut
        assert_eq!(r.end(&o.auto, "").unwrap().label, "3K");
        let one = |auto: &str| Round { kills: vec![(5.0, true)], pieces: film(1.0, 7.0), taken: 1 }.end(&[auto.to_string()], "").map(|c| c.label);
        assert_eq!((one("3K"), one("FACA")), (None, Some("FACA".into())));
    }

    #[test]
    fn a_match_turns_kills_into_clips() {
        let o = Options { auto: vec!["2K".into()], ..Default::default() };
        let mut m = Match::default();
        let say = |round: &str, phase: &str, kills: i64| Live { map: "de_dust2".into(), mode: "competitive".into(), round: round.into(), phase: phase.into(), side: "CT".into(), kills, ..Default::default() };
        assert!(m.hear(1.0, say("live", "live", 7), &o, &film)); // the app opened with the match going: no 7 kills at once
        m.over = false;
        for (at, round, phase, kills) in [(20.0, "live", "live", 8), (30.0, "over", "live", 9), (40.0, "freezetime", "live", 9), (60.0, "live", "live", 10), (70.0, "freezetime", "live", 10)] {
            assert!(!m.hear(at, say(round, phase, kills), &o, &film));
        }
        assert_eq!(m.ready.iter().map(|c| (c.label.as_str(), c.map.as_str())).collect::<Vec<_>>(), [("2K", "Dust2")]);
        assert!(!m.over);
        m.hear(90.0, say("over", "live", 12), &o, &film); // the last round: no freezetime after it
        m.hear(91.0, say("over", "gameover", 12), &o, &film);
        assert!(m.over && m.ready.len() == 2);
    }

    #[test]
    fn clips_follow_the_folder() {
        // next to the code: where the project is on another disk than TEMP, the copy is tested too
        let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap());
        let name = "2026-12-16_19-24-40_Dust2_3K";
        for (f, text) in [(format!("{name}.mp4"), "one"), (format!("{name} (2).mp4"), "two"), ("notes.txt".into(), "mine")] {
            fs::write(a.path().join(f), text).unwrap();
        }
        fs::write(b.path().join(format!("{name}.mp4")), "already here").unwrap();
        let (to, mut bad) = (b.path().join("new"), crate::folders::Transfer::default());
        fs::create_dir(&to).unwrap();
        let mut go = |from: &Path, to: &Path| relocate(saved(from).into_iter().map(|c| c.path).collect(), to, &mut bad);
        assert_eq!((go(a.path(), &to), go(&to, b.path()), bad.problems.len()), (2, 2, 0));
        let mut texts: Vec<String> = saved(b.path()).iter().map(|c| fs::read_to_string(&c.path).unwrap()).collect();
        texts.sort();
        assert_eq!(texts, ["already here", "one", "two"]); // none replaced, and all still clips
        assert!(a.path().join("notes.txt").exists() && saved(a.path()).is_empty());
        assert!(!bad.take(&a.path().join("none.mp4"), &to.join("x.mp4")));
    }

    /// Requires AMF and D3D11. Fail if the fallback silently kept HEVC.
    #[test]
    #[ignore]
    fn real_amf_conversion() {
        let ff = Settings::default().ffmpeg_path().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let ts = dir.path().join("input.ts");
        let args = args!["-v", "error", "-f", "lavfi", "-i", "testsrc2=s=1920x1080:r=60:d=3",
            "-f", "lavfi", "-i", "sine=d=3", "-c:v", "hevc_amf", "-g", 60, "-bf", 0,
            "-c:a", "aac", "-f", "mpegts", ts.display()];
        assert!(post::run(&ff, &args, &AtomicBool::new(false)).unwrap().0);
        let piece = Piece { n: 0, at: 0.0, data: Data::Ram(fs::read(ts).unwrap()) };
        let clip = Clip { label: "test".into(), map: "Mirage".into(), when: Local::now(), pieces: [(0, Arc::new(piece))].into() };
        let out = write(&clip, &ff, dir.path(), Some(20)).unwrap();
        let (seconds, audio) = post::probe(&ff, &out).unwrap();
        assert!(audio && (seconds - 3.0).abs() < 0.1);
        let decode = command(&ff).args(args!["-v", "error", "-xerror", "-c:v", "h264", "-i", out.display(), "-f", "null", "-"]).output().unwrap();
        assert!(decode.status.success(), "{}", String::from_utf8_lossy(&decode.stderr));
    }

    /// FFmpeg's own stream, cut and joined again, loses nothing.
    #[test]
    fn cuts_and_joins() {
        let Ok(ffmpeg) = Settings::default().ffmpeg_path() else { return };
        let dir = tempfile::tempdir().unwrap();
        let ts = dir.path().join("a.ts");
        let a = args!["-loglevel", "error", "-f", "lavfi", "-i", "testsrc=s=320x240:r=30:d=8", "-f", "lavfi", "-i", "sine=d=8", "-c:v", "libx264", "-g", 30, "-keyint_min", 30, "-sc_threshold", 0, "-bf", 0,
            "-c:a", "aac", "-f", "mpegts", "-muxdelay", 0, "-muxpreload", 0, "-mpegts_flags", "+pat_pmt_at_frames", ts.display()];
        assert!(post::run(&ffmpeg, &a, &AtomicBool::new(false)).unwrap().0);
        let (mut cutter, mut pieces) = (Cutter::default(), Pieces::new());
        let stream = fs::read(&ts).unwrap();
        for p in stream.chunks(188) {
            if let Some((at, bytes)) = cutter.feed(p) {
                let n = pieces.len() as u64;
                assert!((at - n as f64).abs() < 0.05, "{at}");
                pieces.insert(n, Arc::new(Piece { n, at, data: Data::Ram(bytes) }));
            }
        }
        for size in [1, 187, 188, 4096, 65536] {
            let cut = Mutex::new(Cutter::default());
            let mut i = 0;
            // Force short reads even when the caller has room for a whole batch.
            struct Short<'a>(&'a [u8], usize);
            impl Read for Short<'_> {
                fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
                    let n = b.len().min(self.1);
                    self.0.read(&mut b[..n])
                }
            }
            read_pieces(Short(&stream, size), &cut, |at, bytes| {
                let p = &pieces[&i];
                assert_eq!(at, p.at);
                assert!(matches!(&p.data, Data::Ram(expected) if *expected == bytes));
                i += 1;
            });
            assert_eq!(i as usize, pieces.len());
            assert_eq!(cut.lock().unwrap().current, cutter.current);
        }
        assert_eq!(pieces.len(), 7); // the last second never ended
        pieces.retain(|n, _| ![3, 4].contains(n));
        let clip = Clip { label: "3K".into(), map: "Dust2".into(), when: Local::now(), pieces };
        let out = write(&clip, &ffmpeg, dir.path(), None).unwrap();
        let seconds = post::probe(&ffmpeg, &out).unwrap().0;
        assert!((seconds - 5.0).abs() < 0.15, "{seconds}");
        let s = Settings { clips: Options { dir: dir.path().to_string_lossy().into(), ..Default::default() }, ..Default::default() };
        assert_eq!(list(&s).iter().map(|c| (c.map.as_str(), c.label.as_str())).collect::<Vec<_>>(), [("Dust2", "3K")]);
    }
}

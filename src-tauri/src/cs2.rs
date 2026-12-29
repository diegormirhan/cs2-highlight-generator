//! CS2 control (launch + netcon console) and recording through HLAE, on a hidden desktop.
//!
//! Verified on CS2 1.42.0.1 (build 2000952) + HLAE 2.193.2:
//! - seeking before "Host activate: Playing Demo" crashes CS2;
//! - `spec_player <slot+1>` is confirmed by "TrueView active for slot N"; mirv_cmd addAtTick takes demo ticks;
//! - cs2_video.txt wins over -windowed: with fullscreen 1 the game minimizes itself when it loses the focus. So it runs
//!   on a copy of the user's configuration (USRLOCALCSGO), borderless; the real one is never written.
use crate::config::{app_dir, err, skins_dll, write_atomic, Res, Settings};
use crate::effects::Big;
use crate::plan::{Job, Kind};
use crate::post::{args, command, encoder_args, cancelled};
use crate::{steam, win};
use regex::Regex;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

// Only a tick reached during playback counts. Echoed commands and old ticks do not.
fn clip_tick(line: &str, previous: i32, stop: i32) -> Option<i32> {
    line.trim().strip_prefix("HL_CLIP_TICK ")?.parse().ok().filter(|&t| t > previous && t < stop)
}

/// Set for recording and put back on close: CS2 may sync some of them to the Steam Cloud.
const CVARS: &[(&str, &str)] = &[
    ("engine_no_focus_sleep", "0"),
    ("r_show_build_info", "0"),
    ("cl_trueview_show_status", "0"),
    ("demo_ui_mode", "0"), // no playback bar in the next demos
    ("spec_show_xray", "0"), // players outlined through walls look like a wallhack
    ("snd_mute_losefocus", "1"), // silent on the speakers; HLAE still records the game's sound
];
/// Skies that come with CS2, for any map.
const SKIES: [(&str, &str); 4] = [("sunset", "sky_cbble_sunset"), ("storm", "sky_overcast_01"), ("night", "sky_rain_night_01"), ("blue", "sky_de_vertigo")];
/// Far things out of focus, in units of the game; the gun, which is near, stays sharp. The pictures of the thumbnails stay sharp, so it is on only while a clip records.
const FOCUS: [&str; 5] = ["r_dof_override_near_blurry -100", "r_dof_override_near_crisp 0", "r_dof_override_far_crisp 400", "r_dof_override_far_blurry 1200", "r_dof_override 1"];
/// My kills stay in the kill feed until the round is over: this many times longer than the game keeps them.
const FEED: &str = "mirv_deathmsg lifetimeMod 100";
/// Motion blur: CS2 gives this many frames for each one of the clip, and the last `SHUTTER` of them are mixed.
const BLUR: u32 = 8;
const SHUTTER: u32 = 3;

fn blur_filter() -> String {
    // The old tmix + framestep kept outputs 0, 8, 16, ... . Only inputs
    // 0, 6, 7, 8, 14, 15, 16, ... contribute to those exact same pictures.
    // Keep the original timestamps, including the last partial group.
    let offset = SHUTTER - 1;
    format!("select='lt(mod(n+{offset},{BLUR}),{SHUTTER})',tmix=frames={SHUTTER},select='not(mod(n,{SHUTTER}))',fps=source_fps/{BLUR}:eof_action=pass")
}

const CLEAN_HUD: &[(&str, &str)] = &[("cl_draw_only_deathnotices", "1")];
/// The whole HUD without what only a spectator sees: key hints, full radar.
const FULL_HUD: &[(&str, &str)] = &[
    ("cl_draw_only_deathnotices", "0"),
    ("cl_spec_show_bindings", "0"),
    ("cl_radar_show_all_players_when_spectating", "0"),
    ("cl_radar_square_when_spectating", "0"), // round, as when playing
    ("cl_radar_square_always", "0"),
];

/// The console says it when a demo is on the screen.
const PLAYING: &str = "Host activate: Playing Demo";

// The recorder can finish without the following echo reaching netcon. Only
// accept its own end marker when it covers the requested span (two ticks of rounding).
fn clip_done(line: &str, ticks: i32, matte: bool) -> bool {
    if line.trim() == "HL_CLIP_DONE" { return true }
    let Some(movie) = line.strip_prefix("Finishing movie: movie/").filter(|m| m.contains("/advancedfx-")) else { return false };
    movie.rsplit_once(" == ").and_then(|(_, s)| s.strip_suffix(" seconds]"))
        .and_then(|s| s.parse::<f64>().ok())
        // CS2 counts the screen and the viewmodel matte together in its frame total.
        .is_some_and(|s| {
            let elapsed = s * crate::demo::TICKRATE as f64;
            let matches = |t: f64| (t - ticks as f64).abs() <= 2.0;
            s > 0.0 && (matches(elapsed) || (matte && matches(elapsed / 2.0)))
        })
}

fn steam_not_ready() -> &'static str {
    tr!("Steam is not signed in. Sign in to your account in Steam and try again.", "A Steam não está conectada. Entre na sua conta na Steam e tente de novo.")
}

/// The commands of the free camera of `job`: now, and each at its tick. An opener hands over to my first person at
/// `arrive`. The new cameras look at me from outside, which my first person would leave out of the picture; not with the
/// player's HUD (`pov`), which stays locked on the first person.
fn camera(job: &Job, first: i32, arrive: i32, pov: bool) -> (Vec<String>, Vec<(i32, String)>) {
    let opens = job.kind != Kind::Replay;
    let outside = !pov && job.cine != Some(Big::Path);
    let mut now: Vec<String> = ["mirv_campath enabled 1", "r_drawviewmodel 0", "cl_drawhud 0"].map(String::from).into();
    if outside { now.insert(0, "spec_mode 4".into()) }
    let mut later = vec![];
    if opens {
        // A continuous take starts in first person, sometimes a minute before the flight.
        if first > job.start {
            // the HUD fades: a moment before, over my own view
            later.extend(now.drain(..).map(|cmd| (if cmd == "cl_drawhud 0" { (first - 8).max(job.start) } else { first }, cmd)));
        }
        // back a little before it arrives, or it ends inside my head
        if outside { later.extend(["spec_mode 1".into(), format!("spec_player {}", job.slot + 1)].map(|c| (arrive - 8, c))) }
        later.extend(["mirv_campath enabled 0", "r_drawviewmodel 1", "cl_drawhud 1"].map(|c| (arrive, c.into())));
    }
    (now, later)
}

pub type Say<'a> = &'a (dyn Fn(&str) + Sync);

/// `demo` for `playdemo`: relative to game/csgo when possible, which avoids quoting a path with spaces.
fn address(cs2: &Path, demo: &Path) -> String {
    demo.strip_prefix(cs2.join("game").join("csgo")).unwrap_or(demo).to_string_lossy().replace('\\', "/")
}

fn log_file(path: &Path) -> Res<fs::File> {
    fs::File::options().create(true).append(true).open(path).map_err(err)
}

fn sleep(s: f64) {
    std::thread::sleep(Duration::from_secs_f64(s));
}

/// Opens Steam if needed and waits for the login: without it CS2 stops at "ConnectToGlobalUser failed".
fn ensure_steam(say: Say, cancel: &AtomicBool) -> Res<()> {
    // ActiveUser keeps its last value after Steam closes; the pid tells whether it belongs to the running one.
    let ready = || win::pids("steam.exe").contains(&steam::active_pid()) && steam::active_user() != 0;
    if ready() {
        return Ok(());
    }
    if !win::is_running("steam.exe") {
        say(tr!("Opening Steam…", "Abrindo a Steam…"));
        command(&steam::find_steam()?.join("steam.exe")).arg("-silent").spawn().map_err(err)?;
    }
    let t = Instant::now();
    let mut asked = false;
    while !ready() {
        if cancel.load(Relaxed) {
            return Err(cancelled().into());
        }
        if !asked && t.elapsed().as_secs() > 25 {
            asked = true;
            say(tr!("Sign in to your account in the Steam window", "Entre na sua conta na janela da Steam"));
        }
        if t.elapsed().as_secs() > 300 {
            return Err(steam_not_ready().into());
        }
        sleep(0.5);
    }
    sleep(5.0); // the login is announced a little before games can use it
    Ok(())
}

/// cs2_video.txt for recording: `w`x`h`, borderless, never minimized, with the best graphics: nobody plays on it,
/// and people play on low.
fn borderless(video: &str, w: u32, h: u32) -> String {
    let keys = [
        ("fullscreen", 0),
        ("coop_fullscreen", 0),
        ("nowindowborder", 1),
        ("fullscreen_min_on_focus_loss", 0),
        ("defaultres", w),
        ("defaultresheight", h),
        ("shaderquality", 1),
        ("r_texturefilteringquality", 5), // anisotropic 16x
        ("msaa_samples", 8),
        ("r_csgo_cmaa_enable", 0),
        ("videocfg_shadow_quality", 3),
        ("videocfg_dynamic_shadows", 1),
        ("videocfg_texture_detail", 2),
        ("videocfg_particle_detail", 3),
        ("videocfg_ao_detail", 3),
        ("videocfg_hdr_detail", 3),
        ("videocfg_fsr_detail", 0), // no upscaling
    ];
    keys.into_iter().fold(video.to_string(), |text, (k, v)| {
        let re = Regex::new(&format!(r#"("setting\.{k}"\s+)"[^"]*""#)).unwrap();
        re.replace_all(&text, format!("${{1}}\"{v}\"")).into_owned()
    })
}

// Read before the game starts: Steam may replace the recording copy at launch.
fn setting_commands(text: &str) -> Vec<String> {
    let setting = Regex::new(r#"(?m)^\s*"([a-z][a-z0-9_]*)"\s+"(-?[0-9]+(?:\.[0-9]+)?|true|false)"\s*$"#).unwrap();
    // The volume stays at zero between the clips (`Session::volume`).
    setting.captures_iter(text).filter(|c| &c[1] != "volume").map(|c| format!("{} {}", &c[1], &c[2])).collect()
}

/// The person's own settings of CS2, on this PC and in the folder Steam sends to its cloud. The hidden CS2 reads a copy,
/// but writes to that cloud folder, and the game of the person takes them from there: once it put the ones CS2 comes with.
/// So they are kept before it opens and put back after it closes, or when the app opens again if it died in between.
struct Kept { user: PathBuf, copy: PathBuf }

/// The settings in the folder of an account (`userdata\<account>\730`), by their path inside it.
fn own_settings(user: &Path) -> Vec<PathBuf> {
    [r"local\cfg", "remote", r"remote\cfg"].iter().flat_map(|d| fs::read_dir(user.join(d)).into_iter().flatten().flatten().map(move |f| Path::new(d).join(f.file_name())))
        .filter(|p| {
            let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
            name.ends_with(".vcfg") || name.ends_with(".vcfg_lastclouded") || (name.ends_with(".txt") && name.starts_with("cs2_"))
        }).collect()
}

impl Kept {
    fn new(user: PathBuf, copy: PathBuf) -> Res<Self> {
        let _ = fs::remove_dir_all(&copy);
        for f in own_settings(&user) {
            let to = copy.join("files").join(&f);
            fs::create_dir_all(to.parent().unwrap()).map_err(err)?;
            fs::copy(user.join(&f), to).map_err(err)?;
        }
        fs::create_dir_all(&copy).map_err(err)?;
        fs::write(copy.join("account"), user.to_string_lossy().as_bytes()).map_err(err)?; // last: the copy is whole
        Ok(Self { user, copy })
    }

    /// Writes back what changed, all that it can, and takes out what the hidden CS2 left in the cloud folder where there was nothing.
    fn put_back(&self) -> Res<()> {
        let kept = self.copy.join("files");
        let mine = own_settings(&kept);
        let mut result = Ok(());
        for f in &mine {
            let to = self.user.join(f);
            let one = fs::read(kept.join(f)).map_err(err).and_then(|old| {
                if fs::read(&to).ok().as_ref() == Some(&old) { return Ok(()) }
                let mut done = write_atomic(&to, &old);
                for _ in 0..10 { // Steam may still have the file open
                    if done.is_ok() { break }
                    sleep(0.5);
                    done = write_atomic(&to, &old);
                }
                done
            });
            if one.is_err() { result = one }
        }
        for f in own_settings(&self.user).iter().filter(|f| f.starts_with("remote") && !mine.contains(f)) {
            if f.extension().is_some_and(|e| e == "vcfg") {
                if let Err(e) = fs::remove_file(self.user.join(f)) { result = Err(err(e)) }
            }
        }
        result
    }

    /// The copy goes away only when all of it is in its place.
    fn finish(&self) -> Res<()> {
        self.put_back()?;
        fs::remove_dir_all(&self.copy).map_err(err)
    }

    /// The person played after the app died: what is there now is theirs.
    fn played_since(&self) -> bool {
        let kept = self.copy.join("files");
        own_settings(&kept).iter().any(|f| f.starts_with("local") && fs::read(kept.join(f)).ok() != fs::read(self.user.join(f)).ok())
    }
}

impl Drop for Kept {
    fn drop(&mut self) {
        for _ in 0..30 {
            if !win::is_running("cs2.exe") {
                let _ = self.put_back();
                sleep(3.0); // Steam may write once more after the game closes
                if let Err(e) = self.finish() { crate::log(&format!("CS2 settings not put back: {e}")) }
                return;
            }
            sleep(0.5);
        }
        crate::log("CS2 is still open: its settings go back when the app opens again.");
    }
}

fn kept_dir() -> PathBuf { app_dir().join("cs2_settings") }

/// Puts back the settings of a recording that the app did not live to finish.
pub fn recover_settings() -> Res<()> {
    let copy = kept_dir();
    let Ok(user) = fs::read_to_string(copy.join("account")) else { return Ok(()) };
    if win::is_running("cs2.exe") { return Ok(()) }
    let kept = std::mem::ManuallyDrop::new(Kept { user: user.into(), copy }); // only this once, not again on drop
    if kept.played_since() {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let old = app_dir().join(format!("cs2_settings_{now}"));
        fs::rename(&kept.copy, &old).map_err(err)?;
        crate::log(&format!("CS2 was played after a recording that did not finish: its settings stay as they are. The ones from before are in {}", old.display()));
        return Ok(());
    }
    kept.finish()
}

/// Fresh copy of the user's CS2 configuration (crosshair, viewmodel…) with a borderless window. Returns its folder.
fn recording_config(w: u32, h: u32) -> Res<PathBuf> {
    let root = app_dir().join("cs2_config");
    let cfg = root.join("cfg");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&cfg).map_err(err)?;
    let account = steam::active_user().to_string();
    let user = [steam::find_steam()?, "userdata".into(), account.into(), "730".into(), "local".into(), "cfg".into()];
    for entry in fs::read_dir(user.iter().collect::<PathBuf>()).map_err(err)? {
        let f = entry.map_err(err)?.path();
        let name = f.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if name.ends_with(".vcfg") || name.ends_with(".vcfg_lastclouded") {
            fs::copy(&f, cfg.join(&name)).map_err(err)?;
        } else if name == "cs2_video.txt" {
            fs::write(cfg.join(&name), borderless(&fs::read_to_string(&f).map_err(err)?, w, h)).map_err(err)?;
        }
    }
    Ok(root)
}

/// HLAE finds FFmpeg through <hlae>/ffmpeg/ffmpeg.ini.
fn ensure_hlae_ffmpeg(hlae: &Path, ffmpeg: &Path) -> Res<()> {
    let ini = hlae.join("ffmpeg").join("ffmpeg.ini");
    let want = format!("[Ffmpeg]\r\nPath={}\r\n", ffmpeg.display());
    if fs::read_to_string(&ini).ok().as_deref() != Some(&want) {
        fs::create_dir_all(ini.parent().unwrap()).map_err(err)?;
        fs::write(&ini, want).map_err(err)?;
    }
    Ok(())
}

/// TCP console opened by -netconport. All console output is also written to a log file.
struct Netcon {
    sock: TcpStream,
    lines: Arc<Mutex<Vec<String>>>,
    closed: Arc<AtomicBool>, // CS2 closed the console (game exited)
    log: Arc<Mutex<fs::File>>,
    cancel: Arc<AtomicBool>,
}

impl Netcon {
    fn connect(port: u16, log: &Path, timeout: u64, cancel: Arc<AtomicBool>) -> Res<Self> {
        let t = Instant::now();
        let sock = loop {
            if let Ok(s) = TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_secs(2)) {
                break s;
            }
            if cancel.load(Relaxed) {
                return Err(cancelled().into());
            }
            if t.elapsed().as_secs() > timeout {
                return Err(t!("CS2 did not answer in {timeout} seconds.", "O CS2 não respondeu em {timeout} segundos."));
            }
            sleep(0.5);
        };
        let me = Self { sock, lines: Default::default(), closed: Default::default(), log: Arc::new(Mutex::new(log_file(log)?)), cancel };
        let mut rd = me.sock.try_clone().map_err(err)?;
        let (lines, closed, log) = (me.lines.clone(), me.closed.clone(), me.log.clone());
        std::thread::spawn(move || {
            let (mut buf, mut chunk) = (Vec::new(), [0u8; 65536]);
            while let Ok(n @ 1..) = rd.read(&mut chunk) {
                buf.extend_from_slice(&chunk[..n]);
                while let Some(i) = buf.iter().position(|b| *b == b'\n') {
                    let line: Vec<u8> = buf.drain(..=i).collect();
                    let line = String::from_utf8_lossy(&line).trim_end().to_string();
                    let _ = writeln!(log.lock().unwrap(), "{line}");
                    lines.lock().unwrap().push(line);
                }
            }
            closed.store(true, Relaxed);
        });
        Ok(me)
    }

    /// A closed game is reported by wait_for, not here.
    fn send(&self, cmd: &str) {
        let _ = writeln!(self.log.lock().unwrap(), ">>> {cmd}");
        let _ = (&self.sock).write_all(format!("{cmd}\n").as_bytes());
    }

    fn mark(&self) -> usize {
        self.lines.lock().unwrap().len()
    }

    /// Last line from index `since` on that matches.
    fn last(&self, since: usize, hit: impl Fn(&str) -> bool) -> Option<String> {
        self.lines.lock().unwrap()[since..].iter().rev().find(|l| hit(l)).cloned()
    }

    fn wait_line(&self, timeout: f64, since: usize, hit: impl Fn(&str) -> bool) -> Res<bool> {
        self.wait_progress(timeout, since, hit, |_| false)
    }

    fn wait_progress(&self, timeout: f64, mut since: usize, hit: impl Fn(&str) -> bool, mut advanced: impl FnMut(&str) -> bool) -> Res<bool> {
        let mut t = Instant::now();
        let mut checked = 0;
        loop {
            if self.cancel.load(Relaxed) {
                return Err(cancelled().into());
            }
            let end = self.mark();
            if end > since {
                let lines = self.lines.lock().unwrap()[since..end].to_vec();
                since = end;
                for line in lines {
                    if hit(&line) { return Ok(true) }
                    if advanced(&line) { t = Instant::now() }
                }
            }
            if self.last(checked, |l| l.contains("ConnectToGlobalUser failed")).is_some() {
                return Err(steam_not_ready().into());
            }
            checked = end;
            if self.closed.load(Relaxed) {
                return Err(tr!("CS2 closed by itself while recording. Make it again: the finished clips are used.", "O CS2 fechou sozinho durante a gravação. Gere de novo: os clipes prontos são aproveitados.").into());
            }
            if t.elapsed().as_secs_f64() > timeout {
                return Ok(false);
            }
            sleep(0.1);
        }
    }

    fn wait_for(&self, text: &str, timeout: f64, since: usize) -> Res<bool> {
        self.wait_line(timeout, since, |l| l.contains(text))
    }

    /// Current value of a cvar (the console answers "name = value").
    fn get(&self, cvar: &str) -> Res<Option<String>> {
        let (mark, key) = (self.mark(), format!("{cvar} = "));
        self.send(cvar);
        self.wait_for(&key, 3.0, mark)?;
        Ok(self.last(mark, |l| l.contains(&key)).and_then(|l| Some(l.split_once(" = ")?.1.trim().to_string())))
    }
}

impl Drop for Netcon {
    fn drop(&mut self) {
        let _ = self.sock.shutdown(std::net::Shutdown::Both);
    }
}

/// One CS2 instance, playing one demo at a time; records many jobs in sequence.
pub struct Session<'a> {
    con: Netcon,
    _game: win::Contained, // after `con`: ends CS2 if it is still running
    _kept: Kept, // dropped last, with CS2 closed
    ffmpeg: PathBuf,
    fps: u32,
    blur: bool,
    focus: bool,
    volume: String, // zero between clips: snd_mute_losefocus lets a bang through when a recording ends
    restore: Vec<(String, String)>,
    mine: Vec<String>, // the settings of the person, for the picture to be theirs and for CS2 to save no others
    pov_hud: bool,
    pov_on: bool,
    dirty: bool, // the last clip went past the end of its round: the result may still be on the screen
    say: Say<'a>,
}

impl<'a> Session<'a> {
    /// Opens CS2 on `demo`, on a hidden desktop.
    pub fn open(
        s: &Settings, encoder: &str, demo: &Path, log: &Path, cancel: &Arc<AtomicBool>, say: Say<'a>,
    ) -> Res<Self> {
        if win::is_running("cs2.exe") {
            return Err(tr!("CS2 is already open. Close the game and try again.", "O CS2 já está aberto. Feche o jogo e tente de novo.").into());
        }
        ensure_steam(say, cancel)?;
        match Self::start(s, encoder, demo, log, cancel, say) {
            Err(e) if e == steam_not_ready() => {
                say(tr!("Steam is still signing in. I will try again in 15 seconds…", "A Steam ainda está entrando. Vou tentar de novo em 15 segundos…"));
                sleep(15.0);
                Self::start(s, encoder, demo, log, cancel, say)
            }
            r => r,
        }
    }

    fn start(
        s: &Settings, encoder: &str, demo: &Path, log: &Path, cancel: &Arc<AtomicBool>, say: Say<'a>,
    ) -> Res<Self> {
        let cs2 = steam::find_cs2(&s.cs2_dir)?;
        let (hlae, ffmpeg) = (s.hlae()?, s.ffmpeg_path()?);
        ensure_hlae_ffmpeg(&hlae, &ffmpeg)?;
        let (w, h) = s.record_size();
        let config = recording_config(w, h)?;
        let mine = setting_commands(&fs::read_to_string(config.join("cfg/cs2_user_convars_0_slot0.vcfg")).map_err(err)?);
        let dem = address(&cs2, demo);
        let game = args![
            "-steam", "-insecure", "-windowed", "-noborder", "-w", w, "-h", h, "-novid", "-netconport", s.netcon_port,
            "+playdemo", dem
        ];
        let game = game.iter().map(|a| win::quote(a)).collect::<Vec<_>>().join(" ");
        // HLAE's custom loader injects AfxHookSource2; -insecure is always set, so VAC is never involved.
        let cmd = args![
            hlae.join("HLAE.exe").display(), "-customLoader", "-noGui", "-autoStart",
            "-hookDllPath", hlae.join("x64").join("AfxHookSource2.dll").display(),
            "-programPath", cs2.join(r"game\bin\win64\cs2.exe").display(), "-cmdLine", game
        ];
        say(tr!("Opening CS2, hidden…", "Abrindo o CS2 escondido…"));
        if win::is_running("cs2.exe") { // since `open` looked: Steam may have taken minutes
            return Err(tr!("CS2 is already open. Close the game and try again.", "O CS2 já está aberto. Feche o jogo e tente de novo.").into());
        }
        recover_settings()?; // or the copy of now would take the place of the good one
        let _kept = Kept::new(steam::find_steam()?.join("userdata").join(steam::active_user().to_string()).join("730"), kept_dir())?;
        let _game = win::Contained::launch(&cmd, &hlae, &[("USRLOCALCSGO", &config)])?;
        let con = Netcon::connect(s.netcon_port, log, s.load_timeout, cancel.clone())?;

        let dll = skins_dll();
        if let Some(d) = &dll {
            // before the demo, as DemoTools2 asks; the game answers once it finishes starting up
            con.send(&format!("mirv_loadlibrary \"{}\"", d.display()));
        }
        say(tr!("Loading the match in CS2…", "Carregando a partida no CS2…"));
        // +playdemo waits for the main menu; if it hasn't even started after 90 s, ask again through the console
        // (never twice: a second load mid-way would break the seeks).
        let mut mark = 0;
        if !con.wait_for(PLAYING, 90.0, 0)? && !con.wait_for("Executing deferred playdemo", 0.1, 0)? {
            mark = con.mark(); // only a load started by this request counts
            con.send(&format!("playdemo \"{dem}\""));
        }
        loaded(&con, s, mark)?;
        let skins = dll.is_some() && con.wait_for("LoadLibraryA OK", 5.0, 0)?;
        if dll.is_some() && !skins {
            say(tr!("Warning: DemoTools2 did not load. The clips will have the skins of the demo.", "Aviso: o DemoTools2 não carregou. Os clipes saem com as skins da demo."));
        }
        let pov_hud = skins && !s.clean_hud;
        let mut me = Self { con, _game, _kept, ffmpeg, fps: s.fps, blur: s.blurred(), focus: s.focus, volume: "1".into(), restore: vec![], mine, pov_hud, pov_on: false, dirty: false, say };
        me.dress(s)?;
        if let Some(old) = me.con.get("volume")? {
            me.volume = old.clone();
            me.restore.push(("volume".into(), old));
        }
        me.con.send("volume 0");
        if s.feed { me.con.send(FEED) }
        // "hlblur" is for the clips; the pictures, taken with "hl", stay sharp.
        let codec = encoder_args(encoder, &s.bitrate, true).join(" ");
        let output = "-video_track_timescale 90000 {QUOTE}{AFX_STREAM_PATH}/video.mp4{QUOTE}";
        for name in ["hl", "hlblur"] {
            me.con.send(&format!("mirv_streams settings remove {name}"));
            // Keep each console command short enough for CS2.
            if name == "hlblur" {
                me.con.send(&format!("mirv_streams settings add ffmpeg {name} \"-vf {}\"", blur_filter()));
                me.con.send(&format!("mirv_streams settings edit {name} options+ \" {codec} {output}\""));
            } else {
                me.con.send(&format!("mirv_streams settings add ffmpeg {name} \"{codec} {output}\""));
            }
        }
        me.con.send("mirv_streams record screen enabled 1");
        me.con.send("mirv_streams record screen settings hl");
        Ok(me)
    }

    /// `demo` in the CS2 the match before left open (`idle`), or in a new one.
    pub fn next(
        idle: Option<Self>, s: &Settings, encoder: &str, demo: &Path, log: &Path, cancel: &Arc<AtomicBool>, say: Say<'a>,
    ) -> Res<Self> {
        if let Some(mut open) = idle {
            match open.play(s, demo, log) {
                Ok(()) => return Ok(open),
                Err(e) if e == cancelled() => return Err(e),
                Err(e) => say(&t!("CS2 did not change to the next match, so it will be opened again. {e}", "O CS2 não trocou de partida, então vai ser aberto de novo. {e}")),
            }
        }
        Self::open(s, encoder, demo, log, cancel, say)
    }

    /// Changes to `demo` without closing CS2.
    fn play(&mut self, s: &Settings, demo: &Path, log: &Path) -> Res<()> {
        (self.say)(tr!("Loading the match in CS2…", "Carregando a partida no CS2…"));
        *self.con.log.lock().unwrap() = log_file(log)?;
        if std::mem::replace(&mut self.pov_on, false) {
            self.con.send("dt2_pov 0");
            sleep(3.0);
        }
        self.con.send("mirv_cmd clear"); // ticks of the other demo
        let mark = self.con.mark();
        self.con.send(&format!("playdemo \"{}\"", address(&steam::find_cs2(&s.cs2_dir)?, demo)));
        loaded(&self.con, s, mark)?;
        self.con.send("volume 0"); // loading another map can restore the game volume
        self.dirty = false;
        self.dress(s)
    }

    /// Leaves a demo that has just loaded paused and ready to record.
    fn dress(&mut self, s: &Settings) -> Res<()> {
        sleep(5.0);
        self.con.send("demo_pause");
        if self.restore.is_empty() {
            self.con.send("demoui"); // toggle: hides the playback bar of the first demo; in the next ones it would show it
        }
        for cmd in &self.mine { self.con.send(cmd); }
        for (k, v) in CVARS.iter().chain(if s.clean_hud { CLEAN_HUD } else { FULL_HUD }) {
            if !self.restore.iter().any(|r| r.0 == *k) {
                if let Some(old) = self.con.get(k)? { self.restore.push((k.to_string(), old)) }
            }
            self.con.send(&format!("{k} {v}"));
        }
        if let Some((_, sky)) = SKIES.iter().find(|k| k.0 == s.sky) {
            self.con.send(&format!("mirv_sky material \"materials/skybox/{sky}.vmat_c\""));
        }
        Ok(())
    }

    fn seek(&mut self, tick: i32, slot: i32) -> Res<()> {
        if self.pov_on {
            // it stays locked on the last clip's player
            let mark = self.con.mark();
            self.con.send("dt2_pov 0");
            self.pov_on = false;
            self.settle(mark)?; // turning off the HUD starts its own seek
        }
        let mark = self.con.mark();
        self.con.send("demo_pause");
        self.con.send(&format!("demo_gototick {}", tick.max(0)));
        self.settle(mark)?; // seeking resets TrueView, choose the camera afterwards
        self.con.send(&format!("spec_player {}", slot + 1));
        let want = format!("TrueView active for slot {slot}");
        let t = Instant::now();
        // The *last* camera line counts; spec_player prints nothing if the camera is already right.
        // A demo from before the last update of CS2 plays without TrueView, and then nothing confirms the camera.
        let silent = self.con.last(0, |l| l.contains("TrueView is DISABLED") || l.starts_with("TrueView active")).is_some_and(|l| l.contains("DISABLED"));
        if silent {
            sleep(0.5);
        }
        while !silent && self.con.last(mark, |l| l.starts_with("TrueView active for slot ")).as_deref() != Some(&want) {
            if t.elapsed().as_secs() >= 3 {
                (self.say)(tr!("Warning: CS2 did not confirm the camera of this clip.", "Aviso: o CS2 não confirmou a câmera deste clipe."));
                break;
            }
            sleep(0.1);
        }
        if self.pov_hud {
            // the player's own HUD instead of the spectator one; locks on the current camera
            let mark = self.con.mark();
            self.con.send("dt2_pov 1");
            self.pov_on = true;
            if !self.con.wait_for("'s own HUD", 5.0, mark)? {
                (self.say)(tr!("Warning: the player's HUD did not turn on. This clip will have the spectator HUD.", "Aviso: a HUD do jogador não ligou. Este clipe sai com a HUD de espectador."));
            }
            sleep(1.0);
        }
        Ok(())
    }

    // A seek finishes before the camera is restored. Allow a few frames after the confirmation.
    fn settle(&self, mark: usize) -> Res<()> {
        if self.con.wait_for("Demo Skipping finished", 3.0, mark)? {
            sleep(0.25);
        } else if self.con.last(mark, |l| l.contains("Demo Skipping: skipping")).is_some() {
            self.con.wait_for("Demo Skipping finished", 30.0, mark)?;
            sleep(1.0);
        }
        Ok(())
    }

    /// What `slot` sees at `tick`, without the HUD, as two pictures: with the weapon and without it.
    pub fn scene(&mut self, tick: i32, slot: i32, look: &str, with: &Path, without: &Path) -> Res<()> {
        self.con.send("mirv_streams record startMovieWav 0");
        let hud = std::mem::replace(&mut self.pov_hud, false);
        let sought = self.seek(tick, slot);
        self.pov_hud = hud;
        sought?;
        let take = tempfile::tempdir().map_err(err)?;
        for c in ["cl_drawhud 0".into(), format!("mirv_streams record name \"{}\"", take.path().display()), format!("host_framerate {}", self.fps)] {
            self.con.send(&c);
        }
        sleep(0.5);
        for c in ["mirv_streams record start", "r_drawviewmodel 0", "mirv_streams record end"] {
            self.con.send(c);
            sleep(0.7);
        }
        for c in ["r_drawviewmodel 1", "host_framerate 0", "cl_drawhud 1"] {
            self.con.send(c);
        }
        let video = finalized(take.path(), 1, false).into_iter().find(|f| f.ends_with("video.mp4")).ok_or(tr!("CS2 did not give the picture.", "O CS2 não entregou a foto."))?;
        // On a busy PC the file can exist before FFmpeg has written its index.
        let mut probe = crate::post::probe(&self.ffmpeg, &video);
        for _ in 0..6 {
            if probe.is_ok() { break }
            sleep(0.5);
            probe = crate::post::probe(&self.ffmpeg, &video);
        }
        let seconds = probe?.0;
        crate::post::grab(&self.ffmpeg, &video, seconds - 0.05, look, without)?;
        crate::post::grab(&self.ffmpeg, &video, 0.0, look, with)?;
        Ok(())
    }

    /// `slot` seen from in front, a little to his right, at `tick`: the picture (`out[0]`) and the players alone, white
    /// on black (`out[1]`), for cutting him out. The camera stands still on a campath placed from his eyes.
    /// No particles: the matte would cut out the smoke of the shot as if it were him.
    pub fn portrait(&mut self, tick: i32, slot: i32, look: &str, out: &[PathBuf; 2]) -> Res<()> {
        self.con.send("mirv_streams record startMovieWav 0");
        let hud = std::mem::replace(&mut self.pov_hud, false);
        let sought = self.seek(tick, slot);
        self.pov_hud = hud;
        sought?;
        let mark = self.con.mark();
        for c in ["mirv_campath clear", "mirv_campath add", "mirv_campath print", "mirv_campath clear"] {
            self.con.send(c);
        }
        self.con.wait_for("Current gameTime:", 5.0, mark)?;
        let nums = |l: Option<String>| l.map(|l| Regex::new(r"-?\d+\.\d+").unwrap().find_iter(&l).filter_map(|m| m.as_str().parse::<f64>().ok()).collect::<Vec<_>>()).unwrap_or_default();
        let time = nums(self.con.last(mark, |l| l.contains("Current gameTime:"))).last().copied().ok_or(tr!("HLAE did not tell the time of the demo.", "O HLAE não disse o tempo da demo."))?;
        let view = nums(self.con.last(mark, |l| l.starts_with("Current ( x y z )")));
        let [x, y, z, _fov, _pitch, yaw, _] = view[..] else { return Err(tr!("HLAE did not tell where the player is.", "O HLAE não disse onde está o jogador.").into()) };
        let (s, c) = yaw.to_radians().sin_cos();
        let cam = [x + 74.0 * c + 28.0 * s, y + 74.0 * s - 28.0 * c, z - 16.0];
        let to = [x - cam[0], y - cam[1], z - 11.0 - cam[2]];
        let (pitch, yaw) = (-to[2].atan2(to[0].hypot(to[1])).to_degrees(), to[1].atan2(to[0]).to_degrees());
        let (hp, hy) = (pitch.to_radians() / 2.0, yaw.to_radians() / 2.0);
        let q = [hp.cos() * hy.cos(), -hp.sin() * hy.sin(), hp.sin() * hy.cos(), hp.cos() * hy.sin()];
        let take = tempfile::tempdir().map_err(err)?;
        let points: String = [-1.0, -0.5, 0.5, 1.0].iter().map(|d| format!(
            "<p t=\"{:.6}\" x=\"{:.3}\" y=\"{:.3}\" z=\"{:.3}\" fov=\"58\" rx=\"0\" ry=\"{pitch:.4}\" rz=\"{yaw:.4}\" qw=\"{:.7}\" qx=\"{:.7}\" qy=\"{:.7}\" qz=\"{:.7}\"/>\n",
            time + d, cam[0], cam[1], cam[2], q[0], q[1], q[2], q[3])).collect();
        let path = take.path().join("cam.xml");
        fs::write(&path, format!("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<campath positionInterp=\"linear\" rotationInterp=\"sLinear\" fovInterp=\"linear\">\n<points>\n{points}</points>\n</campath>\n")).map_err(err)?;
        let mark = self.con.mark();
        for c in [
            format!("mirv_campath load \"{}\"", path.display()), "demo_pause".into(), format!("demo_gototick {}", tick - 12), "spec_mode 4".into(),
            "cl_drawhud 0".into(), "r_drawparticles 0".into(), "mirv_streams add playersMatte hlme".into(), "mirv_streams edit hlme settings hl".into(), "mirv_streams edit hlme record 1".into(),
            "mirv_campath enabled 1".into(), format!("mirv_streams record name \"{}\"", take.path().display()), format!("host_framerate {}", self.fps), "mirv_cmd clear".into(),
            format!("mirv_cmd addAtTick {tick} mirv_streams record start"), format!("mirv_cmd addAtTick {} mirv_streams record end", tick + 4),
            format!("mirv_cmd addAtTick {} echo HL_PORTRAIT", tick + 4), format!("mirv_cmd addAtTick {} demo_pause", tick + 4),
        ] {
            self.con.send(&c);
        }
        self.settle(mark)?;
        self.con.send("demo_resume");
        let done = self.con.wait_line(40.0, mark, |l| l.trim() == "HL_PORTRAIT");
        for c in ["mirv_cmd clear", "demo_pause", "mirv_streams record end", "host_framerate 0", "mirv_campath enabled 0", "mirv_campath clear", "mirv_streams remove hlme", "cl_drawhud 1", "r_drawparticles 1", "spec_mode 1"] {
            self.con.send(c);
        }
        if !done? {
            return Err(tr!("CS2 did not reach the moment of the picture.", "O CS2 não chegou ao momento da foto.").into());
        }
        let files = finalized(take.path(), 2, false);
        let video = |matte: bool| files.iter().find(|f| f.ends_with("video.mp4") && f.parent().is_some_and(|d| d.ends_with("hlme")) == matte).ok_or(tr!("CS2 did not give the picture.", "O CS2 não entregou a foto."));
        crate::post::grab(&self.ffmpeg, video(false)?, 0.0, look, &out[0])?;
        crate::post::grab(&self.ffmpeg, video(true)?, 0.0, "scale=1280:720", &out[1])?;
        Ok(())
    }

    /// The demo time of the current tick, as campaths count it: (tick, time).
    fn demo_time(&self) -> Res<(i32, f64)> {
        let mark = self.con.mark();
        for c in ["mirv_campath clear", "mirv_campath add", "mirv_campath print", "mirv_campath clear"] {
            self.con.send(c);
        }
        self.con.wait_for("Current gameTime:", 5.0, mark)?;
        let line = self.con.last(mark, |l| l.contains("Current gameTime:")).unwrap_or_default();
        let re = Regex::new(r"Current tick: (\d+).*Current gameTime: (-?[\d.]+)").unwrap();
        let c = re.captures(&line).ok_or(tr!("HLAE did not tell the time of the demo.", "O HLAE não disse o tempo da demo."))?;
        Ok((c[1].parse().map_err(err)?, c[2].parse().map_err(err)?))
    }

    /// Records `job` into `out`; false if CS2 or HLAE didn't deliver the clip. `points`: its campath, which in an opener
    /// hands over to my first person where it ends.
    #[cfg(test)]
    pub fn record(&mut self, job: &Job, out: &Path, points: Option<&[crate::cine::Point]>) -> Res<bool> {
        self.record_wet(job, out, points, "", &[], &|_| {})
    }

    pub fn record_wet(&mut self, job: &Job, out: &Path, points: Option<&[crate::cine::Point]>, wet: &str, windows: &[(i32, i32)], progress: &dyn Fn(f64)) -> Res<bool> {
        if std::mem::replace(&mut self.dirty, job.stop >= job.round_end) {
            // Seeking leaves it there; seeing a round start takes it away.
            self.con.send("demo_pause");
            self.con.send(&format!("demo_gototick {}", (job.reset - 32).max(0)));
            sleep(3.0);
            self.con.send("demo_resume");
            sleep(2.0);
        }
        // no player's HUD in a free camera, which it would hold in the first person
        let free = job.kind == Kind::Replay && points.is_some();
        let hud = self.pov_hud;
        self.pov_hud = hud && !free;
        let sought = self.seek(job.lead, job.slot);
        self.pov_hud = hud;
        sought?;
        self.con.send("mirv_deathmsg clear"); // what stayed of the clip before
        // The end-of-match screen opens on the very tick of the last kill.
        self.con.send("mirv_panorama panelStyle panelId=EndOfMatch opacity=0");
        // mirv_streams writes video.mp4 + a .wav under <take>/take0000/
        let take = out.with_file_name(format!(".take_{}", out.file_stem().unwrap_or_default().to_string_lossy()));
        let _ = fs::remove_dir_all(&take);
        fs::create_dir_all(&take).map_err(err)?;
        let mark = self.con.mark();
        if let Some(points) = points {
            let (now, time) = self.demo_time()?;
            let file = take.join("camera.xml");
            // still from the lead on: outside its points a campath does nothing (4 of them, as `xml` takes one in 4)
            let (first, wait) = (points[0], (points[0].0 - job.lead).max(0));
            let held: Vec<_> = (0..if wait > 0 { 4 } else { 0 }).map(|i| (job.lead + wait * i / 4, first.1, first.2, first.3)).chain(points.iter().copied()).collect();
            fs::write(&file, crate::cine::xml(&held, |t| time + (t - now) as f64 / crate::demo::TICKRATE as f64)).map_err(err)?;
            let arrive = points.last().map_or(job.start, |p| p.0);
            let (now, later) = camera(job, first.0, arrive, self.pov_hud);
            self.con.send(&format!("mirv_campath load \"{}\"", file.display()));
            now.iter().for_each(|c| self.con.send(c));
            self.con.send("mirv_cmd clear");
            for (tick, c) in later {
                self.con.send(&format!("mirv_cmd addAtTick {tick} {c}"));
            }
        } else {
            self.con.send("mirv_cmd clear");
        }
        self.con.send(&format!("mirv_streams record name \"{}\"", take.display()));
        self.con.send("mirv_streams record startMovieWav 1");
        // CS2 locks host_framerate at movie start. Restart capture on the same
        // demo tick without seeking or interrupting playback.
        let base = self.fps * job.rate() * if self.blur { BLUR } else { 1 };
        let mut parts = 1;
        let mut first = base;
        // The text of a clutch goes behind the weapon, whose matte is recorded only in the slow moments: (part, from, to).
        let gun = wet.is_empty() && job.card.is_some();
        let mut guns: Vec<(usize, f64, f64)> = vec![];
        for &(a, b) in windows {
            for (tick, fps) in [(a, base * 2), (b, base)] {
                if tick >= job.stop { continue }
                if tick == job.start { first = fps } else {
                    self.con.send(&format!("mirv_cmd addAtTick {tick} mirv_streams record end"));
                    if gun { self.con.send(&format!("mirv_cmd addAtTick {tick} mirv_streams edit hlwet record {}", (tick == a) as u8)) }
                    for cmd in [format!("host_framerate {fps}"), "mirv_streams record start".into()] {
                        self.con.send(&format!("mirv_cmd addAtTick {tick} {cmd}"));
                    }
                    parts += 1;
                }
                let at = |t: i32| (t.min(job.stop) - job.start) as f64 / crate::demo::TICKRATE as f64;
                if gun && tick == a { guns.push((parts - 1, at(a), at(b))) }
            }
        }
        if gun {
            self.con.send("mirv_streams settings remove hlgun");
            // with motion blur one frame of each `BLUR`: it could not keep up with all of them
            let some = if self.blur { format!("select='not(mod(n,{BLUR}))',") } else { String::new() };
            self.con.send(&format!("mirv_streams settings add ffmpeg hlgun \"-vf {some}scale=iw/2:ih/2:flags=fast_bilinear,format=gray,lut=y='if(gt(val,26),235,62)' -c:v libx264 -preset ultrafast -crf 12 -video_track_timescale 90000 {{QUOTE}}{{AFX_STREAM_PATH}}/mask.mp4{{QUOTE}}\""));
            for c in ["mirv_streams add viewModelMatte hlwet".into(), "mirv_streams edit hlwet settings hlgun".into(), format!("mirv_streams edit hlwet record {}", guns.iter().any(|g| g.0 == 0) as u8)] {
                self.con.send(&c);
            }
        }
        self.con.send(&format!("host_framerate {first}"));
        self.con.send(&format!("mirv_streams record screen settings {}", if self.blur { "hlblur" } else { "hl" }));
        if self.focus {
            FOCUS.iter().for_each(|c| self.con.send(c));
        }
        if !wet.is_empty() {
            // Matte levels: 235 for the weapon and arms, 62 for the scene, 16 under cover.
            self.con.send("mirv_streams settings remove hlmatte");
            // CS2 truncates long console commands. Append the exposure intervals in small parts.
            self.con.send("mirv_streams settings add ffmpeg hlmatte \"-vf scale=iw/2:ih/2:flags=fast_bilinear,format=gray,lut=y='if(gt(val,26),235,62)',drawbox=t=fill:color=black:enable='not(\"");
            let exposure = if parts == 1 { wet } else { "1" };
            for part in exposure.as_bytes().chunks(150) {
                self.con.send(&format!("mirv_streams settings edit hlmatte options+ \"{}\"", std::str::from_utf8(part).unwrap()));
            }
            self.con.send("mirv_streams settings edit hlmatte options+ \")' -c:v libx264 -preset ultrafast -crf 12 -video_track_timescale 90000 {QUOTE}{AFX_STREAM_PATH}/mask.mp4{QUOTE}\"");
            for c in ["mirv_streams add viewModelMatte hlwet", "mirv_streams edit hlwet settings hlmatte", "mirv_streams edit hlwet record 1"] {
                self.con.send(c);
            }
        }
        // Two seconds of demo can take much longer with slow motion and motion blur.
        for tick in (job.start + 128..job.stop).step_by(128) {
            self.con.send(&format!("mirv_cmd addAtTick {tick} echo HL_CLIP_TICK {tick}"));
        }
        for (t, slot) in &job.switches {
            self.con.send(&format!("mirv_cmd addAtTick {t} spec_player {}", slot + 1));
        }
        self.con.send(&format!("mirv_cmd addAtTick {} mirv_streams record end", job.stop));
        self.con.send(&format!("mirv_cmd addAtTick {} volume 0", job.stop - 1)); // before the recording lets go of the sound, or a bit of it gets to the speakers
        self.con.send(&format!("mirv_cmd addAtTick {} echo HL_CLIP_DONE", job.stop));
        self.con.send(&format!("mirv_cmd addAtTick {} demo_pause", job.stop)); // not a moment later: the match may end there
        for c in ["mirv_streams record start".into(), format!("volume {}", self.volume)] {
            self.con.send(&if job.lead < job.start { format!("mirv_cmd addAtTick {} {c}", job.start) } else { c });
        }
        self.con.send("demo_resume");
        // Limit inactivity, not total capture time. Only the end marker can complete a clip.
        let mut previous = job.start;
        let span = job.stop - job.start;
        let done = self.con.wait_progress(120.0, mark, |l| clip_done(l, span, !wet.is_empty()), |line| {
            let Some(tick) = clip_tick(line, previous, job.stop) else { return false };
            previous = tick;
            progress((tick - job.start) as f64 / span as f64);
            true
        });
        // The clear first: seeking to the next clip goes by these ticks again, and would start recording there.
        for c in ["mirv_cmd clear", "volume 0", "demo_pause", "mirv_streams record end", "host_framerate 0", "mirv_streams record screen settings hl", "r_dof_override 0"] {
            self.con.send(c);
        }
        if points.is_some() {
            for c in ["mirv_campath enabled 0", "mirv_campath clear", "r_drawviewmodel 1", "cl_drawhud 1", "spec_mode 1"] {
                self.con.send(c);
            }
        }
        if gun || !wet.is_empty() { self.con.send("mirv_streams remove hlwet"); }
        let done = done?;
        let files = finalized(&take, parts * if wet.is_empty() { 1 } else { 2 } + guns.len(), true);
        if done && !guns.is_empty() && !gun_matte(&self.ffmpeg, &take, out, &guns, job.seconds(), self.fps * 2, &self.con.cancel)? {
            let _ = fs::remove_file(out.with_extension("wet")); // the text goes over the weapon
        }
        if parts > 1 && done {
            return join_parts(&self.ffmpeg, &take, out, parts, job.seconds(), job.stop < job.end, wet, &self.con.cancel);
        }
        let find = |end: &str| {
            files.iter().find(|f| f.to_string_lossy().ends_with(end) && f.metadata().is_ok_and(|m| m.len() > 0))
        };
        let Some(video) = find("video.mp4").filter(|_| done) else { return Ok(false) };
        let mut a = args!["-loglevel", "error", "-y", "-i", video.display()];
        if let Some(wav) = find(".wav") {
            a.extend(args!["-i", wav.display(), "-c:a", "aac", "-b:a", "192k"]);
            a.extend(if job.stop < job.end { args!["-af", "apad"] } else { args!["-shortest"] });
        }
        if job.stop < job.end {
            a.extend(args!["-vf", "tpad=stop=-1:stop_mode=clone", "-t", job.seconds()]);
            a.extend(encoder_args("libx264", "", true));
        } else {
            a.extend(args!["-c:v", "copy"]);
        }
        a.push(out.display().to_string());
        let (ok, _) = crate::post::run(&self.ffmpeg, &a, &AtomicBool::new(false))?;
        if ok {
            let matte = out.with_extension("wet");
            if let Some(file) = find("mask.mp4").filter(|_| guns.is_empty()) {
                fs::rename(file, matte).map_err(err)?;
            } else if guns.is_empty() {
                let _ = fs::remove_file(matte);
                if !wet.is_empty() { (self.say)(tr!("The rain matte was unavailable.", "Não foi possível recortar a arma na chuva.")); }
            }
            let _ = fs::remove_dir_all(&take);
        }
        Ok(ok)
    }
}

const MASK: &str = "hlwet/mask.mp4"; // of a part: each stream but the screen has a folder of its own

/// The mattes of the parts `guns`, (part, from, to) in seconds of the clip, as one of `seconds`, black between them.
fn gun_matte(ffmpeg: &Path, take: &Path, out: &Path, guns: &[(usize, f64, f64)], seconds: f64, fps: u32, cancel: &AtomicBool) -> Res<bool> {
    let (mut a, mut graph, mut end) = (args!["-loglevel", "error", "-y"], String::new(), 0.0);
    for (i, (part, from, to)) in guns.iter().enumerate() {
        let file = take.join(format!("take{part:04}")).join(MASK);
        if !file.metadata().is_ok_and(|m| m.len() > 0) { return Ok(false) }
        a.extend(args!["-i", file.display()]);
        graph += &format!("[{i}:v]setpts=PTS-STARTPTS,fps={fps},tpad=stop=-1:stop_mode=clone,trim=duration={:.5},tpad=start_duration={:.5}:color=black,setsar=1[g{i}];", to - from, from - end);
        end = *to;
    }
    graph += &(0..guns.len()).map(|i| format!("[g{i}]")).collect::<String>();
    a.extend(args!["-filter_complex", format!("{graph}concat=n={},tpad=stop_duration={seconds}:color=black,trim=duration={seconds}", guns.len()), "-c:v", "libx264", "-preset", "ultrafast", "-crf", "12", "-pix_fmt", "yuv420p", "-f", "mp4", out.with_extension("wet").display()]);
    crate::post::run(ffmpeg, &a, cancel).map(|r| r.0)
}

// The MP4s share a time base even when their frame rates differ. Keep their
// timestamps and concatenate PCM before encoding audio once.
fn join_parts(ffmpeg: &Path, take: &Path, out: &Path, count: usize, seconds: f64, pad: bool, wet: &str, cancel: &AtomicBool) -> Res<bool> {
    // FFmpeg can exit successfully on a missing tail. Never cache a partial clip.
    for i in 0..count {
        let dir = take.join(format!("take{i:04}"));
        let ready = |file: &str| dir.join(file).metadata().is_ok_and(|m| m.len() > 0);
        if !ready("video.mp4") || !ready("audio.wav") || (!wet.is_empty() && !ready(MASK)) { return Ok(false) }
    }
    let list = |file: &str| -> Res<Vec<String>> {
        let path = take.join(format!("{}.ffconcat", file.replace('/', "_")));
        let lines = (0..count).map(|n| format!("file take{n:04}/{file}\n")).collect::<String>();
        fs::write(&path, lines).map_err(err)?;
        Ok(args!["-f", "concat", "-i", path.display()])
    };
    let mut args = args!["-loglevel", "error", "-y"];
    args.extend(list("video.mp4")?);
    args.extend(list("audio.wav")?);
    args.extend(args!["-c:a", "aac", "-b:a", "192k", "-af", "apad", "-t", seconds]);
    if pad {
        args.extend(args!["-vf", "tpad=stop=-1:stop_mode=clone", "-fps_mode", "vfr"]);
        args.extend(encoder_args("libx264", "", true));
    } else {
        args.extend(args!["-c:v", "copy"]);
    }
    args.push(out.display().to_string());
    let run = |args: &[String]| crate::post::run(ffmpeg, args, cancel).map(|r| r.0);
    if !run(&args)? { return Ok(false) }
    if !wet.is_empty() {
        let mut mask = args!["-loglevel", "error", "-y"];
        mask.extend(list(MASK)?);
        mask.extend(args!["-vf", format!("drawbox=t=fill:color=black:enable='not({wet})'"), "-fps_mode", "vfr", "-c:v", "libx264", "-preset", "ultrafast", "-crf", "12", "-f", "mp4", out.with_extension("wet").display()]);
        if !run(&mask)? { return Ok(false) }
    }
    let _ = fs::remove_dir_all(take);
    Ok(true)
}

/// Waits for the demo asked for after line `mark` of the console.
fn loaded(con: &Netcon, s: &Settings, mark: usize) -> Res<()> {
    if con.wait_for(PLAYING, s.load_timeout as f64, mark)? { return Ok(()) }
    Err(t!("The match did not load in {} seconds.", "A partida não carregou em {} segundos.", s.load_timeout))
}

impl Drop for Session<'_> {
    fn drop(&mut self) {
        for (k, v) in &self.restore {
            self.con.send(&format!("{k} {v}"));
        }
        for cmd in &self.mine { self.con.send(cmd); }
        self.con.send("host_writeconfig");
        self.con.send("quit");
        for _ in 0..30 {
            if !win::is_running("cs2.exe") {
                break;
            }
            sleep(0.5);
        }
    }
}

// Wait for the writers to close their handles instead of sleeping after every take.
fn finalized(dir: &Path, count: usize, audio: bool) -> Vec<PathBuf> {
    use std::os::windows::fs::OpenOptionsExt;
    let start = Instant::now();
    loop {
        let files = walk(dir);
        let ready = |p: &&PathBuf| p.metadata().is_ok_and(|m| m.len() > 0) &&
            fs::OpenOptions::new().read(true).share_mode(0).open(p).is_ok();
        let closed = |ext: &str| files.iter().filter(|p| p.extension().is_some_and(|e| e == ext)).filter(ready).count();
        if (closed("mp4") >= count && (!audio || closed("wav") > 0)) || start.elapsed().as_secs() >= 4 { return files }
        sleep(0.05);
    }
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .flat_map(|p| if p.is_dir() { walk(&p) } else { vec![p] })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_settings_of_the_player_are_applied_and_nothing_else() {
        let text = r#"
            "cl_crosshairstyle" "4"
            "cl_crosshairsize" "1.280643"
            "cl_crosshairgap" "-2"
            "cl_crosshair_recoil" "false"
            "cl_crosshaircolor_r" "57"
            "volume" "0.5"
            "cl_crosshairdot" "1;quit"
            "viewmodel_offset_z" "-2"
            "name" "Someone"
        "#;
        assert_eq!(setting_commands(text), ["cl_crosshairstyle 4", "cl_crosshairsize 1.280643",
            "cl_crosshairgap -2", "cl_crosshair_recoil false", "cl_crosshaircolor_r 57", "viewmodel_offset_z -2"]);
    }

    #[test]
    fn the_settings_of_the_person_come_back_after_a_recording() {
        let dir = tempfile::tempdir().unwrap();
        let (user, copy) = (dir.path().join("730"), dir.path().join("kept"));
        let files = [r"local\cfg\cs2_user_convars_0_slot0.vcfg", r"local\cfg\cs2_video.txt", r"remote\cs2_user_convars.vcfg", r"remote\cfg\cs2_preferred_items.txt"];
        let put = |f: &str, text: &str| { let p = user.join(f); fs::create_dir_all(p.parent().unwrap()).unwrap(); fs::write(p, text).unwrap() };
        let read = |f: &str| fs::read_to_string(user.join(f)).unwrap();
        for f in files { put(f, "mine") }
        put(r"remote\voice_ban.dt", "ban");

        let kept = std::mem::ManuallyDrop::new(Kept::new(user.clone(), copy.clone()).unwrap());
        for f in &files[2..] { put(f, "default") }
        put(r"remote\voice_ban.dt", "another ban");
        assert!(!kept.played_since());
        put(r"remote\cs2_user_keys.vcfg", "default"); // there was none
        kept.finish().unwrap();
        assert!(!user.join(r"remote\cs2_user_keys.vcfg").exists());
        assert!(files.iter().all(|f| read(f) == "mine") && !copy.exists());
        assert_eq!(read(r"remote\voice_ban.dt"), "another ban"); // not a setting

        let kept = std::mem::ManuallyDrop::new(Kept::new(user.clone(), copy.clone()).unwrap());
        fs::remove_file(user.join(files[2])).unwrap();
        put(files[0], "changed in the game");
        assert!(kept.played_since());
        kept.put_back().unwrap();
        assert_eq!(read(files[2]), "mine");
        assert!(copy.exists()); // only `finish` lets go of it
    }

    #[test]
    fn blur_keeps_every_pixel_and_timestamp() {
        let Ok(ffmpeg) = Settings::default().ffmpeg_path() else { return };
        for (rate, count) in [(480, 1), (480, 24), (960, 25), (960, 103)] {
            let frames = |filter: &str| {
                let source = format!("testsrc2=s=128x72:r={rate},format=bgr24,trim=end_frame={count}");
                let output = command(&ffmpeg).args(["-v", "error", "-f", "lavfi", "-i", &source,
                    "-vf", filter, "-pix_fmt", "bgr24", "-f", "framemd5", "-"]).output().unwrap();
                assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
                output.stdout
            };
            assert_eq!(frames(&blur_filter()), frames("tmix=frames=3,framestep=8"));
        }
    }

    #[test]
    fn joining_normal_and_double_rate_keeps_the_audio_clock() {
        let Ok(ffmpeg) = Settings::default().ffmpeg_path() else { return };
        let root = tempfile::tempdir().unwrap();
        let take = root.path().join("parts");
        let cancel = AtomicBool::new(false);
        for (i, fps) in [60, 120, 60].into_iter().enumerate() {
            let dir = take.join(format!("take{i:04}"));
            fs::create_dir_all(&dir).unwrap();
            let args = args!["-v", "error", "-f", "lavfi", "-i", format!("testsrc2=s=128x72:r={fps}:d=0.8"),
                "-f", "lavfi", "-i", "anullsrc=r=44100:cl=stereo:d=0.8", "-map", "0:v", "-video_track_timescale", "90000",
                "-c:v", "libx264", "-preset", "ultrafast", dir.join("video.mp4").display(), "-map", "1:a", dir.join("audio.wav").display()];
            assert!(crate::post::run(&ffmpeg, &args, &cancel).unwrap().0);
            fs::create_dir_all(dir.join("hlwet")).unwrap();
            fs::copy(dir.join("video.mp4"), dir.join(MASK)).unwrap();
        }
        let out = root.path().join("joined.mp4");
        // the weapon's matte of the slow part alone: as long as the clip, and black around it
        assert!(gun_matte(&ffmpeg, &take, &out, &[(1, 0.8, 1.6)], 2.4, 120, &cancel).unwrap());
        assert!((crate::post::probe(&ffmpeg, &out.with_extension("wet")).unwrap().0 - 2.4).abs() < 0.04);
        for (t, seen) in [(0.4, false), (1.2, true), (2.0, false)] {
            let spread = crate::post::grab(&ffmpeg, &out.with_extension("wet"), t, "null", &root.path().join("one.png")).unwrap();
            assert_eq!(spread > 10.0, seen, "{t}: {spread}");
        }
        assert!(!gun_matte(&ffmpeg, &take, &out, &[(7, 0.0, 1.0)], 2.4, 120, &cancel).unwrap());
        assert!(join_parts(&ffmpeg, &take, &out, 3, 2.4, false, "between(t,0,1)", &cancel).unwrap());
        let (duration, audio) = crate::post::probe(&ffmpeg, &out).unwrap();
        assert!(audio && (duration - 2.4).abs() < 0.04);
        assert!((crate::post::probe(&ffmpeg, &out.with_extension("wet")).unwrap().0 - 2.4).abs() < 0.04);
        let args = args!["-v", "error", "-i", out.display(), "-an", "-fps_mode", "passthrough", "-f", "framemd5", "-"];
        let result = command(&ffmpeg).args(args).output().unwrap();
        assert!(result.status.success());
        assert_eq!(String::from_utf8_lossy(&result.stdout).lines().filter(|l| l.starts_with("0,")).count(), 192);
    }

    #[test]
    fn recording_can_outlast_the_idle_timeout_but_not_stall() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let dir = tempfile::tempdir().unwrap();
        let con = Netcon::connect(listener.local_addr().unwrap().port(), &dir.path().join("console.log"), 2, Default::default()).unwrap();
        let (mut game, _) = listener.accept().unwrap();
        let writer = std::thread::spawn(move || {
            for tick in [128, 256, 384, 512] {
                sleep(0.25);
                writeln!(game, "HL_CLIP_TICK {tick}").unwrap();
            }
            writeln!(game, "HL_CLIP_DONE").unwrap();
            game
        });
        let mut previous = 0;
        assert!(con.wait_progress(0.75, 0, |l| clip_done(l, 640, false), |line| {
            let Some(tick) = clip_tick(line, previous, 640) else { return false };
            previous = tick;
            true
        }).unwrap());
        let _game = writer.join().unwrap();
        assert_eq!(previous, 512);
        assert!(!con.wait_line(0.1, con.mark(), |_| false).unwrap());
    }

    #[test]
    fn long_round_progress_only_counts_new_playback_ticks() {
        assert_eq!(clip_tick("HL_CLIP_TICK 60820", 60692, 67495), Some(60820));
        for line in ["HL_CLIP_TICK 60820", "HL_CLIP_TICK 60692", "HL_CLIP_TICK 67495",
            ">>> mirv_cmd addAtTick 60948 echo HL_CLIP_TICK 60948", "HL_CLIP_DONE"] {
            assert_eq!(clip_tick(line, 60820, 67495), None);
        }
    }

    #[test]
    fn a_finished_recording_can_lose_the_echo() {
        let end = "Finishing movie: movie/2026_12_27/advancedfx-test.* [335 frames @ 60.000000 == 5.583333 seconds]";
        assert!(clip_done(end, 358, false));
        let pair = "Finishing movie: movie/2026_12_27/advancedfx-test.* [600 frames @ 60.000000 == 10.000000 seconds]";
        assert!(clip_done(pair, 320, true));
        assert!(!clip_done(pair, 320, false));
        assert!(!clip_done(end, 400, true));
        assert!(!clip_done(">>> mirv_cmd addAtTick 358 echo HL_CLIP_DONE", 358, false));
        assert!(clip_done("HL_CLIP_DONE", 358, false));
    }

    #[test]
    fn video_config_becomes_borderless() {
        let file = |v: [u32; 6]| {
            let k = ["fullscreen", "defaultres", "defaultresheight", "nowindowborder", "fullscreen_min_on_focus_loss", "monitor_index"];
            k.iter().zip(v).map(|(k, v)| format!("\t\"setting.{k}\"\t\t\"{v}\"\n")).collect::<String>()
        };
        assert_eq!(borderless(&file([1, 1920, 1080, 0, 1, 2]), 1280, 960), file([0, 1280, 960, 1, 0, 2]));
    }

    /// Another match in the same CS2, after the one before went past its end; then the same match again.
    /// A clip of each is left in OUT, to look at: DEMO=a,b OUT=<folder> cargo test --release real_switch -- --ignored --nocapture
    #[test]
    #[ignore]
    fn real_switch() {
        let demos = crate::steam::list_demos(&crate::steam::replays_dir(&crate::steam::find_cs2("").unwrap()));
        let demos: Vec<PathBuf> = crate::tests::local("DEMO").unwrap().split(',').map(|c| demos.iter().find(|d| d.to_string_lossy().contains(c)).unwrap().clone()).collect();
        let (s, out, t) = (Settings::load(), PathBuf::from(std::env::var("OUT").unwrap()), Instant::now());
        let say = |m: &str| eprintln!("[{:6.1}] {m}", t.elapsed().as_secs_f64());
        let infos: Vec<_> = demos.iter().map(|d| crate::demo::parse(d, &crate::tests::me().unwrap()).unwrap()).collect();
        let encoder = crate::post::pick_encoder(&s.ffmpeg_path().unwrap(), &s.encoder);
        let mut cs2 = Session::open(&s, &encoder, &demos[0], &out.join("a.log"), &Default::default(), &say).unwrap();
        say("open");
        for (n, (before, now)) in [(0, 1), (1, 1)].into_iter().enumerate() {
            let last = infos[before].rounds.values().last().unwrap().end;
            cs2.seek(last - 64, infos[before].kills[0].my_slot).unwrap();
            cs2.con.send("demo_resume");
            sleep(6.0); // the winners are on the screen
            say("the match is over");
            cs2.play(&s, &demos[now], &out.join(format!("{n}.log"))).unwrap();
            say("changed");
            let job = crate::plan::build(&infos[now], &s, &Default::default()).me.remove(0);
            let start = job.kills[0].tick - 128;
            let job = Job { lead: start, start, end: start + 192, stop: start + 192, slow: false, cine: None, ..job };
            assert!(cs2.record(&job, &out.join(format!("{n}.mp4")), None).unwrap());
            assert!(cs2.con.last(0, |l| l.starts_with("TrueView active for slot ") || l.contains("TrueView is DISABLED")).is_some());
            say(&format!("clip of round {} on {}", job.round, infos[now].maps[0]));
        }
    }

    #[test]
    fn a_free_camera_gives_the_screen_back() {
        let info = crate::plan::tests::synthetic();
        let job = crate::plan::build(&info, &Settings::default(), &Default::default()).me.remove(0);
        let has = |list: &[String], c: &str| list.iter().any(|x| x == c);
        // the camera path is as it was: my first person all the time
        let (now, later) = camera(&Job { cine: Some(Big::Path), ..job.clone() }, job.start, 500, false);
        assert!(!has(&now, "spec_mode 4") && later.len() == 3 && later.iter().all(|c| c.0 == 500));
        let (now, later) = camera(&Job { cine: Some(Big::Travel), ..job.clone() }, job.start, 500, false);
        assert!(has(&now, "spec_mode 4") && later[1] == (492, "spec_player 2".into()) && later.len() == 5);
        let (now, later) = camera(&Job { cine: Some(Big::Path), ..job.clone() }, 4000, 4100, false);
        assert!(now.is_empty() && later[0] == (4000, "mirv_campath enabled 1".into()));
        // a replay never leaves it
        let (now, later) = camera(&Job { cine: Some(Big::Orbit), kind: Kind::Replay, ..job }, 0, 500, false);
        assert!(has(&now, "spec_mode 4") && has(&now, "cl_drawhud 0") && has(&now, "r_drawviewmodel 0") && later.is_empty());
    }
}

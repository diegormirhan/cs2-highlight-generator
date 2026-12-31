//! User settings (JSON in %APPDATA%, same file as the Python version) and bundled-tool lookup.
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub type Res<T> = Result<T, String>;

pub fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

pub fn app_dir() -> PathBuf {
    let base = std::env::var_os("CS2HL_DATA").or_else(|| std::env::var_os("APPDATA")).unwrap_or_default();
    PathBuf::from(base).join("CS2HighlightGenerator")
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlayLength {
    #[default]
    Cuts,
    Uncut,
    FullRound,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    pub sharecode: String,
    pub steamid: String, // empty = logged-in Steam account
    pub mode: String,    // "kills" | "match"
    pub only_highlights: bool,
    #[serde(default)]
    pub play_length: PlayLength,
    pub include_victims: bool,
    pub match_spectate_when_dead: bool,
    pub pre: f64,
    pub post: f64,
    pub order: String, // "auto" | "match" | "best_last"; "custom", never saved, follows `rounds`
    #[serde(skip_serializing, default)]
    pub rounds: Vec<i32>, // of this video, as dragged on its page
    pub intro: bool,  // title and numbers over the best round, which opens the video
    pub slowmo: bool, // last kill of a 4K, ACE or clutch
    pub clutch_style: String, // of the "1x3" (`clutch::STYLES`); anything else: each at its turn
    #[serde(skip_serializing, default)]
    pub chosen: std::collections::BTreeMap<i32, Option<crate::effects::Big>>, // of this video: the big effect of these rounds, or none
    // The big effects: how many rounds get each (`effects`).
    pub auto_effects: bool, // the app chooses the big effects; the counts below are for when it does not
    pub death_screens: usize,
    pub camera_paths: usize,
    pub freezes: usize,
    pub dives: usize,
    pub travels: usize,
    pub dollies: usize,
    pub xrays: usize,
    pub orbits: usize,
    pub bullets: usize,
    pub angles: usize,
    pub enemy_replays: usize,
    pub splits: usize,
    pub bars: bool, // black bars of cinema while a camera flies into my eyes
    pub shake: bool,   // on the shots of the AWP and the Deagle, and on grenades
    pub feed: bool, // my kills stay in the kill feed until the round is over, through its cuts too
    pub shorts: usize, // also makes this many vertical videos with the best rounds
    #[serde(skip_serializing, default)]
    pub short_rounds: Vec<Vec<i32>>, // instead of the best ones, the rounds of each Short of this video
    pub music: String, // empty = game sound only
    pub width: u32,
    pub height: u32,
    pub stretched: bool, // record CS2 in 4:3 and stretch it to the final 16:9
    pub blur: bool, // motion blur: each frame of the clips mixes frames recorded in between
    pub focus: bool, // what is far goes out of focus
    pub sky: String, // a name of `cs2::SKIES`; empty = the map's
    pub filter: String, // a name of `post::filter`; empty = the colors of the game
    pub weather: String, // "" | "rain" | "snow"
    pub saturation: f64,
    pub fps: u32,
    pub bitrate: String,
    pub encoder: String,  // h264_amf | hevc_amf | av1_amf | libx264
    pub recorder: String, // "hlae" | "script"
    pub skins: Option<crate::skins::Picks>, // none = the ones that came with the app
    pub clean_hud: bool,  // crosshair + killfeed only; false = the player's whole HUD (DemoTools2)
    pub crossfade: f64,
    pub normalize_audio: bool,
    pub thumb_palette: String,
    pub output_dir: String,
    pub download_dir: String, // what "Download music" gets
    pub favorites: Vec<String>, // file names of the demos with a star
    pub hlae_dir: String, // empty = bundled
    pub ffmpeg: String,   // empty = bundled / PATH
    pub cs2_dir: String,  // empty = auto-detect
    pub clips: crate::clips::Options,
    pub replay: crate::replay::ReplayOptions,
    pub record: crate::replay::ReplayOptions, // `on` and `minutes` are not used: it goes from Start to Stop
    pub optimize: crate::optimize::OptimizeOptions,
    pub language: String, // "auto" (as Windows) | "en" | "pt"
    pub theme: String, // "auto" (as Windows) | "light" | "dark"
    pub accent: String, // color of the app: a key of ACCENTS in ui.tsx
    pub glass: bool, // components
    pub glass_background: bool, // live desktop behind the window
    pub zoom: u32, // of the whole app, in percent: one of ZOOMS in ui.tsx
    pub youtube_privacy: String, // of the last video published: private | unlisted | public
    pub less_motion: bool, // no animations in the app
    pub tray: bool, // closing the window leaves the app by the clock; false = the app ends
    pub netcon_port: u16,
    pub load_timeout: u64,
}

impl Default for Settings {
    fn default() -> Self {
        let home = PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default());
        Self {
            sharecode: String::new(),
            steamid: String::new(),
            mode: "kills".into(),
            only_highlights: false,
            play_length: PlayLength::Cuts,
            include_victims: true,
            match_spectate_when_dead: true,
            pre: 4.0,
            post: 2.0,
            order: "auto".into(),
            rounds: vec![],
            chosen: Default::default(),
            intro: true,
            slowmo: true,
            clutch_style: "auto".into(),
            auto_effects: true,
            death_screens: 2,
            camera_paths: 2,
            freezes: 0,
            dives: 0,
            travels: 0,
            dollies: 0,
            xrays: 0,
            orbits: 0,
            bullets: 0,
            angles: 0,
            enemy_replays: 0,
            splits: 0,
            bars: false,
            shake: false,
            feed: true,
            shorts: 1,
            short_rounds: vec![],
            music: String::new(),
            width: 1920,
            height: 1080,
            stretched: true,
            blur: true,
            focus: false,
            sky: String::new(),
            filter: String::new(),
            weather: String::new(),
            saturation: 1.5,
            fps: 60,
            bitrate: "20M".into(),
            encoder: "h264_amf".into(),
            recorder: "hlae".into(),
            skins: None,
            clean_hud: true,
            crossfade: 0.3,
            normalize_audio: true,
            thumb_palette: "amarelo".into(),
            output_dir: home.join("Videos").join("CS2 Highlights").to_string_lossy().into(),
            download_dir: home.join("Music").join("CS2 Highlights").to_string_lossy().into(),
            favorites: vec![],
            hlae_dir: String::new(),
            ffmpeg: String::new(),
            cs2_dir: String::new(),
            clips: Default::default(),
            replay: Default::default(),
            record: crate::replay::ReplayOptions { key: String::new(), ..Default::default() },
            optimize: Default::default(),
            language: "auto".into(),
            theme: "auto".into(),
            accent: "orange".into(),
            glass: false,
            glass_background: false,
            zoom: 100,
            youtube_privacy: "private".into(),
            less_motion: false,
            tray: true,
            netcon_port: 2121,
            load_timeout: 240,
        }
    }
}

impl Settings {
    pub fn continuous(&self) -> bool {
        self.mode != "match" && self.play_length != PlayLength::Cuts
    }

    pub fn load() -> Self {
        std::fs::read_to_string(app_dir().join("settings.json")).map(|t| Self::parse(&t)).unwrap_or_default()
    }

    /// Keeps the good values of a hand-edited or older file: each bad or unknown key falls back to its default.
    pub fn parse(text: &str) -> Self {
        let defaults = serde_json::to_value(Self::default()).unwrap();
        let mut all = defaults.clone();
        if let Ok(serde_json::Value::Object(data)) = serde_json::from_str(text) {
            if !data.contains_key("glass_background") {
                all["glass_background"] = (data.get("glass").and_then(|v| v.as_bool()) == Some(true)).into();
            }
            if !data.contains_key("play_length") && data.get("uncut").is_some_and(|v| v == true) {
                all["play_length"] = "uncut".into();
            }
            for (k, v) in data {
                if all.get(&k).is_none() { continue }
                all[&k] = if k == "shorts" && v.is_boolean() { v.as_bool().map(usize::from).into() } else { v }; // it was a switch
            }
        }
        // A normal file needs one decode. Only isolate bad fields on failure.
        let mut s = Self::deserialize(&all).unwrap_or_else(|_| {
            let mut valid = defaults;
            for (k, v) in all.as_object().unwrap() {
                if valid[k] == *v { continue }
                let old = valid[k].take();
                valid[k] = v.clone();
                if Self::deserialize(&valid).is_err() { valid[k] = old }
            }
            serde_json::from_value(valid).unwrap_or_default()
        });
        if s.recorder != "script" {
            s.recorder = "hlae".into(); // the old screen recorder is gone
        }
        if !["match", "best_last"].contains(&s.order.as_str()) {
            s.order = "auto".into(); // "chrono" was the only other one, and the default
        }
        if !["en", "pt"].contains(&s.language.as_str()) {
            s.language = "auto".into();
        }
        if !["light", "dark"].contains(&s.theme.as_str()) {
            s.theme = "auto".into();
        }
        if s.crossfade > 0.0 {
            s.crossfade = Self::default().crossfade; // it was a length, and is on or off now
        }
        if !(80..=150).contains(&s.zoom) {
            s.zoom = 100; // so small or so large that the setting could not be reached again
        }
        s
    }

    pub fn save(&self) -> Res<()> {
        write_atomic(&app_dir().join("settings.json"), &serde_json::to_string_pretty(self).map_err(err)?)
    }

    /// The rain does not show up in the many short frames of the motion blur.
    pub fn blurred(&self) -> bool {
        self.blur && self.weather != "rain"
    }

    /// CS2 window size: 4:3 as tall as the video when stretched (only widened to 16:9 later), else the final size.
    pub fn record_size(&self) -> (u32, u32) {
        if self.stretched { (self.height.max(960) * 4 / 3, self.height.max(960)) } else { (self.width, self.height) }
    }

    pub fn ffmpeg_path(&self) -> Res<PathBuf> {
        let own = [PathBuf::from(&self.ffmpeg), base().join("ffmpeg").join("ffmpeg.exe"), installed("ffmpeg").join("ffmpeg.exe")];
        let path = std::env::var_os("PATH").unwrap_or_default();
        own.into_iter()
            .chain(std::env::split_paths(&path).map(|d| d.join("ffmpeg.exe")))
            .find(|p| p.is_file())
            .ok_or(tr!("FFmpeg was not found. Set its path in Settings or reinstall the app.", "FFmpeg não encontrado. Configure o caminho em Ajustes ou reinstale o app.").into())
    }

    pub fn hlae(&self) -> Res<PathBuf> {
        [PathBuf::from(&self.hlae_dir), base().join("tools").join("hlae"), installed("hlae")]
            .into_iter()
            .find(|p| p.join("HLAE.exe").is_file())
            .ok_or(tr!("HLAE was not found. Set the HLAE folder in Settings.", "HLAE não encontrado. Configure a pasta do HLAE em Ajustes.").into())
    }
}

/// Where Settings > Dependencies puts a program that was missing.
pub fn installed(tool: &str) -> PathBuf {
    app_dir().join("tools").join(tool)
}

/// Never leaves a half-written file behind.
pub fn write_atomic(path: &Path, text: impl AsRef<[u8]>) -> Res<()> {
    use std::io::Write;
    let dir = path.parent().ok_or("Missing parent directory")?;
    std::fs::create_dir_all(dir).map_err(err)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(err)?;
    tmp.write_all(text.as_ref()).map_err(err)?;
    tmp.as_file().sync_all().map_err(err)?;
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(()); // Windows denies a file being put in the place of another twice at once
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    tmp.persist(path).map(drop).map_err(err)
}

/// Folder holding tools/ and ffmpeg/: next to the exe, or the repo root in dev.
pub fn base() -> PathBuf {
    let exe = std::env::current_exe().unwrap_or_default();
    exe.ancestors()
        .skip(1)
        .find(|d| d.join("tools").join("demotools2").is_dir())
        .unwrap_or(exe.parent().unwrap_or(Path::new(".")))
        .to_path_buf()
}

/// DemoTools2 (MIT): skin changer + POV HUD for demo playback. Absent = the demo's own skins.
pub fn skins_dll() -> Option<PathBuf> {
    Some(base().join("tools").join("demotools2").join("DemoTools2.dll")).filter(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    #[test]
    fn independent_glass() {
        let mut s = super::Settings::parse(r#"{"glass":true}"#);
        assert!(s.glass && s.glass_background);
        for (design, background) in [(false, true), (true, false), (false, false)] {
            s.glass = design;
            s.glass_background = background;
            let saved = super::Settings::parse(&serde_json::to_string(&s).unwrap());
            assert_eq!((saved.glass, saved.glass_background), (design, background));
        }
    }

    use super::*;

    #[test]
    fn concurrent_reports_never_share_a_temporary_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("match.json");
        std::fs::write(path.with_extension("tmp"), "another writer").unwrap();
        let barrier = std::sync::Barrier::new(4);
        std::thread::scope(|scope| {
            for byte in 1..=4u8 {
                let (file, start) = (&path, &barrier);
                scope.spawn(move || {
                    start.wait();
                    write_atomic(file, vec![byte; 65536]).unwrap();
                });
            }
        });
        let data = std::fs::read(&path).unwrap();
        assert_eq!(data.len(), 65536);
        assert!(data.iter().all(|&b| b == data[0]));
        assert_eq!(std::fs::read_to_string(path.with_extension("tmp")).unwrap(), "another writer");
    }

    #[test]
    fn a_failed_write_leaves_the_previous_file_and_no_half_copy() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("previous.json");
        std::fs::write(&path, "original").unwrap();
        let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(&path).unwrap(); // others may read it, not replace it
        assert!(write_atomic(&path, "new").is_err());
        drop(held);
        assert_eq!(std::fs::read(&path).unwrap(), b"original");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn bad_values_fall_back() {
        let s = Settings::parse(r#"{"pre": 3, "fps": "60", "overlay": 1, "zzz": 1, "order": "chrono", "post": 1.5, "recorder": "screen"}"#);
        assert_eq!((s.pre, s.fps, s.post, s.recorder.as_str()), (3.0, 60, 1.5, "hlae"));
        assert_eq!(s.order, "auto");
        assert_eq!(s.optimize, Default::default()); // a file from before the Optimization tab
        let s = Settings::parse(r#"{"pre": 3, "optimize": {"calm_others": true, "gone": 1}}"#);
        assert!(s.pre == 3.0 && s.optimize.calm_others);
        let s = Settings::parse(r#"{"pre": 3, "fps": 60, "optimize": 1}"#);
        assert_eq!((s.pre, s.optimize.clone()), (3.0, Default::default()));
        assert_eq!(Settings::parse("[1, 2]"), Settings::default());
        assert_eq!(Settings::parse(r#"{"variety_memory":0,"tall":1920}"#), Settings::default());
        assert_eq!(Settings::parse(r#"{"uncut":true}"#).play_length, PlayLength::Uncut);
        assert_eq!(Settings::parse(r#"{"uncut":true,"play_length":"full_round"}"#).play_length, PlayLength::FullRound);
        assert_eq!(Settings::parse(r#"{"play_length":"bad"}"#).play_length, PlayLength::Cuts);
        let older = Settings::parse(r#"{"death_screens": 4, "camera_paths": 1}"#);
        assert_eq!((older.death_screens, older.camera_paths, older.orbits, older.splits, older.bars), (4, 1, 0, 0, false));
        assert_eq!(s.record_size(), (1440, 1080));
        // a file from before Replay, and one with only some of its options
        assert!(s.replay == Default::default() && !s.replay.on);
        let s = Settings::parse(r#"{"fps": 30, "replay": {"on": true, "minutes": 15}}"#);
        assert_eq!((s.fps, s.replay.on, s.replay.minutes, s.replay.app.as_str()), (30, true, 15, "Discord.exe"));
        assert_eq!([r#"{"zoom": 125}"#, r#"{"zoom": 9000}"#, r#"{"zoom": -1}"#, "{}"].map(|t| Settings::parse(t).zoom), [125, 100, 100, 100]);
        assert_eq!(Settings { width: 2560, height: 1440, ..s.clone() }.record_size(), (1920, 1440));
    }
}

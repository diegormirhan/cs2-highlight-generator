//! "Optimization" tab: makes the PC lighter before a match, only with what can be undone or was disposable, and shows
//! how busy it is. The process of the CS2 the person opened is never opened, trimmed or changed.
use crate::config::{app_dir, base, err, Res, Settings};
use crate::{cams, clips, win};
use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use std::ffi::c_void;
use std::fs;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};
use tauri::{AppHandle, Emitter, Manager};
use windows::core::{s, w, Interface, GUID, PCSTR, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::Performance::*;
use windows::Win32::System::Threading::*;

#[link(name = "ntdll")]
extern "system" {
    fn NtSetSystemInformation(class: i32, info: *const c_void, size: u32) -> i32;
}

/// What happens by itself when CS2 opens.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OptimizeOptions {
    pub calm_others: bool,
    pub overclock: bool,
}

// ---------- while CS2 is open ----------

static GAME: AtomicU32 = AtomicU32::new(0); // the CS2 the person opened; 0 = closed
static NEW_MATCH: AtomicBool = AtomicBool::new(false);
static WATCHED: AtomicBool = AtomicBool::new(false); // the tab is open

/// Told by `clips::work`. Only takes note: the work is done on the thread of `run`.
pub fn game(pid: Option<u32>) {
    GAME.store(pid.unwrap_or(0), Relaxed);
}

/// Another match began: its peaks start from zero.
pub fn new_match() {
    NEW_MATCH.store(true, Relaxed);
}

pub fn watch(on: bool) {
    WATCHED.store(on, Relaxed);
}

/// The app is ending: leaves the PC as it was.
pub fn leave() {
    calm(false);
    let _ = overclock(false);
}

pub fn run(handle: AppHandle, log: fn(&str)) {
    std::thread::spawn(move || {
        let (mut was, mut sensors, mut peak, mut said, mut seen) = (0, None::<Sensors>, None::<Peak>, false, true);
        loop {
            std::thread::sleep(Duration::from_secs(1));
            let now = GAME.load(Relaxed);
            if NEW_MATCH.swap(false, Relaxed) {
                peak = None;
            }
            if now != was {
                was = now;
                if now != 0 {
                    peak = None;
                    cams::forget();
                    let o = Settings::load().optimize;
                    if o.calm_others { calm(true) }
                    if o.overclock {
                        log(&overclock(true).map_or_else(|e| e, |_| "Graphics card: AMD's automatic overclock started.".into()));
                    }
                } else {
                    calm(false);
                }
            }
            // Every second until it works: also after the app died in the middle of a match.
            if now == 0 {
                let done = overclock(false);
                if let Some(e) = done.as_ref().err().filter(|_| !said) { log(e) }
                said = done.is_err();
            }
            let shown = handle.get_window("main").is_some_and(|w| w.is_visible().unwrap_or(false) && !w.is_minimized().unwrap_or(false));
            if std::mem::replace(&mut seen, shown) != shown { rest(&handle, !shown) }
            if now == 0 && !(WATCHED.load(Relaxed) && shown) {
                sensors = None;
                continue;
            }
            let Some(mut load) = sensors.get_or_insert_with(Sensors::new).read() else { continue };
            if now != 0 {
                peak = Some(peak.take().unwrap_or_default().with(&load));
            }
            load.peak = peak.clone();
            let _ = handle.emit("load", load);
        }
    });
}

/// Nobody sees the window: its page goes on working, and gives back the memory it can.
fn rest(handle: &AppHandle, on: bool) {
    use webview2_com::Microsoft::Web::WebView2::Win32::*;
    let Some(w) = handle.get_webview("main") else { return };
    let _ = w.with_webview(move |w| {
        let page = unsafe { w.controller().CoreWebView2() }.and_then(|p| p.cast::<ICoreWebView2_19>());
        let level = if on { COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW } else { COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL };
        if let Ok(p) = page { let _ = unsafe { p.SetMemoryUsageTargetLevel(level) }; }
    });
}

// ---------- the other programs ----------

/// The ones slowed down: id, when it started (Windows gives the id to another later).
// shortcut: if the app dies in the middle of a match they stay slowed down until each one is reopened
static CALM: Mutex<Vec<(u32, u64)>> = Mutex::new(vec![]);

/// Voice, sound, recording, the game's own programs and what draws the screen: never slowed down.
fn needed(exe: &str) -> bool {
    const KEEP: [&str; 20] = ["cs2", "steam", "gameoverlayui", "discord", "teamspeak", "ts3client", "obs", "medal", "ffmpeg", "audiodg", "spotify", "explorer", "dwm", "faceit", "radeon", "amd", "nvidia", "nvcontainer", "msedgewebview2", "stardesk"];
    let exe = exe.to_lowercase();
    KEEP.iter().any(|k| exe.starts_with(k))
}

/// While CS2 is open the other programs of the person run in the efficiency mode of Windows, as in Task Manager: the
/// processor serves the game first. `false` brings them back.
fn calm(on: bool) {
    let mut list = CALM.lock().unwrap_or_else(|e| e.into_inner());
    if on {
        list.extend(win::processes().into_iter().filter(|(pid, exe)| *pid != std::process::id() && !needed(exe)).filter_map(|p| slow(p.0, None)));
    } else {
        for (pid, born) in list.drain(..) { slow(pid, Some(born)); }
    }
}

/// Slows a program down or, with when it was `born`, brings it back. None: not one of the person's, or not at the normal priority.
fn slow(pid: u32, born: Option<u64>) -> Option<(u32, u64)> {
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SET_INFORMATION, false, pid).ok()?;
        let act = || {
            let mut t = [FILETIME::default(); 4];
            let [a, b, c, d] = &mut t;
            GetProcessTimes(p, a, b, c, d).ok()?;
            let now = u64::from(t[0].dwHighDateTime) << 32 | u64::from(t[0].dwLowDateTime);
            let (from, to, state) = if born.is_some() { (BELOW_NORMAL_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS, 0) } else { (NORMAL_PRIORITY_CLASS, BELOW_NORMAL_PRIORITY_CLASS, PROCESS_POWER_THROTTLING_EXECUTION_SPEED) };
            if born.is_some_and(|b| b != now) || GetPriorityClass(p) != from.0 { return None }
            let eco = PROCESS_POWER_THROTTLING_STATE { Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION, ControlMask: state, StateMask: state };
            SetPriorityClass(p, to).ok()?;
            let _ = SetProcessInformation(p, ProcessPowerThrottling, (&eco as *const PROCESS_POWER_THROTTLING_STATE).cast(), size_of_val(&eco) as u32);
            Some((pid, now))
        };
        let out = act();
        let _ = CloseHandle(p);
        out
    }
}

// ---------- the graphics card ----------

type Object = *mut c_void;

/// AMD's library for programs (ADLX), which comes with its driver: the card and its tuning. Kept while the app is open.
struct Tuner { tuning: Object, gpu: Object, auto: Object }

unsafe impl Send for Tuner {}
unsafe impl Sync for Tuner {}

static TUNING: AtomicBool = AtomicBool::new(false); // AMD is still looking for the clock

/// Calls function `n` of an object of ADLX. All the ones used here take up to two pointers, or a small number in place of one.
unsafe fn call(o: Object, n: usize, a: Object, b: Object) -> i32 {
    let f: extern "system" fn(Object, Object, Object) -> i32 = std::mem::transmute(*(*(o as *const *const *const c_void)).add(n));
    f(o, a, b)
}

/// A yes or no question about the card; false when it does not answer.
unsafe fn asks(o: Object, n: usize, gpu: Option<Object>) -> bool {
    let mut yes = 0u8;
    let out: Object = (&mut yes as *mut u8).cast();
    let done = match gpu { Some(g) => call(o, n, g, out), None => call(o, n, out, std::ptr::null_mut()) };
    done == 0 && yes != 0
}

/// The first AMD card that has the automatic overclock.
fn tuner() -> Option<&'static Tuner> {
    static TUNER: std::sync::OnceLock<Option<Tuner>> = std::sync::OnceLock::new();
    TUNER.get_or_init(|| unsafe {
        let lib = driver(w!("amdadlx64.dll"))?;
        let version: extern "C" fn(*mut u64) -> i32 = std::mem::transmute(find(lib, s!("ADLXQueryFullVersion"))?);
        let start: extern "C" fn(u64, *mut Object) -> i32 = std::mem::transmute(find(lib, s!("ADLXInitialize"))?);
        let get = |o: Object, n: usize, a: Object| -> Option<Object> {
            let mut out: Object = std::ptr::null_mut();
            let at: Object = (&mut out as *mut Object).cast();
            let done = if a.is_null() { call(o, n, at, a) } else { call(o, n, a, at) };
            (done == 0 && !out.is_null()).then_some(out)
        };
        let (mut v, mut system) = (0, std::ptr::null_mut());
        if version(&mut v) != 0 || start(v, &mut system) != 0 { return None }
        let none = std::ptr::null_mut();
        let (gpus, tuning) = (get(system, 1, none)?, get(system, 8, none)?);
        (0..call(gpus, 3, none, none)).find_map(|i| {
            let mut gpu: Object = none;
            if call(gpus, 11, i as usize as Object, (&mut gpu as *mut Object).cast()) != 0 || !asks(tuning, 6, Some(gpu)) { return None }
            let auto = get(get(tuning, 12, gpu)?, 2, w!("IADLXGPUAutoTuning").as_ptr() as Object)?;
            asks(auto, 4, None).then_some(Tuner { tuning, gpu, auto })
        })
    }).as_ref()
}

/// AMD's own automatic overclock, the one of its app. Only on a card as it came from the factory: undoing it takes every
/// tuning away, and one the person made would be lost. The file says that it is ours, even if the app dies.
fn overclock(on: bool) -> Res<()> {
    extern "system" fn done(_: Object, _: Object) -> u8 { TUNING.store(false, Relaxed); 1 }
    static TABLE: extern "system" fn(Object, Object) -> u8 = done;
    static LISTENER: &extern "system" fn(Object, Object) -> u8 = &TABLE;
    let ours = app_dir().join("overclock");
    if on == ours.is_file() { return Ok(()) }
    let c = tuner().ok_or("Graphics card: no automatic overclock of AMD here.")?;
    unsafe {
        if !on {
            // with neither, the person changed the tuning meanwhile
            if (TUNING.load(Relaxed) || asks(c.auto, 7, None)) && call(c.tuning, 5, c.gpu, std::ptr::null_mut()) != 0 {
                return Err("Graphics card: could not undo the overclock yet.".into());
            }
            return fs::remove_file(ours).map_err(err);
        }
        if !asks(c.tuning, 4, Some(c.gpu)) { return Err("Graphics card: it already has a tuning, which was left as it is.".into()) }
        fs::write(&ours, "").map_err(err)?; // before the change
        TUNING.store(true, Relaxed);
        let code = call(c.auto, 10, (&LISTENER as *const &_ as *mut &extern "system" fn(Object, Object) -> u8).cast(), std::ptr::null_mut());
        if code == 0 { return Ok(()) }
        TUNING.store(false, Relaxed);
        let _ = fs::remove_file(&ours);
        Err(format!("Graphics card: AMD did not start the overclock ({code})."))
    }
}

// ---------- memory ----------

/// In use and total, in bytes.
fn ram() -> (u64, u64) {
    use windows::Win32::System::SystemInformation::*;
    let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    let _ = unsafe { GlobalMemoryStatusEx(&mut m) };
    (m.ullTotalPhys - m.ullAvailPhys, m.ullTotalPhys)
}

/// Memory the open programs hold without using goes back to Windows. The ones Windows does not let us touch stay.
fn trim() {
    use windows::Win32::System::ProcessStatus::K32EmptyWorkingSet;
    for (pid, name) in win::processes() {
        if name.eq_ignore_ascii_case("cs2.exe") || pid == std::process::id() {
            continue;
        }
        unsafe {
            if let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SET_QUOTA, false, pid) {
                let _ = K32EmptyWorkingSet(p);
                let _ = CloseHandle(p);
            }
        }
    }
}

/// The short copy of the app opened as administrator (`--clean-ram`). Returns its exit code.
pub fn child() -> i32 {
    trim();
    purge().map_or(1, |_| 0)
}

/// Empties the standby list: copies of files Windows keeps in the free memory.
fn purge() -> windows::core::Result<()> {
    use windows::Win32::Security::*;
    const MEMORY_LIST: i32 = 80;
    const PURGE_STANDBY: i32 = 4;
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES, &mut token)?;
        let mut right = TOKEN_PRIVILEGES { PrivilegeCount: 1, ..Default::default() };
        right.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
        let allowed = LookupPrivilegeValueW(None, w!("SeProfileSingleProcessPrivilege"), &mut right.Privileges[0].Luid)
            .and_then(|_| AdjustTokenPrivileges(token, false, Some(&right), 0, None, None));
        let _ = CloseHandle(token);
        allowed?;
        NTSTATUS(NtSetSystemInformation(MEMORY_LIST, (&PURGE_STANDBY as *const i32).cast(), 4)).ok()
    }
}

#[derive(Serialize)]
pub struct Freed { pub freed: u64 }

pub fn clean_ram() -> Res<Freed> {
    use windows::Win32::UI::Shell::*;
    let exe = windows::core::HSTRING::from(std::env::current_exe().map_err(err)?.as_path());
    let before = ram().0;
    let mut code = 1;
    unsafe {
        let mut info = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32, fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
            lpVerb: w!("runas"), lpFile: PCWSTR(exe.as_ptr()), lpParameters: w!("--clean-ram"), ..Default::default()
        };
        ShellExecuteExW(&mut info).map_err(|e| if e.code() == ERROR_CANCELLED.to_hresult() {
            tr!("Cleaning the RAM needs the permission of Windows.", "Limpar a RAM precisa da permissão do Windows.").into()
        } else { err(e) })?;
        WaitForSingleObject(info.hProcess, 60_000);
        let _ = GetExitCodeProcess(info.hProcess, &mut code);
        let _ = CloseHandle(info.hProcess);
    }
    if code != 0 {
        return Err(tr!("Windows did not let the app clean all of the RAM.", "O Windows não deixou o app limpar toda a RAM.").into());
    }
    Ok(Freed { freed: before.saturating_sub(ram().0) })
}

// ---------- files ----------

#[derive(Debug, Default, PartialEq, Serialize)]
pub struct Cleaned { freed: u64, skipped: u32 }

/// Deletes what is inside `roots`, except what changed after `limit`, is in use, is a link or is in `keep`.
fn clean(roots: &[PathBuf], keep: &[PathBuf], limit: SystemTime) -> Cleaned {
    let keep: Vec<PathBuf> = keep.iter().filter_map(|k| k.canonicalize().ok()).collect();
    let mut out = Cleaned::default();
    for root in roots.iter().filter_map(|r| r.canonicalize().ok()) {
        // TEMP may point to anything: only a folder that is for this is cleaned
        if root.components().any(|c| ["temp", "tmp"].iter().any(|t| c.as_os_str().eq_ignore_ascii_case(t))) {
            clean_folder(&root, &keep, limit, &mut out);
        }
    }
    out
}

fn clean_folder(dir: &Path, keep: &[PathBuf], limit: SystemTime, out: &mut Cleaned) {
    const LINK: u32 = 0x400; // a link or junction: what it points to is not temporary
    const DELETE: u32 = 0x1_0000;
    let Ok(list) = fs::read_dir(dir) else {
        out.skipped += 1;
        return;
    };
    for e in list.flatten() {
        let path = e.path();
        if keep.contains(&path) {
            continue;
        }
        let Some(m) = e.metadata().ok().filter(|m| m.file_attributes() & LINK == 0) else {
            out.skipped += 1;
            continue;
        };
        // a file just unpacked keeps its old change date, but was created now
        let old = [m.modified(), m.created()].into_iter().all(|t| t.is_ok_and(|t| t < limit));
        if m.is_dir() {
            clean_folder(&path, keep, limit, out);
            if old {
                let _ = fs::remove_dir(&path); // only an empty one goes
            }
            continue;
        }
        // Windows would delete an open file that allows it: opening it alone tells whether someone has it
        let free = old && fs::OpenOptions::new().access_mode(DELETE).share_mode(0).open(&path).is_ok();
        if free && fs::remove_file(&path).is_ok() {
            out.freed += m.len();
        } else {
            out.skipped += 1;
        }
    }
}

pub fn clean_temp() -> Cleaned {
    let s = Settings::load();
    let roots = [std::env::temp_dir(), PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_default()).join("Temp")];
    let keep = [app_dir(), base(), clips::folder(&s), PathBuf::from(&s.output_dir), PathBuf::from(&s.download_dir)];
    clean(&roots, &keep, SystemTime::now() - Duration::from_secs(24 * 3600))
}

#[derive(Serialize)]
pub struct Bin { bytes: i64, count: i64 }

pub fn bin_size() -> Res<Bin> {
    use windows::Win32::UI::Shell::*;
    let mut i = SHQUERYRBINFO { cbSize: size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
    unsafe { SHQueryRecycleBinW(None, &mut i) }.map_err(err)?;
    Ok(Bin { bytes: i.i64Size, count: i.i64NumItems })
}

/// The interface asks the person first: this has no way back.
pub fn empty_bin() -> Res<()> {
    use windows::Win32::UI::Shell::*;
    if bin_size()?.count == 0 {
        return Ok(()); // Windows calls it an error
    }
    unsafe { SHEmptyRecycleBinW(None, None, SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND) }.map_err(err)
}

#[derive(Serialize)]
pub struct Old {
    path: PathBuf,
    name: String,
    kind: &'static str, // clip | replay | take
    bytes: u64,
    date: i64, // ms
}

fn size(path: &Path) -> u64 {
    let Ok(m) = path.symlink_metadata() else { return 0 };
    if m.is_dir() { fs::read_dir(path).into_iter().flatten().flatten().map(|e| size(&e.path())).sum() } else { m.len() }
}

/// Clips, replays and the takes a recording left behind, newest first. `recording`: the takes are in use.
pub fn old_files(s: &Settings, recording: bool) -> Vec<Old> {
    let name = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let inside = |dir: &Path| fs::read_dir(dir).into_iter().flatten().flatten().collect::<Vec<_>>();
    let folders = |dir: &Path| inside(dir).into_iter().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.path()).collect::<Vec<_>>();
    let item = |path: PathBuf, name: String, kind| {
        let date = path.metadata().and_then(|m| m.modified()).map_or(0, |t| DateTime::<Local>::from(t).timestamp_millis());
        Old { name, kind, bytes: size(&path), date, path }
    };
    let mut out: Vec<Old> = clips::list(s).into_iter().map(|c| { let n = name(&c.path); item(c.path, n, "clip") }).collect();
    // only the ones the app made: the folder may be any one of the person's
    out.extend(crate::replay::list(&crate::replay::folder(s)).into_iter().map(|r| { let n = name(&r.path); item(r.path, n, "replay") }));
    if !recording {
        for home in folders(Path::new(&s.output_dir)) {
            let takes = folders(&home).into_iter().flat_map(|d| if name(&d).starts_with(".take_") { vec![d] } else { folders(&d) });
            out.extend(takes.filter(|d| name(d).starts_with(".take_")).map(|d| { let n = format!("{} · {}", name(&home), &name(&d)[6..]); item(d, n, "take") }));
        }
    }
    out.sort_by_key(|o| std::cmp::Reverse(o.date));
    out
}

/// The ones of `paths`, which all have to be in `listed`.
fn chosen(listed: Vec<Old>, paths: &[PathBuf]) -> Res<Vec<Old>> {
    if !paths.iter().all(|p| listed.iter().any(|o| o.path == *p)) {
        return Err(tr!("That file is not one of the old recordings.", "Esse arquivo não é uma das gravações antigas.").into());
    }
    Ok(listed.into_iter().filter(|o| paths.contains(&o.path)).collect())
}

/// To the Recycle Bin: the space only comes back when it is emptied.
pub fn delete_old(s: &Settings, recording: bool, paths: &[PathBuf]) -> Res<Freed> {
    let mut freed = 0;
    for o in chosen(old_files(s, recording), paths)? {
        win::recycle(&o.path)?;
        freed += o.bytes;
    }
    Ok(Freed { freed })
}

// ---------- Windows ----------

#[derive(Debug, Serialize)]
pub struct Status { game_mode: Option<bool>, gpu_scheduling: Option<bool>, high_power: Option<bool>, memory_integrity: Option<bool>, overclock: Option<bool>, cpu_overclock: bool }

/// Only reads. None: Windows keeps nothing about it.
pub fn windows_status() -> Status {
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    let read = |root, key: &str, name: &str| winreg::RegKey::predef(root).open_subkey(key).and_then(|k| k.get_value::<u32, _>(name)).ok();
    Status {
        game_mode: read(HKEY_CURRENT_USER, r"Software\Microsoft\GameBar", "AutoGameModeEnabled").map(|v| v != 0),
        gpu_scheduling: read(HKEY_LOCAL_MACHINE, r"SYSTEM\CurrentControlSet\Control\GraphicsDrivers", "HwSchMode").map(|v| v == 2),
        high_power: power_plan().map(|p| [0x8c5e7fda_e8bf_4a96_9a85_a6e23a8c635c, 0xe9a42b02_d5df_448d_aa00_03f14749eb61].contains(&p)), // High and Ultimate performance
        memory_integrity: Some(read(HKEY_LOCAL_MACHINE, r"SYSTEM\CurrentControlSet\Control\DeviceGuard\Scenarios\HypervisorEnforcedCodeIntegrity", "Enabled") == Some(1)),
        overclock: tuner().map(|c| unsafe { asks(c.auto, 7, None) }),
        cpu_overclock: amd_software().is_some(),
    }
}

/// AMD's app, on a PC with a Ryzen. The overclock of the processor is only there: ADLX has none, and AMD gives no other way.
fn amd_software() -> Option<PathBuf> {
    let read = |key: &str, name: &str| winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE).open_subkey(key).and_then(|k| k.get_value::<String, _>(name)).ok();
    read(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0", "ProcessorNameString").filter(|n| n.contains("Ryzen"))?;
    read(r"SOFTWARE\AMD\CN", "InstallDir").map(|d| PathBuf::from(d).join("RadeonSoftware.exe")).filter(|p| p.is_file())
}

/// The one in use now.
fn power_plan() -> Option<u128> {
    let mut id = std::ptr::null_mut::<GUID>();
    unsafe {
        if windows::Win32::System::Power::PowerGetActiveScheme(None, &mut id) != ERROR_SUCCESS || id.is_null() {
            return None;
        }
        let plan = (*id).to_u128();
        LocalFree(Some(HLOCAL(id.cast())));
        Some(plan)
    }
}

pub fn open_windows_page(page: &str) -> Res<()> {
    if page == "power" {
        return std::process::Command::new("control").args(["/name", "Microsoft.PowerOptions"]).spawn().map(drop).map_err(err);
    }
    if page == "cpu_overclock" {
        let app = amd_software().ok_or(tr!("AMD Software was not found on this PC.", "O AMD Software não foi encontrado neste PC."))?;
        return std::process::Command::new(app).spawn().map(drop).map_err(err);
    }
    let address = match page {
        "game_mode" => "ms-settings:gaming-gamemode",
        "graphics" => "ms-settings:display-advancedgraphics",
        "memory_integrity" => "windowsdefender://coreisolation/",
        _ => return Err(format!("unknown page: {page}")),
    };
    std::process::Command::new("explorer").arg(address).spawn().map(drop).map_err(err)
}

// ---------- how busy the PC is ----------

#[derive(Clone, Debug, Default, Serialize)]
pub struct Peak { cpu: f64, gpu: Option<f64>, ram_used: u64, vram_used: Option<f64>, gpu_temp: Option<f64>, seconds: f64, gpu_mean: f64 }

impl Peak {
    fn with(self, l: &Load) -> Self {
        let top = |a: Option<f64>, b: Option<f64>| a.into_iter().chain(b).reduce(f64::max);
        let seconds = self.seconds + 1.0;
        Self { seconds, gpu_mean: self.gpu_mean + (l.gpu.unwrap_or(0.0) - self.gpu_mean) / seconds, vram_used: top(self.vram_used, l.vram_used), cpu: self.cpu.max(l.cpu), gpu: top(self.gpu, l.gpu), ram_used: self.ram_used.max(l.ram_used), gpu_temp: top(self.gpu_temp, l.gpu_temp) }
    }
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Load { cpu: f64, ghz: Option<f64>, gpu: Option<f64>, vram_used: Option<f64>, vram_total: Option<f64>, ram_used: u64, ram_total: u64, gpu_temp: Option<f64>, peak: Option<Peak> }

type Card = Box<dyn Fn() -> (Option<f64>, Option<f64>)>; // use and temperature

struct Sensors {
    times: Option<(u64, u64)>, // idle and total, of all the cores
    card: Option<Card>,
    counters: Option<Counters>,
    mhz: Option<u32>,          // of the processor, without the boost
    vram_total: Option<f64>, // bytes
}

impl Sensors {
    fn new() -> Self {
        use winreg::{enums::HKEY_LOCAL_MACHINE, RegKey};
        let key = |path: &str| RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(path).ok();
        let cards = key(r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}");
        let card = nvidia().or_else(amd);
        Self {
            times: None, counters: Counters::new(card.is_none()), card,
            mhz: key(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0").and_then(|k| k.get_value("~MHz").ok()),
            vram_total: cards.and_then(|c| c.enum_keys().flatten().filter_map(|k| c.open_subkey(k).ok()?.get_value::<u64, _>("HardwareInformation.qwMemorySize").ok()).max()).map(|b| b as f64),
        }
    }

    /// None the first time: the use of the CPU is the difference between two readings.
    fn read(&mut self) -> Option<Load> {
        let (mut idle, mut kernel, mut user) = Default::default();
        unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.ok()?;
        let n = |t: FILETIME| (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64;
        let now = (n(idle), n(kernel) + n(user)); // the kernel time counts the idle one
        let (counted, vram_used, boost) = self.counters.as_ref().map(Counters::read).unwrap_or_default();
        let old = self.times.replace(now)?;
        let total = now.1.saturating_sub(old.1).max(1) as f64;
        let (gpu, gpu_temp) = self.card.as_ref().map(|c| c()).unwrap_or_default();
        let (ram_used, ram_total) = ram();
        let cpu = (100.0 * (1.0 - now.0.saturating_sub(old.0) as f64 / total)).clamp(0.0, 100.0).round();
        let ghz = boost.zip(self.mhz).map(|(b, m)| b / 100.0 * f64::from(m) / 1000.0);
        Some(Load { cpu, ghz, gpu: gpu.or(counted), vram_used, vram_total: self.vram_total, ram_used, ram_total, gpu_temp, peak: None })
    }
}

/// A library of the video card's driver, only from the folder of Windows.
fn driver(name: PCWSTR) -> Option<HMODULE> {
    use windows::Win32::System::LibraryLoader::{LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};
    unsafe { LoadLibraryExW(name, None, LOAD_LIBRARY_SEARCH_SYSTEM32) }.ok()
}

fn find(lib: HMODULE, name: PCSTR) -> Option<unsafe extern "system" fn() -> isize> {
    unsafe { windows::Win32::System::LibraryLoader::GetProcAddress(lib, name) }
}

fn nvidia() -> Option<Card> {
    let lib = driver(w!("nvml.dll"))?;
    // SAFETY: the signatures are the ones of nvml.h.
    unsafe {
        let init: extern "C" fn() -> i32 = std::mem::transmute(find(lib, s!("nvmlInit_v2"))?);
        let first: extern "C" fn(u32, *mut *mut c_void) -> i32 = std::mem::transmute(find(lib, s!("nvmlDeviceGetHandleByIndex_v2"))?);
        let usage: extern "C" fn(*mut c_void, *mut [u32; 2]) -> i32 = std::mem::transmute(find(lib, s!("nvmlDeviceGetUtilizationRates"))?);
        let heat: extern "C" fn(*mut c_void, i32, *mut u32) -> i32 = std::mem::transmute(find(lib, s!("nvmlDeviceGetTemperature"))?);
        let mut card = std::ptr::null_mut();
        if init() != 0 || first(0, &mut card) != 0 {
            return None;
        }
        Some(Box::new(move || {
            let (mut busy, mut degrees) = ([0; 2], 0);
            ((usage(card, &mut busy) == 0).then_some(busy[0] as f64), (heat(card, 0, &mut degrees) == 0).then_some(degrees as f64))
        }))
    }
}

/// ADLPMLogDataOutput: for each sensor, whether there is one and its value.
#[repr(C)]
struct AmdLog { size: i32, sensors: [[i32; 2]; 256] }

fn amd() -> Option<Card> {
    const EDGE: usize = 8; // ADL_PMLOG_TEMPERATURE_EDGE
    const FAN: usize = 14; // ADL_PMLOG_FAN_RPM
    const BUSY: usize = 19; // ADL_PMLOG_INFO_ACTIVITY_GFX
    extern "system" fn give(bytes: i32) -> *mut c_void {
        unsafe { windows::Win32::System::Com::CoTaskMemAlloc(bytes as usize) }
    }
    let lib = driver(w!("atiadlxx.dll"))?;
    // SAFETY: the signatures are the ones of the ADL SDK (adl_sdk.h, adl_structures.h).
    unsafe {
        let create: extern "C" fn(extern "system" fn(i32) -> *mut c_void, i32, *mut *mut c_void) -> i32 = std::mem::transmute(find(lib, s!("ADL2_Main_Control_Create"))?);
        let count: extern "C" fn(*mut c_void, *mut i32) -> i32 = std::mem::transmute(find(lib, s!("ADL2_Adapter_NumberOfAdapters_Get"))?);
        let query: extern "C" fn(*mut c_void, i32, *mut AmdLog) -> i32 = std::mem::transmute(find(lib, s!("ADL2_New_QueryPMLogData_Get"))?);
        let (mut context, mut n) = (std::ptr::null_mut(), 0);
        if create(give, 1, &mut context) != 0 || count(context, &mut n) != 0 {
            return None;
        }
        let read = move |adapter: i32| {
            let mut log = AmdLog { size: size_of::<AmdLog>() as i32, sensors: [[0; 2]; 256] };
            (query(context, adapter, &mut log) == 0).then_some(log.sensors)
        };
        let all: Vec<(i32, bool)> = (0..n).filter_map(|a| read(a).filter(|s| s[BUSY][0] != 0).map(|s| (a, s[FAN][0] != 0))).collect();
        let card = all.iter().find(|a| a.1).or(all.first())?.0; // with two, the one with a fan is not the one inside the processor
        Some(Box::new(move || {
            let sensor = |i: usize| read(card).filter(|s| s[i][0] != 0).map(|s| s[i][1] as f64);
            (sensor(BUSY).map(|v| v.clamp(0.0, 100.0)), sensor(EDGE).filter(|t| (1.0..130.0).contains(t)))
        }))
    }
}

/// Windows' own counters: the memory of the GPU, the clock of the processor (% of the one without the boost) and, for when
/// the driver does not tell, the use of the GPU.
struct Counters { query: PDH_HQUERY, gpu: Option<PDH_HCOUNTER>, vram: PDH_HCOUNTER, boost: PDH_HCOUNTER }

impl Counters {
    fn new(gpu: bool) -> Option<Self> {
        let mut query = Default::default();
        if unsafe { PdhOpenQueryW(None, 0, &mut query) } != 0 {
            return None;
        }
        let add = |path| { let mut c = Default::default(); unsafe { PdhAddEnglishCounterW(query, path, 0, &mut c) }; c }; // one that fails reads as nothing
        Some(Self { query, gpu: gpu.then(|| add(w!(r"\GPU Engine(*)\Utilization Percentage"))), vram: add(w!(r"\GPU Adapter Memory(*)\Dedicated Usage")), boost: add(w!(r"\Processor Information(_Total)\% Processor Performance")) })
    }

    fn read(&self) -> (Option<f64>, Option<f64>, Option<f64>) {
        unsafe { PdhCollectQueryData(self.query) };
        let top = |c| values(c).into_iter().map(|v| v.1).reduce(f64::max);
        (self.gpu.and_then(|c| busiest(values(c))), top(self.vram), top(self.boost))
    }
}

impl Drop for Counters {
    fn drop(&mut self) {
        unsafe { PdhCloseQuery(self.query) };
    }
}

fn values(counter: PDH_HCOUNTER) -> Vec<(String, f64)> {
    let (mut bytes, mut n) = (0, 0);
    unsafe {
        PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut bytes, &mut n, None);
        let mut room = vec![0u64; bytes as usize / 8 + 1]; // u64: aligned as the items ask
        if bytes == 0 || PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut bytes, &mut n, Some(room.as_mut_ptr().cast())) != 0 {
            return vec![];
        }
        let items = std::slice::from_raw_parts(room.as_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>(), n as usize);
        items.iter().filter(|i| i.FmtValue.CStatus <= PDH_CSTATUS_NEW_DATA).map(|i| (i.szName.to_string().unwrap_or_default(), i.FmtValue.Anonymous.doubleValue)).collect()
    }
}

/// Like the Task Manager: each part of the card adds up its programs ("pid_1_luid_…_eng_0_engtype_3D"); the busiest part counts.
fn busiest(all: Vec<(String, f64)>) -> Option<f64> {
    let mut parts = std::collections::HashMap::<&str, f64>::new();
    for (name, v) in &all {
        *parts.entry(name.split_once("_luid_").map_or(name, |p| p.1)).or_default() += v;
    }
    parts.into_values().reduce(f64::max).map(|v| v.clamp(0.0, 100.0).round())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temp_keeps_what_is_new_open_linked_or_ours() {
        let d = tempfile::tempdir().unwrap();
        let (temp, outside) = (d.path().join("Temp"), d.path().join("outside"));
        for dir in [&temp.join("old/deep"), &temp.join("ours"), &outside] {
            fs::create_dir_all(dir).unwrap();
        }
        let files = ["a.txt", "open.txt", "old/deep/b.txt", "ours/c.txt"].map(|f| temp.join(f));
        files.iter().chain([&outside.join("d.txt")]).for_each(|f| fs::write(f, "12345").unwrap());
        let link = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(temp.join("link")).arg(&outside).output().unwrap();
        assert!(link.status.success());
        let (keep, soon) = ([temp.join("ours")], SystemTime::now() + Duration::from_secs(60));

        // everything is newer than the limit: nothing goes
        assert_eq!(clean(&[temp.clone()], &keep, SystemTime::now() - Duration::from_secs(60)), Cleaned { freed: 0, skipped: 4 });
        // a folder that is not for temporary files
        assert_eq!(clean(&[outside.clone()], &[], SystemTime::UNIX_EPOCH).freed, 0);

        let open = fs::File::open(&files[1]).unwrap(); // lets others delete it, and stays anyway
        assert_eq!(clean(&[temp.clone()], &keep, soon), Cleaned { freed: 10, skipped: 2 });
        assert!(!files[0].exists() && files[1].exists() && !temp.join("old").exists() && files[3].exists());
        assert!(outside.join("d.txt").exists() && temp.join("link").exists());
        drop(open);
        assert_eq!(clean(&[temp.clone()], &keep, soon), Cleaned { freed: 5, skipped: 1 });
    }

    #[test]
    fn only_a_folder_called_temp_is_cleaned() {
        let d = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
        let under_temp = d.path().canonicalize().unwrap().components().any(|c| c.as_os_str().eq_ignore_ascii_case("temp"));
        fs::write(d.path().join("a.txt"), "1").unwrap();
        let out = clean(&[d.path().into()], &[], SystemTime::now() + Duration::from_secs(60));
        assert_eq!(out.freed, under_temp as u64);
    }

    #[test]
    fn a_program_slows_down_and_comes_back() {
        let mut p = std::process::Command::new("ping").args(["-n", "9", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
        let class = || unsafe { let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, p.id()).unwrap(); let c = GetPriorityClass(h); let _ = CloseHandle(h); c };
        let (pid, born) = slow(p.id(), None).unwrap();
        assert_eq!(class(), BELOW_NORMAL_PRIORITY_CLASS.0);
        assert!(slow(pid, Some(born + 1)).is_none()); // another program with the same id
        slow(pid, Some(born)).unwrap();
        assert_eq!(class(), NORMAL_PRIORITY_CLASS.0);
        let _ = (p.kill(), p.wait());
        assert!(needed("cs2.exe") && needed("Discord.exe") && needed("steamwebhelper.exe") && !needed("chrome.exe"));
    }

    /// Only reads: what the card of this PC says.
    #[test]
    #[ignore]
    fn real_card() {
        let c = tuner().expect("no AMD card with the automatic overclock");
        unsafe { eprintln!("as from the factory: {}, overclocked: {}", asks(c.tuning, 4, Some(c.gpu)), asks(c.auto, 7, None)) }
    }

    #[test]
    fn deletes_only_what_it_lists() {
        let d = tempfile::tempdir().unwrap();
        let s = Settings { output_dir: d.path().to_string_lossy().into(), ..Default::default() };
        let game = d.path().join("2026-01-02_Mirage");
        fs::create_dir_all(game.join("meu_pov/.take_r01/take0000")).unwrap();
        fs::create_dir_all(d.path().join("Clips")).unwrap();
        fs::create_dir_all(d.path().join("Replays")).unwrap();
        let clip = d.path().join("Clips/2026-01-02_10-20-30_Mirage_4K.mp4");
        let (replay, take, video) = (d.path().join("Replays/Replay_2026-01-02_10-20-30_Discord_5m00s.mp4"), game.join("meu_pov").join(".take_r01"), game.join("meus_highlights.mp4"));
        for f in [&clip, &replay, &video, &take.join("take0000/video.mp4"), &d.path().join("Clips/mine.mp4"), &d.path().join("Replays/holiday.mp4")] {
            fs::write(f, "123").unwrap();
        }
        let mut kinds: Vec<_> = old_files(&s, false).iter().map(|o| (o.kind, o.bytes)).collect();
        kinds.sort();
        assert_eq!(kinds, [("clip", 3), ("replay", 3), ("take", 3)]);
        assert!(old_files(&s, true).iter().all(|o| o.kind != "take"));
        assert_eq!(chosen(old_files(&s, false), &[replay.clone(), take.clone()]).unwrap().len(), 2);
        for bad in [video, d.path().join("Clips/mine.mp4"), d.path().join("Replays/holiday.mp4"), game] {
            assert!(chosen(old_files(&s, false), &[replay.clone(), bad]).is_err());
        }
        assert!(chosen(old_files(&s, true), &[take]).is_err());
    }

    #[test]
    fn numbers_of_the_sensors() {
        let part = |n: &str, v: f64| (n.to_string(), v);
        assert_eq!(busiest(vec![part("pid_1_luid_a_eng_0", 30.0), part("pid_2_luid_a_eng_0", 25.0), part("pid_1_luid_a_eng_1", 40.0)]), Some(55.0));
        let p = Peak::default().with(&Load { cpu: 50.0, gpu: Some(90.0), ..Default::default() }).with(&Load { cpu: 20.0, gpu: None, ram_used: 5, ..Default::default() });
        assert_eq!((p.cpu, p.gpu, p.ram_used, p.gpu_temp, p.gpu_mean), (50.0, Some(90.0), 5, None, 45.0));
    }

    /// Only reads what this PC says: cargo test real_sensors -- --ignored --nocapture
    #[test]
    #[ignore]
    fn real_sensors() {
        let mut sensors = Sensors::new();
        assert!(sensors.read().is_none());
        for _ in 0..3 {
            std::thread::sleep(Duration::from_secs(1));
            eprintln!("{:?}", sensors.read().unwrap());
        }
        let c = Counters::new(true).unwrap();
        c.read();
        std::thread::sleep(Duration::from_secs(1));
        eprintln!("only Windows: {:?}", c.read());
        eprintln!("{:?} | bin {} | plan {:x?}", windows_status(), serde_json::to_string(&bin_size().unwrap()).unwrap(), power_plan());
    }
}

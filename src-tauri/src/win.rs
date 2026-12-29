//! Win32: runs CS2 on a desktop nobody sees, tied to this app's life.
//!
//! On its own desktop CS2 can't take the focus, show in the taskbar, be minimized or covered: it renders at full
//! speed (a minimized window records ~8x slower) and the user keeps the PC. DemoTools2's menu window lives there too.
use crate::config::{err, Res};
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use windows::core::{w, BOOL, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, GENERIC_ALL, HANDLE, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{MonitorFromWindow, MONITOR_DEFAULTTOPRIMARY};
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::JobObjects::*;
use windows::Win32::System::StationsAndDesktops::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::*;

fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain([0]).collect()
}

/// Id and name of the running processes.
pub fn processes() -> Vec<(u32, String)> {
    let mut out = vec![];
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return out };
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snap, &mut e).is_ok();
        while more {
            let len = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(0);
            out.push((e.th32ProcessID, String::from_utf16_lossy(&e.szExeFile[..len])));
            more = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    out
}

/// Ids of the running processes called `image` ("cs2.exe").
pub fn pids(image: &str) -> Vec<u32> {
    processes().into_iter().filter(|p| p.1.eq_ignore_ascii_case(image)).map(|p| p.0).collect()
}

pub fn is_running(image: &str) -> bool {
    !pids(image).is_empty()
}

/// The window of the program `pid`, once it is open: the largest visible one.
pub fn window_of(pid: u32) -> Option<isize> {
    struct Search {
        pid: u32,
        area: i32,
        window: isize,
    }
    unsafe extern "system" fn each(w: HWND, to: LPARAM) -> BOOL {
        let s = &mut *(to.0 as *mut Search);
        let (mut owner, mut r) = (0, RECT::default());
        GetWindowThreadProcessId(w, Some(&mut owner));
        if owner == s.pid && IsWindowVisible(w).as_bool() && GetWindowRect(w, &mut r).is_ok() {
            let area = (r.right - r.left) * (r.bottom - r.top);
            if area > s.area {
                (s.area, s.window) = (area, w.0 as isize);
            }
        }
        true.into()
    }
    let mut s = Search { pid, area: 0, window: 0 };
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut s as *mut _ as isize));
    }
    (s.window != 0).then_some(s.window)
}

#[derive(Clone, serde::Serialize)]
pub struct Window {
    #[serde(skip)]
    pub window: isize,
    #[serde(skip)]
    pub pid: u32,
    #[serde(skip)]
    area: i32,
    pub exe: String,
    pub title: String,
    pub minimized: bool,
}

/// GetClientRect can be empty and GetWindowRect only the icon while minimized.
fn restored(w: HWND) -> Option<RECT> {
    let mut placement = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
    unsafe { GetWindowPlacement(w, &mut placement).ok()? };
    Some(placement.rcNormalPosition)
}

/// The windows a person sees as open, minimized ones included, the largest first. None of this app nor of the desktop
/// itself, nor the ones of Store apps: they all belong to one program of Windows, so one could be taken for another.
pub fn windows() -> Vec<Window> {
    use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
    unsafe extern "system" fn each(w: HWND, to: LPARAM) -> BOOL {
        let (mut pid, mut r, mut hidden, mut title) = (0, RECT::default(), 0u32, [0; 256]);
        GetWindowThreadProcessId(w, Some(&mut pid));
        let _ = GetWindowRect(w, &mut r);
        let _ = DwmGetWindowAttribute(w, DWMWA_CLOAKED, &mut hidden as *mut _ as _, 4);
        let tool = GetWindowLongW(w, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0;
        if IsWindowVisible(w).as_bool() && hidden == 0 && !tool && pid != std::process::id() && w != GetShellWindow() {
            let n = GetWindowTextW(w, &mut title) as usize;
            if n > 0 {
                let minimized = IsIconic(w).as_bool();
                if minimized { r = restored(w).unwrap_or(r); }
                let area = (r.right - r.left) * (r.bottom - r.top);
                (*(to.0 as *mut Vec<Window>)).push(Window { window: w.0 as isize, pid, area, minimized, exe: String::new(), title: String::from_utf16_lossy(&title[..n]) });
            }
        }
        true.into()
    }
    let mut out: Vec<Window> = vec![];
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut out as *mut _ as isize));
    }
    let names: std::collections::HashMap<u32, String> = processes().into_iter().collect();
    out.retain_mut(|w| names.get(&w.pid).inspect(|n| w.exe.clone_from(n)).is_some_and(|n| !n.eq_ignore_ascii_case("ApplicationFrameHost.exe")));
    out.sort_by_key(|w| std::cmp::Reverse(w.area));
    out
}

/// A Replay Buffer source may still submit frames while minimized.
pub fn minimized(window: isize) -> bool {
    let w = HWND(window as _);
    unsafe { IsIconic(w).as_bool() && IsWindowVisible(w).as_bool() }
}

/// Open and not minimized.
/// Restore only on request, leaving focus with the preview.
pub fn restore_preview(window: isize) -> bool {
    !minimized(window) || unsafe { ShowWindowAsync(HWND(window as _), SW_SHOWNOACTIVATE).as_bool() }
}

pub fn showing(window: isize) -> bool {
    let w = HWND(window as _);
    unsafe { IsWindow(Some(w)).as_bool() && IsWindowVisible(w).as_bool() && !IsIconic(w).as_bool() }
}

/// The size of what a window shows, without its border.
pub fn inside(window: isize) -> (i32, i32) {
    let mut r = RECT::default();
    let _ = unsafe { GetClientRect(HWND(window as _), &mut r) };
    if (r.right <= 0 || r.bottom <= 0) && minimized(window) {
        if let Some(p) = restored(HWND(window as _)) { return (p.right - p.left, p.bottom - p.top); }
    }
    (r.right, r.bottom)
}

pub fn monitor_of(window: isize) -> isize {
    unsafe { MonitorFromWindow(HWND(window as _), MONITOR_DEFAULTTOPRIMARY).0 as isize }
}

pub fn in_front(window: isize) -> bool {
    unsafe { GetForegroundWindow().0 as isize == window }
}

/// The sound of a saved clip (scripts/make_sounds.py). An unknown name plays the first one.
pub fn chime(name: &str) -> bool {
    use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
    let wav: &'static [u8] = match name {
        "kalimba" => include_bytes!("../sounds/kalimba.wav"),
        "cristal" => include_bytes!("../sounds/cristal.wav"),
        "piano" => include_bytes!("../sounds/piano.wav"),
        _ => include_bytes!("../sounds/marimba.wav"),
    };
    // SAFETY: with SND_MEMORY the "name" is the address of the .wav, which lives as long as the program.
    unsafe { PlaySoundW(windows::core::PCWSTR(wav.as_ptr().cast()), None, SND_MEMORY | SND_ASYNC | SND_NODEFAULT).as_bool() }
}

/// Opens a page in the browser of the person.
pub fn browse(page: &str) -> Res<()> {
    let page = wide(page);
    let done = unsafe { windows::Win32::UI::Shell::ShellExecuteW(None, w!("open"), PCWSTR(page.as_ptr()), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL) };
    if done.0 as usize > 32 { Ok(()) } else { Err(tr!("Could not open the browser.", "Não consegui abrir o navegador.").into()) }
}

/// To the recycle bin.
pub fn recycle(file: &Path) -> Res<()> {
    use windows::Win32::UI::Shell::*;
    let mut from = wide(file);
    from.push(0); // a list, ended by an empty name
    // one that does not fit in the bin would be gone for good: then Windows asks
    let flags = FOF_ALLOWUNDO | FOF_WANTNUKEWARNING | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI;
    let mut op = SHFILEOPSTRUCTW { wFunc: FO_DELETE, pFrom: PCWSTR(from.as_ptr()), fFlags: flags.0 as u16, ..Default::default() };
    if unsafe { SHFileOperationW(&mut op) } == 0 && !file.exists() {
        return Ok(());
    }
    Err(tr!("Could not delete the file. Check whether another program has it open.", "Não consegui apagar o arquivo. Veja se ele está aberto em outro programa.").into())
}

/// Quotes one argument the way Windows programs parse it back.
pub fn quote(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
        return arg.into();
    }
    let (mut out, mut slashes) = (String::from("\""), 0);
    for c in arg.chars() {
        if c == '"' {
            out.push_str(&"\\".repeat(slashes + 1)); // doubles the ones before it, plus one for the quote
        }
        slashes = if c == '\\' { slashes + 1 } else { 0 };
        out.push(c);
    }
    out + &"\\".repeat(slashes) + "\""
}

/// A program and everything it starts. Dropping it ends them all, so even a crash of this app (Windows closes the
/// handle) never leaves an invisible CS2 running.
pub struct Contained {
    job: HANDLE,
    desktop: Option<HDESK>,
}

unsafe impl Send for Contained {}

impl Contained {
    /// A program already started by this app, to end with it.
    pub fn adopt(child: &std::process::Child) -> Res<Self> {
        use std::os::windows::io::AsRawHandle;
        let me = Self::new()?;
        unsafe { AssignProcessToJobObject(me.job, HANDLE(child.as_raw_handle())) }.map_err(err)?;
        Ok(me)
    }

    fn new() -> Res<Self> {
        unsafe {
            let me = Self { job: CreateJobObjectW(None, PCWSTR::null()).map_err(err)?, desktop: None };
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            SetInformationJobObject(me.job, JobObjectExtendedLimitInformation, &limits as *const _ as _, size_of_val(&limits) as u32)
                .map_err(err)?;
            Ok(me)
        }
    }

    pub fn launch(args: &[String], cwd: &Path, env: &[(&str, &Path)]) -> Res<Self> {
        let mut cmd = wide(args.iter().map(|a| quote(a)).collect::<Vec<_>>().join(" "));
        let mut block: Vec<u16> = std::env::vars_os()
            .filter(|(k, _)| !env.iter().any(|e| k.eq_ignore_ascii_case(e.0)))
            .chain(env.iter().map(|(k, v)| (k.into(), v.as_os_str().into())))
            .flat_map(|(k, v)| k.encode_wide().chain([b'=' as u16]).chain(v.encode_wide()).chain([0]).collect::<Vec<_>>())
            .collect();
        block.push(0);
        unsafe {
            let mut me = Self::new()?;
            let mut name = wide("WinSta0\\cs2hl");
            let mut si = STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, ..Default::default() };
            me.desktop = Some(
                CreateDesktopW(w!("cs2hl"), PCWSTR::null(), None, DESKTOP_CONTROL_FLAGS(0), GENERIC_ALL.0, None)
                    .map_err(|e| t!("Could not create the hidden area for CS2: {e}", "Não consegui criar a área escondida para o CS2: {e}"))?,
            );
            si.lpDesktop = PWSTR(name.as_mut_ptr());
            let dir = wide(cwd);
            let mut pi = PROCESS_INFORMATION::default();
            CreateProcessW(
                PCWSTR::null(), Some(PWSTR(cmd.as_mut_ptr())), None, None, false,
                CREATE_SUSPENDED | CREATE_UNICODE_ENVIRONMENT, Some(block.as_ptr() as _), PCWSTR(dir.as_ptr()), &si, &mut pi,
            )
            .map_err(|e| t!("Could not open {}: {e}", "Não consegui abrir {}: {e}", args[0]))?;
            let contained = AssignProcessToJobObject(me.job, pi.hProcess);
            if contained.is_err() {
                let _ = TerminateProcess(pi.hProcess, 1);
            } else {
                ResumeThread(pi.hThread);
            }
            let _ = CloseHandle(pi.hThread);
            let _ = CloseHandle(pi.hProcess);
            contained.map_err(err)?;
            Ok(me)
        }
    }
}

impl Drop for Contained {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.job);
            if let Some(d) = self.desktop {
                let _ = CloseDesktop(d);
            }
        }
    }
}

/// Loudest sample (0..1) the program is sending to the speakers right now; None without an audio session.
#[cfg(test)]
pub fn peak(pid: u32) -> Option<f32> {
    use windows::core::Interface;
    use windows::Win32::Media::Audio::{Endpoints::IAudioMeterInformation, *};
    use windows::Win32::System::Com::*;
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let all = devices.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE).ok()?;
        let mut loudest = None;
        for d in 0..all.GetCount().ok()? {
            let mgr: IAudioSessionManager2 = all.Item(d).ok()?.Activate(CLSCTX_ALL, None).ok()?;
            let list = mgr.GetSessionEnumerator().ok()?;
            for i in 0..list.GetCount().ok()? {
                let s: IAudioSessionControl2 = list.GetSession(i).ok()?.cast().ok()?;
                if s.GetProcessId().ok() == Some(pid) {
                    let v = s.cast::<IAudioMeterInformation>().ok()?.GetPeakValue().ok()?;
                    loudest = Some(v.max(loudest.unwrap_or(0.0)));
                }
            }
        }
        loudest
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoting() {
        assert_eq!(quote("-steam"), "-steam");
        assert_eq!(quote(r"C:\Program Files\"), r#""C:\Program Files\\""#);
        assert_eq!(quote(r#"a "b c""#), r#""a \"b c\"""#);
        assert_eq!(quote(r#"a\"b"#), r#""a\\\"b""#);
    }

    /// Reads the list only; an empty one is right where nobody is signed in.
    #[test]
    fn windows_that_can_be_chosen() {
        for w in windows() {
            assert!(w.pid != std::process::id() && !w.title.is_empty() && !w.exe.is_empty() && !w.exe.eq_ignore_ascii_case("ApplicationFrameHost.exe"));
        }
        assert!(!showing(0));
    }

    #[test]
    fn contained_process_gets_the_env_and_dies_on_drop() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("env.txt");
        let args: Vec<String> = ["cmd.exe", "/c", "set CS2HL_X>env.txt & ping -n 30 127.0.0.1 >nul"].map(String::from).into();
        let before = pids("ping.exe");
        let c = Contained::launch(&args, dir.path(), &[("CS2HL_X", Path::new("abc"))]).unwrap();
        let mine = || pids("ping.exe").into_iter().filter(|p| !before.contains(p)).count();
        for _ in 0..50 {
            if mine() == 1 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        assert_eq!(mine(), 1);
        assert!(std::fs::read(&out).unwrap().starts_with(b"CS2HL_X=abc"));
        drop(c);
        std::thread::sleep(std::time::Duration::from_millis(500));
        assert_eq!(mine(), 0);
    }
}

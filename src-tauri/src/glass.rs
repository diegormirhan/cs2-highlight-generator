//! What is behind the window, live and with little blur, for Liquid Glass (glass.ts). Windows draws it by itself, as in Alt+Tab: the app only
//! says which windows are behind and where, and never has their pixels, so nothing comes late. Windows documents a single blur for this, the
//! strong one of Acrylic, so the live windows come from a function of dwmapi.dll without a name. A Windows without it gets Acrylic.
use crate::config::app_dir;
use std::cell::RefCell;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::time::Duration;
use tauri::AppHandle;
use windows::core::{w, Interface, Result, BOOL, HRESULT, PCSTR};
use windows::Win32::Foundation::{E_NOTIMPL, HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_BORDER_MODE_HARD, D2D_RECT_F};
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::UI::WindowsAndMessaging::*;

const BLUR: f32 = 6.0; // the one of Acrylic is 30
const FADE: f64 = 0.5; // seconds to come over Mica, or to go; the page takes the same (styles.css)
const BRIGHTEST: f32 = 0.4; // what a white window becomes on the dark theme; on the light one, a black window gets this far from white

/// `DwmpCreateSharedThumbnailVisual`, number 147 of dwmapi.dll: a live window as a picture that takes effects.
type LiveWindow = unsafe extern "system" fn(HWND, HWND, u32, *const DWM_THUMBNAIL_PROPERTIES, *mut c_void, *mut *mut c_void, *mut isize) -> HRESULT;

/// A window that is behind the app: its number and its place on the screen.
type Behind = (isize, RECT);

struct Live {
    window: Behind,
    picture: IDCompositionVisual2,
    id: isize,
}

impl Drop for Live {
    fn drop(&mut self) {
        let _ = unsafe { DwmUnregisterThumbnail(self.id) };
    }
}

struct Glass {
    app: HWND,
    live: LiveWindow,
    composer: IDCompositionDesktopDevice,
    _on: IDCompositionTarget,
    tone: IDCompositionTableTransferEffect,
    top: IDCompositionVisual2,   // how much of it there is: all, or less while it comes or goes
    leaving: bool,
    root: IDCompositionVisual2,  // cut to the size of the window, with the effects
    scene: IDCompositionVisual2, // the screen, that stays still while the window moves over it
    sources: Vec<Behind>,        // screen rectangles, including other monitors, ready for a move
    windows: Vec<Live>,          // from the bottom one, which is the desktop with its icons
}

thread_local! {
    static GLASS: RefCell<Option<Glass>> = const { RefCell::new(None) }; // of the main thread
}
static TURN: AtomicU32 = AtomicU32::new(0); // of the thread that watches the windows: another one ends the one before

/// The visible windows below `app`, from the bottom. None while the app is minimized or hidden.
fn behind(app: HWND) -> Vec<Behind> {
    unsafe extern "system" fn each(w: HWND, to: LPARAM) -> BOOL {
        let (app, below, list) = &mut *(to.0 as *mut (HWND, bool, Vec<Behind>));
        let (mut r, mut cloaked) = (RECT::default(), 0u32);
        if w == *app {
            *below = true;
        } else if *below && IsWindowVisible(w).as_bool() && !IsIconic(w).as_bool() {
            // the live picture has only what is seen of the window: its rectangle has some pixels more, which nobody sees
            let _ = DwmGetWindowAttribute(w, DWMWA_EXTENDED_FRAME_BOUNDS, (&raw mut r).cast(), size_of::<RECT>() as u32);
            let _ = DwmGetWindowAttribute(w, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4); // on another desktop, or an app of the Store that sleeps
            if cloaked == 0 && r.right > r.left && r.bottom > r.top { list.push((w.0 as isize, r)) }
        }
        true.into()
    }
    let mut found = (app, false, vec![]);
    unsafe {
        if IsWindowVisible(app).as_bool() && !IsIconic(app).as_bool() {
            let _ = EnumWindows(Some(each), LPARAM(&raw mut found as isize));
        }
    }
    found.2.reverse();
    found.2
}

/// Keep every layer under transparent windows and the pixels the blur samples just outside the client.
fn in_view(sources: &[Behind], client: RECT) -> impl Iterator<Item = Behind> + Clone + '_ {
    const EDGE: i32 = (3.0 * BLUR) as i32;
    sources.iter().copied().filter(move |(_, r)| {
        client.left < client.right && client.top < client.bottom
            && r.left < client.right + EDGE && r.right > client.left - EDGE
            && r.top < client.bottom + EDGE && r.bottom > client.top - EDGE
    })
}

fn thumbnail(bounds: RECT, desktop: bool) -> DWM_THUMBNAIL_PROPERTIES {
    let size = RECT { left: 0, top: 0, right: bounds.right - bounds.left, bottom: bounds.bottom - bounds.top };
    // DWM may default to the primary monitor for a desktop spanning several displays.
    // Sample the entire virtual desktop 1:1. Its negative origin is applied by the visual.
    let source = if desktop { DWM_TNP_RECTSOURCE } else { 0 };
    DWM_THUMBNAIL_PROPERTIES {
        dwFlags: DWM_TNP_VISIBLE | DWM_TNP_RECTDESTINATION | DWM_TNP_OPACITY | source,
        rcSource: size, rcDestination: size, opacity: 255, fVisible: true.into(), ..Default::default()
    }
}

impl Glass {
    unsafe fn open(app: HWND, dark: bool) -> Result<Glass> {
        let live = GetProcAddress(LoadLibraryW(w!("dwmapi.dll"))?, PCSTR(147 as *const u8)).ok_or(windows::core::Error::from(E_NOTIMPL))?;
        let composer: IDCompositionDesktopDevice = DCompositionCreateDevice3(None)?;
        let on = composer.CreateTargetForHwnd(app, false)?; // under the page, which is a window inside this one
        let (top, root, scene) = (composer.CreateVisual()?, composer.CreateVisual()?, composer.CreateVisual()?);
        let effects = composer.cast::<IDCompositionDevice3>()?;
        let (blur, vivid, tone) = (effects.CreateGaussianBlurEffect()?, effects.CreateSaturationEffect()?, effects.CreateTableTransferEffect()?);
        blur.SetStandardDeviation2(BLUR)?;
        blur.SetBorderMode(D2D1_BORDER_MODE_HARD)?;
        tone.SetInput(0, &blur, 0)?;
        vivid.SetInput(0, &tone, 0)?;
        vivid.SetSaturation2(1.5)?; // what the curve takes from the colors
        root.AddVisual(&scene, false, None)?;
        root.SetEffect(&vivid)?;
        top.AddVisual(&root, false, None)?;
        on.SetRoot(&top)?;
        let mut glass = Glass { app, live: std::mem::transmute::<unsafe extern "system" fn() -> isize, LiveWindow>(live), composer, _on: on, tone, top, leaving: false, root, scene, sources: vec![], windows: vec![] };
        glass.color(dark)?;
        glass.place()?;
        glass.show(vec![(FindWindowW(w!("Progman"), None)?.0 as isize, RECT { left: 0, top: 0, right: 64, bottom: 64 })])?; // fails here if this Windows is another
        Ok(glass)
    }

    /// Holds back only what would hide the text: on the dark theme what is bright, on the light one what is dark. The rest stays as it is.
    unsafe fn color(&self, dark: bool) -> Result<()> {
        let table = curve(dark);
        self.tone.SetRedTable(&table)?;
        self.tone.SetGreenTable(&table)?;
        self.tone.SetBlueTable(&table)?;
        self.composer.Commit()
    }

    /// Comes over Mica, which is always there, or goes from it. Windows does it by itself.
    unsafe fn fade(&mut self, out: bool) -> Result<()> {
        let (from, by, t) = if out { (1.0, -1.0, FADE as f32) } else { (0.0, 1.0, FADE as f32) };
        let way = self.composer.CreateAnimation()?;
        way.AddCubic(0.0, from, 0.0, by * 3.0 / (t * t), by * -2.0 / (t * t * t))?; // slow at both ends
        way.End(FADE, from + by)?;
        self.top.cast::<IDCompositionVisual3>()?.SetOpacity(&way)?;
        self.leaving = out;
        self.composer.Commit()
    }

    unsafe fn add(&self, window: Behind) -> Result<Live> {
        let r = window.1;
        let source = HWND(window.0 as *mut c_void);
        let how = thumbnail(r, source == GetShellWindow());
        let (mut picture, mut id) = (std::ptr::null_mut(), 0);
        (self.live)(self.app, source, 2, &how, self.composer.as_raw(), &mut picture, &mut id).ok()?;
        let picture = IDCompositionVisual2::from_raw(picture);
        picture.SetOffsetX2(r.left as f32)?;
        picture.SetOffsetY2(r.top as f32)?;
        Ok(Live { window, picture, id })
    }

    /// Puts these windows in the picture, one over the other. The ones that stay as they were are kept.
    unsafe fn show(&mut self, now: Vec<Behind>) -> Result<()> {
        let mut before = std::mem::take(&mut self.windows);
        self.scene.RemoveAllVisuals()?;
        for window in now {
            let live = match before.iter().position(|l| l.window == window) {
                Some(i) => before.swap_remove(i),
                None => match self.add(window) { Ok(l) => l, Err(_) if !self.windows.is_empty() => continue, Err(e) => return Err(e) }, // it closed meanwhile
            };
            match self.windows.last() {
                Some(under) => self.scene.AddVisual(&live.picture, true, &under.picture)?,
                None => self.scene.AddVisual(&live.picture, false, None)?,
            }
            self.windows.push(live);
        }
        self.composer.Commit()
    }

    /// Keeps the picture where it is on the screen, whatever the window does over it.
    unsafe fn place(&self) -> Result<RECT> {
        let (mut r, mut at) = (RECT::default(), POINT::default());
        GetClientRect(self.app, &mut r)?;
        ClientToScreen(self.app, &mut at).ok()?;
        self.root.SetClip2(&D2D_RECT_F { left: 0.0, top: 0.0, right: r.right as f32, bottom: r.bottom as f32 })?;
        self.scene.SetOffsetX2(-at.x as f32)?;
        self.scene.SetOffsetY2(-at.y as f32)?;
        Ok(RECT { left: at.x, top: at.y, right: at.x + r.right, bottom: at.y + r.bottom })
    }

    /// Recheck the cached rectangles on the move itself, without waiting for the next window scan.
    unsafe fn follow(&mut self) -> Result<()> {
        let client = self.place()?;
        let visible = in_view(&self.sources, client);
        if visible.clone().eq(self.windows.iter().map(|l| l.window)) {
            return self.composer.Commit();
        }
        self.show(visible.collect())
    }
}

/// The brightness that comes out for each one that goes in, from 0 to 1.
fn curve(dark: bool) -> [f32; 17] {
    let hold = |x: f32| BRIGHTEST * (1.0 - (-1.4 * x).exp()) / (1.0 - (-1.4f32).exp()); // bent, or a dark window would be all black
    std::array::from_fn(|i| { let x = i as f32 / 16.0; if dark { hold(x) } else { 1.0 - hold(1.0 - x) } })
}

/// Turns it on, off, or to the other theme. False: this Windows does not have it. On the main thread, like `follow`.
pub fn set(handle: AppHandle, app: HWND, on: bool, dark: bool) -> bool {
    if on && GLASS.with_borrow(|g| g.as_ref().is_some_and(|g| !g.leaving && unsafe { g.color(dark) }.is_ok())) { return true }
    let turn = TURN.fetch_add(1, Relaxed) + 1;
    if !on {
        GLASS.with_borrow_mut(|g| if let Some(g) = g { let _ = unsafe { g.fade(true) }; });
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs_f64(FADE + 0.1));
            let _ = handle.run_on_main_thread(move || if TURN.load(Relaxed) == turn { GLASS.set(None) });
        });
        return true;
    }
    if GLASS.with_borrow(Option::is_none) {
        let trying = app_dir().join("glass"); // still there: the app died here last time, and it has to open
        if trying.exists() { return false }
        let _ = std::fs::write(&trying, "");
        let made = unsafe { Glass::open(app, dark) };
        let _ = std::fs::remove_file(&trying);
        match made {
            Ok(g) => GLASS.set(Some(g)),
            Err(e) => {
                crate::log(&format!("Glass: {e}"));
                return false;
            }
        }
    }
    GLASS.with_borrow_mut(|g| if let Some(g) = g { let _ = unsafe { g.color(dark).and_then(|_| g.fade(false)) }; });
    let app = app.0 as isize;
    std::thread::spawn(move || {
        let mut last = None;
        while TURN.load(Relaxed) == turn {
            let now = behind(HWND(app as *mut c_void));
            if last.as_ref() != Some(&now) {
                last = Some(now.clone());
                let _ = handle.run_on_main_thread(move || GLASS.with_borrow_mut(|g| if let Some(g) = g {
                    g.sources = now;
                    let _ = unsafe { g.follow() };
                }));
            }
            std::thread::sleep(Duration::from_millis(50)); // only for a window that opens, closes or moves behind: what is in them is always live
        }
    });
    true
}

/// The window moved, changed its size or came back.
pub fn follow() {
    GLASS.with(|g| {
        let Ok(mut g) = g.try_borrow_mut() else { return }; // it is being changed, and ends by following too
        if let Some(g) = g.as_mut() {
            if g.sources.is_empty() { g.sources = behind(g.app) }
            let _ = unsafe { g.follow() };
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moving_and_resizing_reselects_all_layers_in_order_from_the_same_scan() {
        let desktop = (1, RECT { left: -1080, top: -1111, right: 2560, bottom: 1449 });
        let left = (2, RECT { left: -1080, top: -900, right: 0, bottom: 500 });
        let right = (3, RECT { left: 0, top: 0, right: 2560, bottom: 1440 });
        let overlay = (4, left.1);
        let sources = [desktop, left, right, overlay];
        let client = RECT { left: -800, top: -500, right: -200, bottom: 300 };
        assert!(in_view(&sources, client).eq([desktop, left, overlay]));
        assert!(in_view(&sources, RECT { right: 400, ..client }).eq(sources));
        assert!(in_view(&sources, RECT { left: 100, top: 100, right: 600, bottom: 500 }).eq([desktop, right]));
        assert!(in_view(&sources, RECT::default()).next().is_none());
    }

    #[test]
    fn blur_samples_windows_just_outside_the_client() {
        let client = RECT { left: 0, top: 0, right: 400, bottom: 300 };
        let near = (1, RECT { left: 417, right: 600, ..client });
        let far = (2, RECT { top: 318, bottom: 500, ..client });
        assert!(in_view(&[near, far], client).eq([near]));
    }

    #[test]
    fn desktop_spans_the_portrait_display_above_and_left_of_the_primary() {
        let bounds = RECT { left: -1080, top: -1111, right: 2560, bottom: 1449 };
        let desktop = thumbnail(bounds, true);
        let (src, dst) = (desktop.rcSource, desktop.rcDestination);
        assert_ne!(desktop.dwFlags & DWM_TNP_RECTSOURCE, 0);
        assert_eq!(src, RECT { left: 0, top: 0, right: 3640, bottom: 2560 });
        assert_eq!(dst, src);
        assert_eq!(thumbnail(bounds, false).dwFlags & DWM_TNP_RECTSOURCE, 0);
    }

    #[test]
    fn only_what_hides_the_text_is_held_back() {
        let (dark, light) = (curve(true), curve(false));
        assert!(dark.is_sorted() && light.is_sorted());
        assert!(dark[0] == 0.0 && (dark[16] - 0.4).abs() < 1e-6 && dark[2] > 0.08, "{dark:?}"); // a plain 40% of a dark window would be black
        assert!((light[0] - 0.6).abs() < 1e-6 && light[16] == 1.0 && light[14] < 0.92, "{light:?}");
    }

    /// Whether this Windows still has the function without a name. In a window that never shows.
    #[test]
    #[ignore]
    fn real_glass() {
        unsafe {
            let app = CreateWindowExW(WS_EX_TOOLWINDOW, w!("Static"), None, WS_POPUP, 0, 0, 400, 300, None, None, None, None).unwrap();
            let made = Glass::open(app, true).and_then(|mut g| {
                g.fade(false)?;
                // Use the 64 x 64 desktop probe at the origin as a fixed source. No new scan between moves.
                g.sources = g.windows.iter().map(|l| l.window).collect();
                let first = g.windows.len();
                let flags = SWP_NOACTIVATE | SWP_NOZORDER;
                SetWindowPos(app, None, 400, 300, 400, 300, flags)?;
                g.follow()?;
                let away = g.windows.len();
                SetWindowPos(app, None, 0, 0, 500, 400, flags)?;
                g.follow()?;
                g.fade(true)?;
                Ok((first, away, g.windows.len()))
            });
            let _ = DestroyWindow(app);
            assert_eq!(made, Ok((1, 0, 1)));
        }
    }
}

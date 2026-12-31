//! Updates the app: the page asks for a newer version in the Releases of the project on GitHub when it opens, and only if
//! the person accepts this downloads its installer, checks it and installs it, once the app is idle.
use crate::config::{app_dir, base, err, Res};
use crate::{clips, downloads, log, tools, youtube, App};
use serde_json::{json, Value};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};

const REPO: Option<&str> = option_env!("CS2HL_REPO"); // see build.rs
const MINE: &str = env!("CARGO_PKG_VERSION");
const SETUP: &str = "CS2Highlights-Setup.exe";

/// "v2.10.0" is newer than "2.9.1".
fn newer(tag: &str, mine: &str) -> bool {
    let parts = |v: &str| v.trim_start_matches('v').split('.').map(str::parse::<u32>).collect::<Result<Vec<_>, _>>().ok().filter(|p| p.len() == 3);
    parts(tag).zip(parts(mine)).is_some_and(|(a, b)| a > b)
}

static WORKING: AtomicBool = AtomicBool::new(false);

/// The newer version there is and its release. Only looks: who decides is the person (`start`).
fn find() -> Res<Option<(String, Value)>> {
    let repo = REPO.ok_or(tr!("This copy of the app does not know where to look for updates.", "Esta cópia do app não sabe onde procurar atualizações."))?;
    let packaged = !cfg!(debug_assertions) && std::env::var_os("CS2HL_DATA").is_none() && std::env::current_exe().ok() == Some(base().join("CS2 Highlights.exe"));
    if !packaged {
        return Err(tr!("Only the installed app can update itself.", "Só o app instalado se atualiza.").into());
    }
    let release = tools::latest(repo).map_err(release_error)?;
    let tag = release["tag_name"].as_str().unwrap_or_default();
    Ok(newer(tag, MINE).then(|| (tag.trim_start_matches('v').into(), release.clone())))
}

fn release_error(error: String) -> String {
    // tools::curl wraps curl's HTTP diagnostic in the localized download error.
    if error.contains("returned error: 404") {
        tr!("GitHub found no public release. The repository may be private or have no published releases.",
            "O GitHub não encontrou uma versão pública. O repositório pode ser privado ou ainda não ter versões publicadas.").into()
    } else {
        error
    }
}

pub fn check() -> Res<Option<String>> {
    let found = find()?;
    if found.is_none() && !WORKING.load(Relaxed) {
        let _ = std::fs::remove_dir_all(app_dir().join("updates")); // the installer of this version did its job
    }
    Ok(found.map(|f| f.0))
}

/// The person said yes: downloads and installs, telling the page how it goes.
pub fn start(handle: AppHandle) {
    if WORKING.swap(true, Relaxed) {
        return;
    }
    std::thread::spawn(move || {
        let say = |state: &str, percent: u64| { let _ = handle.emit("update", json!({ "state": state, "percent": percent })); };
        if let Err(e) = update(&handle, &say) {
            log(&format!("Update: {e}"));
            say("failed", 0);
        }
        WORKING.store(false, Relaxed);
    });
}

// A demo recording owns busy. A game opened by the player does not.
fn reserve_install(busy: &AtomicBool, downloading: bool, uploading: bool) -> bool {
    !downloading && !uploading && !busy.swap(true, Relaxed)
}

fn update(handle: &AppHandle, say: &(dyn Fn(&str, u64) + Sync)) -> Res<()> {
    let (version, release) = find()?.ok_or("there is no newer version.")?;
    let dir = app_dir().join("updates");
    let (url, size, hash) = tools::pick(&release, SETUP, "").ok_or_else(|| format!("version {version} does not have the file {SETUP}."))?;
    std::fs::create_dir_all(&dir).map_err(err)?;
    let setup = dir.join(SETUP);
    if !setup.is_file() || tools::sha256(&setup)? != hash {
        tools::fetch(&url, size, &hash, &setup, &|done| say("downloading", 100 * done / size.max(1)))?;
    }
    let app = handle.state::<App>();
    let mut told = false;
    while !reserve_install(&app.busy, handle.state::<downloads::Downloads>().working() || handle.state::<crate::record::Record>().working(), handle.state::<youtube::Youtube>().working()) {
        if !std::mem::replace(&mut told, true) {
            say("waiting", 0);
        }
        std::thread::sleep(Duration::from_secs(3));
    }
    say("installing", 0); // `busy` stays on: nothing new starts
    std::thread::sleep(Duration::from_secs(4)); // to be read, and for what was just typed to be saved
    if let Err(e) = crate::record::finish(handle, crate::log) {
        app.busy.store(false, Relaxed);
        return Err(e);
    }
    handle.state::<clips::Clips>().finish();
    handle.state::<crate::replay::Preview>().stop();
    handle.state::<crate::replay::Replay>().finish();
    if let Err(e) = install(&setup, &base(), &dir.join("install.log")) {
        app.busy.store(false, Relaxed);
        return Err(e);
    }
    handle.exit(0);
    Ok(())
}

/// Over the folder this app runs from, wherever it is; the installer opens the app again.
fn install(setup: &Path, to: &Path, log: &Path) -> Res<()> {
    use std::os::windows::process::CommandExt;
    std::process::Command::new(setup)
        .args(["/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/NOCLOSEAPPLICATIONS", "/NORESTARTAPPLICATIONS", "/MERGETASKS=!desktopicon"])
        .raw_arg(format!("\"/DIR={}\" \"/LOG={}\"", to.display(), log.display()))
        .spawn().map(drop).map_err(|e| format!("could not open the installer: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_release_is_not_a_network_failure() {
        let missing = release_error("Download (curl: (22) The requested URL returned error: 404)".into());
        assert!(missing.starts_with("GitHub") || missing.starts_with("O GitHub"));
        for other in ["curl: (28) timed out after 404 ms", "curl: (22) The requested URL returned error: 503"] {
            assert_eq!(release_error(other.into()), other);
        }
    }

    #[test]
    fn install_waits_only_for_app_work() {
        let busy = AtomicBool::new(false);
        assert!(!reserve_install(&busy, true, false));
        assert!(!reserve_install(&busy, false, true));
        assert!(!busy.load(Relaxed));
        assert!(reserve_install(&busy, false, false));
        assert!(busy.load(Relaxed));
        assert!(!reserve_install(&busy, false, false));
    }

    /// The window of the installer has the colors of the app written again: they have to be the same.
    #[test]
    fn the_installer_has_the_colors_of_the_app() {
        let (css, iss) = (include_str!("../../src/styles.css"), include_str!("../../scripts/installer.iss"));
        let color = |line: &str, name: &str| line.split_once(&format!("{name}: #")).unwrap().1[..6].to_string();
        let accents: Vec<_> = css.lines().filter_map(|l| Some((l.strip_prefix("html[data-accent=")?.split_once(']')?.0, l))).collect();
        assert_eq!(accents.len(), 7); // and orange, which is not one of these
        for (name, line) in accents {
            let same = format!("'{name}': begin OnLight := '{}'; OnDark := '{}'; end;", color(line, "--on-light"), color(line, "--on-dark"));
            assert!(iss.contains(&same), "{same}");
        }
        assert!(css.contains("--accent: light-dark(#ff9500, #ff9f0a)") && iss.contains("OnLight := 'ff9500'; OnDark := 'ff9f0a'; Tint := 0;"));
        assert!(css.contains("--solid: light-dark(#f2f2f5, #1c1c1f)") && iss.contains("Rgb('f2f2f5')") && iss.contains("Rgb('1c1c1f')"));
    }

    #[test]
    fn only_a_higher_version_is_newer() {
        assert!(newer("v2.10.0", "2.9.1") && newer("3.0.0", "2.9.9") && newer("v2.1.1", "2.1.0"));
        assert!(!newer("v2.1.0", "2.1.0") && !newer("v2.0.9", "2.1.0") && !newer("beta", "2.1.0") && !newer("v3", "2.1.0") && !newer("v3.0.0-rc1", "2.1.0"));
    }
}

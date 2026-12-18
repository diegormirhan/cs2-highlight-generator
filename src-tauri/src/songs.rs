//! Songs for the videos: the list of NCS's site inside the app's window. Its terms allow downloads by people, not by
//! programs, so the buttons are the site's own; the app keeps the file, uses it, and writes the credit it asks for.
use crate::config::{app_dir, err, Res};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use tauri::webview::{DownloadEvent, WebviewBuilder};
use tauri::{AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, Rect, Url, WebviewUrl};

const SITE: &str = "https://ncs.io/";
const AUDIO: [&str; 5] = ["mp3", "wav", "m4a", "flac", "ogg"];

fn folder() -> PathBuf {
    app_dir().join("musicas")
}

/// Where the site's file goes (the browser already made its name safe). None for what is not a song.
fn target(suggested: &Path) -> Option<PathBuf> {
    let ext = suggested.extension()?.to_str()?.to_lowercase();
    AUDIO.contains(&ext.as_str()).then(|| folder().join(format!("{}.{ext}", suggested.file_stem().unwrap_or_default().to_string_lossy())))
}

/// NCS's own wording. `url` is the download (/api/download/<song>), or the page of the song.
fn ncs_credit(file: &Path, url: &str) -> String {
    let name = file.file_stem().unwrap_or_default().to_string_lossy();
    let song = name.split(" [NCS").next().unwrap_or_default().trim();
    let id = url.split(['?', '#']).next().unwrap_or_default().trim_end_matches('/').rsplit('/').next().unwrap_or_default();
    format!("Song: {song}\nMusic provided by NoCopyrightSounds\nFree Download/Stream: {SITE}{id}\n@nocopyrightsounds #ncs")
}

/// Place of the list in the window, in CSS pixels.
#[derive(Clone, Copy, Deserialize)]
pub struct Area { x: f64, y: f64, w: f64, h: f64 }

impl Area {
    fn rect(self) -> Rect {
        Rect { position: LogicalPosition::new(self.x, self.y).into(), size: LogicalSize::new(self.w, self.h).into() }
    }
}

/// What the interface hears as "song".
#[derive(Clone, Default, Serialize)]
struct Song { file: Option<PathBuf>, problem: Option<String> } // both empty = downloading

/// Shows `page` of the site over the window at `area`.
pub fn open(handle: &AppHandle, page: &str, area: Area) -> Res<()> {
    let url: Url = format!("{SITE}{page}").parse().map_err(err)?;
    if let Some(w) = handle.get_webview("music") {
        return w.navigate(url).map_err(err);
    }
    std::fs::create_dir_all(folder()).map_err(err)?;
    let app = handle.clone();
    let say = move |s: Song| drop(app.emit("song", s));
    let style = serde_json::to_string(&include_str!("ncs.css").replace("\"USE\"", tr!("\"Use\"", "\"Usar\"")).replace("\"SIGN IN\"", tr!("\"Sign in to NCS\"", "\"Entrar na NCS\""))).map_err(err)?;
    // The sign-in pages (Google, Spotify…) open here too, as they are.
    let view = WebviewBuilder::new("music", WebviewUrl::External(url))
        .initialization_script(format!("if(location.hostname==='ncs.io'){{const s=new CSSStyleSheet();s.replaceSync({style});document.adoptedStyleSheets=[...document.adoptedStyleSheets,s]}}"))
        .on_download(move |view, event| {
            match event {
                DownloadEvent::Requested { url, destination } => {
                    let Some(file) = target(destination) else {
                        say(Song { problem: Some(t!("NCS gave a file that is not music: {}", "A NCS entregou um arquivo que não é música: {}", destination.display())), ..Default::default() });
                        return false;
                    };
                    let from = if url.path().contains("/download/") { Some(url) } else { view.url().ok() };
                    let _ = std::fs::write(file.with_extension("txt"), ncs_credit(&file, from.as_ref().map_or("", |u| u.as_str())));
                    *destination = file;
                    say(Song::default());
                }
                DownloadEvent::Finished { path: Some(path), success: true, .. } => say(Song { file: Some(path), problem: None }),
                _ => say(Song { problem: Some(tr!("The song did not download. Try again.", "A música não baixou. Tente de novo.").into()), file: None }),
            }
            true
        });
    let rect = area.rect();
    handle.get_window("main").ok_or(tr!("The app's window is not open.", "A janela do app não está aberta."))?.add_child(view, rect.position, rect.size).map_err(err)?;
    Ok(())
}

pub fn place(handle: &AppHandle, area: Area) -> Res<()> {
    handle.get_webview("music").map_or(Ok(()), |w| w.set_bounds(area.rect()).map_err(err))
}

pub fn close(handle: &AppHandle) -> Res<()> {
    handle.get_webview("music").map_or(Ok(()), |w| w.close().map_err(err))
}

/// What the description says about `music`: its name and, for a song of NCS, the credit they ask for.
pub fn credit(music: &str) -> String {
    let path = Path::new(music);
    let Some(name) = path.file_stem() else { return String::new() };
    let asked = path.starts_with(folder()).then(|| std::fs::read_to_string(path.with_extension("txt")).ok()).flatten();
    asked.unwrap_or_else(|| format!("Song: {}", name.to_string_lossy()))
}

/// The song from NCS with this credit, if it is still here.
pub fn by_credit(credit: &str) -> Option<PathBuf> {
    let songs = std::fs::read_dir(folder()).ok()?.flatten().map(|e| e.path()).filter(|p| target(p).is_some());
    songs.into_iter().find(|p| std::fs::read_to_string(p.with_extension("txt")).is_ok_and(|t| t == credit))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_and_credit() {
        let f = target(Path::new(r"C:\Users\me\Downloads\Amilo - Six Stars [NCS Release].MP3")).unwrap();
        assert!(f.starts_with(folder()) && f.ends_with("Amilo - Six Stars [NCS Release].mp3"));
        assert!(target(Path::new(r"C:\x\setup.exe")).is_none());
        let c = ncs_credit(&f, "https://ncs.io/api/download/sixstars?x=1");
        assert!(c.starts_with("Song: Amilo - Six Stars\nMusic provided by NoCopyrightSounds\nFree Download/Stream: https://ncs.io/sixstars\n"));
        assert_eq!((credit(r"C:\Users\me\Artist - Song.mp3"), credit("")), ("Song: Artist - Song".into(), String::new()));
    }
}

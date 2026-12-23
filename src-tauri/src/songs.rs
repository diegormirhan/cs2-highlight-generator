//! Songs for the videos: YouTube Music and NCS inside the app's window. Of YouTube Music, downloads.rs brings the chosen one. NCS's
//! terms allow downloads by people, not by programs, so there the button is the site's own; the app keeps the file and writes the credit.
use crate::config::{app_dir, err, Res};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;
use tauri::webview::{DownloadEvent, WebviewBuilder};
use tauri::{AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, Rect, Url, WebviewUrl};

const AUDIO: [&str; 5] = ["mp3", "wav", "m4a", "flac", "ogg"];
/// What has no use here: casting to a TV and the offers of the paid plan.
const STYLE: &str = "if(location.hostname==='music.youtube.com'){const s=new CSSStyleSheet();s.replaceSync('ytmusic-cast-button,ytmusic-mealbar-promo-renderer,ytmusic-guide-signin-promo-renderer{display:none!important}*{scrollbar-width:thin!important;scrollbar-color:#5a5a5e transparent!important}ytmusic-chip-cloud-renderer *{scrollbar-width:none!important}');document.adoptedStyleSheets=[...document.adoptedStyleSheets,s]}";
/// The song in the player, playing or paused.
const PLAYING: &str = "(() => { const v = document.getElementById('movie_player')?.getPlayerResponse?.()?.videoDetails; return v ? [v.videoId, v.title, v.author] : null })()";

/// The songs of NCS, each with its credit in a .txt beside it.
fn folder() -> PathBuf {
    app_dir().join("musicas")
}

/// Where NCS's file goes (the browser already made its name safe). None for what is not a song.
fn target(suggested: &Path) -> Option<PathBuf> {
    let ext = suggested.extension()?.to_str()?.to_lowercase();
    AUDIO.contains(&ext.as_str()).then(|| folder().join(format!("{}.{ext}", suggested.file_stem().unwrap_or_default().to_string_lossy())))
}

/// NCS's own wording. `url` is the link of the button (/api/download/<song>).
fn ncs_credit(file: &Path, url: &str) -> String {
    let name = file.file_stem().unwrap_or_default().to_string_lossy();
    let song = name.split(" [NCS").next().unwrap_or_default().trim();
    let id = url.split(['?', '#']).next().unwrap_or_default().trim_end_matches('/').rsplit('/').next().unwrap_or_default();
    format!("Song: {song}\nMusic provided by NoCopyrightSounds\nFree Download/Stream: https://ncs.io/{id}\n@nocopyrightsounds #ncs")
}

/// Place of the site in the window, in CSS pixels.
#[derive(Clone, Copy, Deserialize)]
pub struct Area { x: f64, y: f64, w: f64, h: f64 }

impl Area {
    fn rect(self) -> Rect {
        Rect { position: LogicalPosition::new(self.x, self.y).into(), size: LogicalSize::new(self.w, self.h).into() }
    }
}

/// What the interface hears as "song", from NCS.
#[derive(Clone, Default, Serialize)]
struct Song { file: Option<PathBuf>, problem: Option<String> } // both empty = downloading

/// Shows `page`, of one of the sites, over the window at `area`. The sign-in pages (Google, Spotify…) open here too, as they are.
pub fn open(handle: &AppHandle, page: &str, area: Area) -> Res<()> {
    let url: Url = page.parse().map_err(err)?;
    if let Some(w) = handle.get_webview("music") {
        place(handle, area)?; // NCS has a row more above it
        return w.navigate(url).map_err(err);
    }
    std::fs::create_dir_all(folder()).map_err(err)?;
    let app = handle.clone();
    let say = move |s: Song| drop(app.emit("song", s));
    let style = serde_json::to_string(&include_str!("ncs.css").replace("\"USE\"", tr!("\"Use\"", "\"Usar\"")).replace("\"SIGN IN\"", tr!("\"Sign in to NCS\"", "\"Entrar na NCS\""))).map_err(err)?;
    // The link of the button names the song, and the file comes from another address.
    let button = Arc::new(Mutex::new(String::new()));
    let clicked = button.clone();
    let view = WebviewBuilder::new("music", WebviewUrl::External(url))
        .on_navigation(move |url| {
            if url.path().contains("/download/") { *clicked.lock().unwrap() = url.to_string() }
            true
        })
        .initialization_script(STYLE)
        .initialization_script(format!("if(location.hostname==='ncs.io'){{const s=new CSSStyleSheet();s.replaceSync({style});document.adoptedStyleSheets=[...document.adoptedStyleSheets,s]}}"))
        .on_download(move |_, event| {
            match event {
                DownloadEvent::Requested { destination, .. } => {
                    let Some(file) = target(destination) else {
                        say(Song { problem: Some(t!("The site gave a file that is not music: {}", "O site entregou um arquivo que não é música: {}", destination.display())), ..Default::default() });
                        return false;
                    };
                    let _ = std::fs::write(file.with_extension("txt"), ncs_credit(&file, &button.lock().unwrap()));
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

/// Address and name of the song in the player.
pub fn playing(handle: &AppHandle) -> Res<(String, String)> {
    let (tx, rx) = mpsc::channel();
    if let Some(w) = handle.get_webview("music") {
        w.eval_with_callback(PLAYING, move |answer| drop(tx.send(answer))).map_err(err)?;
    }
    rx.recv_timeout(Duration::from_secs(5)).ok().and_then(|a| chosen(&a)).ok_or(tr!("Play a song first.", "Toque uma música primeiro.").into())
}

/// The page is not ours: its id only goes on if it looks like one.
fn chosen(answer: &str) -> Option<(String, String)> {
    let [id, title, author]: [String; 3] = serde_json::from_str(answer).ok()?;
    let author = author.trim_end_matches(" - Topic");
    let known = author.is_empty() || title.to_lowercase().contains(&author.to_lowercase());
    (id.len() == 11 && id.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c)))
        .then(|| (format!("https://www.youtube.com/watch?v={id}"), if known { title } else { format!("{author} - {title}") }))
}

/// What the description says about `music`: its name or, for a song of NCS, the credit they ask for.
pub fn credit(music: &str) -> String {
    let path = Path::new(music);
    let Some(name) = path.file_stem() else { return String::new() };
    let asked = path.starts_with(folder()).then(|| std::fs::read_to_string(path.with_extension("txt")).ok()).flatten();
    asked.unwrap_or_else(|| format!("Song: {}", name.to_string_lossy()))
}

/// The song of NCS with this credit, if it is still here.
pub fn by_credit(credit: &str) -> Option<PathBuf> {
    let songs = std::fs::read_dir(folder()).ok()?.flatten().map(|e| e.path()).filter(|p| target(p).is_some());
    songs.into_iter().find(|p| std::fs::read_to_string(p.with_extension("txt")).is_ok_and(|t| t == credit))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_of_ncs() {
        let f = target(Path::new(r"C:\Users\me\Downloads\Amilo - Six Stars [NCS Release].MP3")).unwrap();
        assert!(f.starts_with(folder()) && f.ends_with("Amilo - Six Stars [NCS Release].mp3"));
        assert!(target(Path::new(r"C:\x\setup.exe")).is_none());
        let c = ncs_credit(&f, "https://ncs.io/api/download/sixstars?x=1");
        assert!(c.starts_with("Song: Amilo - Six Stars\nMusic provided by NoCopyrightSounds\nFree Download/Stream: https://ncs.io/sixstars\n"));
    }

    #[test]
    fn chosen_song_and_credit() {
        let of = |id: &str, title: &str, author: &str| chosen(&serde_json::json!([id, title, author]).to_string());
        assert_eq!(of("TI9w3sLjrqo", "On & On", "Cartoon - Topic").unwrap(), ("https://www.youtube.com/watch?v=TI9w3sLjrqo".into(), "Cartoon - On & On".into()));
        assert_eq!(of("TI9w3sLjrqo", "CARTOON - On & On", "Cartoon").unwrap().1, "CARTOON - On & On");
        assert!(of("x&list=12345", "a", "b").is_none() && of("", "a", "b").is_none() && chosen("null").is_none());
        assert_eq!((credit(r"C:\Users\me\Artist - Song.mp3"), credit("")), ("Song: Artist - Song".into(), String::new()));
    }
}

//! "Download music": songs and videos from the sites yt-dlp knows, as MP3 or MP4. Of a song of Spotify only the name is
//! read, and the sound is the one of YouTube.
use crate::accounts;
use crate::config::{err, Res, Settings};
use crate::post::{args, command};
use crate::tools;
use regex::Regex;
use serde::Serialize;
use serde_json::Value;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager};

#[derive(Clone, Serialize)]
pub struct Media { url: String, title: String, author: String, seconds: f64, heights: Vec<u32> }

#[derive(Clone, Default, Serialize)]
pub struct Download {
    id: u32,
    title: String,
    format: String, // "MP3 · 320 kbps"
    state: &'static str, // "waiting" | "running" | "done" | "error"
    percent: f64,
    path: String,
    error: String,
    #[serde(skip)]
    pid: u32,
}

#[derive(Default)]
pub struct Downloads { all: Mutex<Vec<Download>>, turn: Mutex<()> }

impl Downloads {
    pub fn list(&self) -> Vec<Download> {
        self.all.lock().unwrap().clone()
    }
}

/// Only pages: never an option of yt-dlp, a file of this PC or a search.
fn page(url: &str) -> Res<String> {
    let url = url.trim();
    let ok = tauri::Url::parse(url).is_ok_and(|u| ["http", "https"].contains(&u.scheme()) && u.host_str().is_some_and(|h| h.contains('.')));
    if ok { Ok(url.into()) } else { Err(tr!("Paste the full address of the page, starting with https://", "Cole o endereço completo da página, começando com https://").into()) }
}

fn ytdlp(cookies: Option<&Path>) -> Res<Command> {
    let exe = tools::program("ytdlp", "yt-dlp.exe").ok_or(tr!("yt-dlp is not installed. Install it in Settings > Dependencies.", "O yt-dlp não está instalado. Instale em Ajustes > Dependências."))?;
    let mut c = command(&exe);
    tools::path_for(&mut c);
    c.args(["--ignore-config", "--no-playlist", "--encoding", "utf-8", "--no-colors"]);
    if let Some(path) = cookies { c.args(["--cookies", &path.to_string_lossy()]); }
    Ok(c)
}

/// What yt-dlp complains about, in words that help.
fn explain(log: &str) -> String {
    let line = log.lines().rev().find(|l| l.starts_with("ERROR")).unwrap_or("").trim_start_matches("ERROR:").trim();
    let has = |words: &[&str]| words.iter().any(|w| log.contains(w));
    let why = if has(&["Unsupported URL"]) { tr!("That site is not supported.", "Esse site não é aceito.") }
        else if has(&["Private video", "Video unavailable", "removed"]) { tr!("That video is private or no longer exists.", "Esse vídeo é privado ou não existe mais.") }
        else if has(&["not a bot"]) { tr!("YouTube refused this download for now: too many in a row, usually. Sign in to YouTube for yt-dlp in Settings > Accounts, or wait a while and try again.", "O YouTube recusou este download por enquanto, em geral por muitos seguidos. Entre no YouTube para yt-dlp em Ajustes > Contas, ou espere um pouco e tente de novo.") }
        else if has(&["Sign in", "login", "cookies"]) { tr!("That video only opens when signed in on the site.", "Esse vídeo só abre com login no site.") }
        else if has(&["getaddrinfo", "timed out", "Unable to connect"]) { tr!("Could not open the page. Check your internet.", "Não consegui abrir a página. Confira a internet.") }
        else { tr!("Could not download it. If other videos fail too, update yt-dlp in Settings > Dependencies.", "Não deu para baixar. Se outros vídeos também falham, atualize o yt-dlp em Ajustes > Dependências.") };
    if line.is_empty() || has(&["not a bot"]) { why.into() } else { format!("{why} ({})", line.chars().take(160).collect::<String>()) }
}

fn ask(args: &[&str], what: &str, cookies: Option<&Path>) -> Res<Value> {
    let o = ytdlp(cookies)?.args(args).args(["--", what]).output().map_err(err)?;
    if !o.status.success() {
        return Err(explain(&String::from_utf8_lossy(&o.stderr)));
    }
    serde_json::from_slice(&o.stdout).map_err(err)
}

pub fn info(url: &str, cookies: Option<&Path>) -> Res<Media> {
    let url = page(url)?;
    let Some(track) = track(&url)? else { return media(&ask(&["-J"], &url, cookies)?, url) };
    let html = tools::curl(&["--max-time", "20", &format!("https://open.spotify.com/track/{track}")])?;
    let (song, seconds) = song(&String::from_utf8_lossy(&html)).ok_or(tr!("Spotify did not say the name of that song.", "O Spotify não disse o nome dessa música."))?;
    let url = closest(&ask(&["-J", "--flat-playlist"], &format!("ytsearch5:{song}"), cookies)?, seconds).ok_or(t!("YouTube does not have {song}.", "O YouTube não tem {song}."))?;
    let url = page(&url)?;
    let m = media(&ask(&["-J"], &url, cookies)?, url)?;
    Ok(Media { author: format!("YouTube: {} · {}", m.title, m.author), title: song, ..m })
}

/// The id of the song in a link of Spotify; None: a link of another site.
fn track(url: &str) -> Res<Option<String>> {
    let host = tauri::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default();
    if !["spotify.com", "spotify.link"].iter().any(|s| host == *s || host.ends_with(&format!(".{s}"))) { return Ok(None) }
    let id = Regex::new(r"/track/([A-Za-z0-9]{22})\b").unwrap().captures(url).map(|c| c[1].to_string());
    id.map(Some).ok_or(tr!("Paste the link of one song of Spotify, the one with /track/. Playlists and albums are not accepted.", "Cole o link de uma música do Spotify, o que tem /track/. Playlist e álbum não são aceitos.").into())
}

/// "Artist - Song" and the seconds, from what the page of a song of Spotify tells the sites that show its link.
fn song(html: &str) -> Option<(String, f64)> {
    let meta = |name: &str| {
        let c = Regex::new(&format!(r#"<meta (?:property|name)="{name}" content="([^"]*)""#)).unwrap().captures(html)?;
        let text = [("&quot;", "\""), ("&#x27;", "'"), ("&#39;", "'"), ("&lt;", "<"), ("&gt;", ">"), ("&amp;", "&")].iter().fold(c[1].to_string(), |t, (a, b)| t.replace(a, b));
        Some(text).filter(|t| !t.is_empty())
    };
    Some((format!("{} - {}", meta("music:musician_description")?, meta("og:title")?), meta("music:duration").and_then(|s| s.parse().ok()).unwrap_or(0.0)))
}

/// The first video of a search as long as the song, which one with an intro or of a show is not; else the first of all.
fn closest(found: &Value, seconds: f64) -> Option<String> {
    let all: Vec<&Value> = found["entries"].as_array()?.iter().filter(|v| v["url"].is_string()).collect();
    let same = all.iter().find(|v| v["duration"].as_f64().is_some_and(|d| (d - seconds).abs() < 4.0));
    Some(same.or(all.first())?["url"].as_str()?.into())
}

fn media(v: &Value, url: String) -> Res<Media> {
    if v["_type"] == "playlist" {
        return Err(tr!("That address is of a list. Open one of its videos and paste that address.", "Esse endereço é de uma lista. Abra um vídeo dela e cole o endereço dele.").into());
    }
    let text = |keys: [&str; 3]| keys.iter().find_map(|k| v[*k].as_str()).unwrap_or_default().to_string();
    let mut heights: Vec<u32> = v["formats"].as_array().into_iter().flatten()
        .filter(|f| f["vcodec"].as_str().is_some_and(|c| c != "none")).filter_map(|f| f["height"].as_u64()).map(|h| h as u32).filter(|h| *h >= 144).collect();
    heights.sort_by(|a, b| b.cmp(a));
    heights.dedup();
    Ok(Media { url, title: text(["title", "id", "id"]), author: text(["artist", "uploader", "channel"]), seconds: v["duration"].as_f64().unwrap_or(0.0), heights })
}

/// `name`: of the MP3, which becomes the credit of the song in the description.
/// `quality`: kbps of an MP3, or the height of an MP4 (0 = the best there is).
fn options(video: bool, quality: u32, folder: &Path, name: &str) -> Vec<String> {
    let mut a = args![
        "--windows-filenames", "--no-mtime", "--newline", "--progress", "--progress-template",
        "download:HL %(progress.downloaded_bytes)s %(progress.total_bytes,progress.total_bytes_estimate)s",
        "--print", "after_move:FILE %(filepath)s", "-P", folder.display()
    ];
    a.extend(if video {
        let size = if quality == 0 { "res".into() } else { format!("res:{quality}") };
        // of the same size, what Windows and the editors open without more programs
        args!["-f", "bv*+ba/b", "-S", format!("{size},fps,vcodec:h264,acodec:aac"), "--merge-output-format", "mp4", "--remux-video", "mp4", "-o", "%(title).150B [%(height)sp].%(ext)s"]
    } else {
        args!["-f", "ba/b", "-x", "--audio-format", "mp3", "--audio-quality", format!("{quality}K"), "--embed-metadata", "-o", format!("{}.%(ext)s", file_name(name))]
    });
    a
}

/// `title` as a file, and as text in a template of yt-dlp.
fn file_name(title: &str) -> String {
    let name: String = title.chars().map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { ' ' } else { c }).take(120).collect();
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ").replace('%', "%%");
    if name.trim_matches('.').is_empty() { "%(title).150B".into() } else { name }
}

/// How much of it came, from one of the lines asked for above.
fn percent(line: &str) -> Option<f64> {
    let mut n = line.strip_prefix("HL ")?.split(' ').map(|n| n.parse::<f64>().ok());
    let (done, total) = (n.next()??, n.next()??);
    Some((100.0 * done / total.max(1.0)).clamp(0.0, 100.0))
}

pub fn start(handle: &AppHandle, url: String, title: String, video: bool, quality: u32) -> Res<u32> {
    let url = page(&url)?;
    let folder = PathBuf::from(Settings::load().download_dir);
    std::fs::create_dir_all(&folder).map_err(|e| t!("Could not use the folder {}: {e}", "Não consegui usar a pasta {}: {e}", folder.display()))?;
    let cookies = accounts::youtube_cookies_file(handle);
    let mut c = ytdlp(cookies.as_deref())?;
    c.args(options(video, quality, &folder, &title)).args(["--", &url]).stdout(Stdio::piped()).stderr(Stdio::piped());
    let state = handle.state::<Downloads>();
    let id = {
        let mut all = state.all.lock().unwrap();
        let id = all.iter().map(|d| d.id).max().unwrap_or(0) + 1;
        let format = match (video, quality) { (true, 0) => tr!("MP4 · best quality", "MP4 · melhor qualidade").into(), (true, q) => format!("MP4 · {q}p"), (false, q) => format!("MP3 · {q} kbps") };
        all.insert(0, Download { id, title, format, state: "waiting", ..Default::default() });
        id
    };
    let handle = handle.clone();
    std::thread::spawn(move || {
        let state = handle.state::<Downloads>();
        tell(&handle);
        let _turn = state.turn.lock().unwrap_or_else(|e| e.into_inner()); // one at a time
        // `change` is false when the user took it off the list
        let change = |f: &dyn Fn(&mut Download)| {
            let there = state.all.lock().unwrap().iter_mut().find(|d| d.id == id).map(f).is_some();
            tell(&handle);
            there
        };
        if !change(&|d| d.state = "running") {
            return;
        }
        match fetch(c, &|pid| change(&|d| d.pid = pid), &|p| { change(&|d| d.percent = p); }) {
            Ok(path) => change(&|d| (d.state, d.percent, d.path, d.pid) = ("done", 100.0, path.clone(), 0)),
            Err(e) => change(&|d| (d.state, d.error, d.pid) = ("error", e.clone(), 0)),
        };
    });
    Ok(id)
}

/// Runs yt-dlp; returns the file it made. `began(pid)`: whether it should go on.
fn fetch(mut c: Command, began: &dyn Fn(u32) -> bool, progress: &dyn Fn(f64)) -> Res<String> {
    let mut p = c.spawn().map_err(err)?;
    if !began(p.id()) {
        stop(p.id());
    }
    let mut errors = p.stderr.take().unwrap();
    let errors = std::thread::spawn(move || { let mut b = vec![]; let _ = errors.read_to_end(&mut b); String::from_utf8_lossy(&b).into_owned() });
    let (mut file, mut last) = (String::new(), -1.0);
    for line in BufReader::new(p.stdout.take().unwrap()).split(b'\n').map_while(Result::ok) {
        let line = String::from_utf8_lossy(&line).trim_end().to_string();
        if let Some(f) = line.strip_prefix("FILE ") {
            file = f.into();
        } else if let Some(now) = percent(&line).filter(|n| (n - last).abs() >= 1.0) {
            last = now;
            progress(now);
        }
    }
    let (ok, log) = (p.wait().map_err(err)?.success(), errors.join().unwrap_or_default());
    if ok && Path::new(&file).is_file() { Ok(file) } else { Err(explain(&log)) }
}

impl Downloads {
    pub fn working(&self) -> bool {
        self.all.lock().unwrap().iter().any(|d| ["waiting", "running"].contains(&d.state))
    }
}

fn tell(handle: &AppHandle) {
    let _ = handle.emit("downloads", handle.state::<Downloads>().list());
}

/// yt-dlp and the programs it started.
fn stop(pid: u32) {
    let _ = command(Path::new(r"C:\Windows\System32\taskkill.exe")).args(["/T", "/F", "/PID", &pid.to_string()]).stdout(Stdio::null()).stderr(Stdio::null()).status();
}

pub fn remove(handle: &AppHandle, id: u32) {
    let state = handle.state::<Downloads>();
    let gone = { let mut all = state.all.lock().unwrap(); all.iter().position(|d| d.id == id).map(|i| all.remove(i)) };
    if let Some(d) = gone.filter(|d| d.pid > 0) {
        stop(d.pid);
    }
    tell(handle);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_formats_and_progress() {
        assert!(page(" https://www.youtube.com/watch?v=x ").is_ok());
        for bad in ["--exec calc", "file:///C:/x", "C:\\x.mp4", "ytsearch:abc", "http://localhost/x", ""] { assert!(page(bad).is_err(), "{bad}") }
        let a = |video, q| options(video, q, Path::new("C:/m"), "T").join(" ");
        assert!(a(false, 320).contains("--audio-format mp3 --audio-quality 320K") && a(true, 1080).contains("res:1080,fps") && a(true, 0).contains("-S res,fps"));
        assert_eq!((file_name("AC/DC: 100% \"Live\"").as_str(), file_name("..").as_str()), ("AC DC 100%% Live", "%(title).150B"));
        assert_eq!((percent("HL 50 200"), percent("HL 5 NA"), percent("[x] y")), (Some(25.0), None, None));
        let v = serde_json::json!({ "title": "T", "uploader": "U", "duration": 61, "formats": [{ "vcodec": "none", "height": 1 }, { "vcodec": "av1", "height": 720 }, { "vcodec": "h", "height": 1080 }, { "vcodec": "h", "height": 720 }] });
        let m = media(&v, String::new()).unwrap();
        assert_eq!((m.title.as_str(), m.author.as_str(), m.heights), ("T", "U", vec![1080, 720]));
        assert!(media(&serde_json::json!({ "_type": "playlist" }), String::new()).is_err());
        assert!(explain("ERROR: [x] Private video. Sign in").starts_with("That video is private"));
        assert!(explain("ERROR: [x] Sign in to confirm you're not a bot. Use --cookies").starts_with("YouTube refused"));
    }

    #[test]
    fn songs_of_spotify() {
        let id = "4PTG3Z6ehGkBFwjybzWkR8";
        for url in [format!("https://open.spotify.com/track/{id}"), format!("https://open.spotify.com/intl-pt/track/{id}?si=0123456789abcdef")] { assert_eq!(track(&url).unwrap().as_deref(), Some(id)) }
        for url in ["https://www.youtube.com/watch?v=x", "https://notspotify.com/track/4PTG3Z6ehGkBFwjybzWkR8"] { assert_eq!(track(url).unwrap(), None) }
        for url in ["https://open.spotify.com/playlist/37i9dQZF1DXcBWIGoYBM5M", "https://spotify.link/abc"] { assert!(track(url).is_err()) }
        let html = r#"<meta property="og:title" content="Don&#x27;t Stop &amp; Go"/><meta name="music:duration" content="214"/><meta name="music:musician_description" content="A, B"/>"#;
        assert_eq!(song(html), Some(("A, B - Don't Stop & Go".into(), 214.0)));
        assert_eq!(song("<html>"), None);
        let found = serde_json::json!({ "entries": [{ "url": "clip", "duration": 260.0 }, { "url": "same", "duration": 213.0 }, { "url": "live", "duration": null }] });
        assert_eq!((closest(&found, 214.0).as_deref(), closest(&found, 0.0).as_deref(), closest(&serde_json::json!({ "entries": [] }), 1.0)), (Some("same"), Some("clip"), None));
    }

    /// What Spotify says of a song, without going to YouTube: URL=<link> cargo test real_spotify -- --ignored --nocapture
    #[test]
    #[ignore]
    fn real_spotify() {
        let id = track(&std::env::var("URL").unwrap()).unwrap().unwrap();
        eprintln!("{:?}", song(&String::from_utf8_lossy(&tools::curl(&[&format!("https://open.spotify.com/track/{id}")]).unwrap())));
    }

    /// A real one: URL=<page> OUT=<folder> [VIDEO=360] cargo test real_download -- --ignored --nocapture
    #[test]
    #[ignore]
    fn real_download() {
        let url = std::env::var("URL").unwrap();
        let m = info(&url, None).unwrap();
        eprintln!("{} | {} | {} s | {:?}", m.title, m.author, m.seconds, m.heights);
        let mut c = ytdlp(None).unwrap();
        let height = std::env::var("VIDEO").ok().and_then(|v| v.parse().ok());
        c.args(options(height.is_some(), height.unwrap_or(320), Path::new(&std::env::var("OUT").unwrap()), &m.title)).args(["--", &url]).stdout(Stdio::piped()).stderr(Stdio::piped());
        eprintln!("{}", fetch(c, &|_| true, &|p| eprint!("{p:.0}% ")).unwrap());
    }
}

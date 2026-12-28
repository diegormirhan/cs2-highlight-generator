//! Saved videos: what to paste into YouTube Studio when publishing by hand (title, description, tags, thumbnail).
//!
//! Every generated final video shows up on its own (`sync` scans the output folder); each one has a small
//! summary next to it (same name, .json; older runs: highlights.json) so the texts can be suggested later. The list lives in
//! %APPDATA%\CS2HighlightGenerator\videos_salvos.json, one entry per video file (same format as the Python version).
use crate::config::{app_dir, err, Res};
use crate::demo::Info;
use crate::plan::{self, Kind};
use chrono::{DateTime, Local};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};

pub const META: &str = "highlights.json";
const STAMP: &str = "%Y-%m-%d %H:%M";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Entry {
    pub video: String,
    pub title: String,
    pub description: String,
    pub tags: Vec<String>,
    pub thumbnail: String, // once saved by the user: a copy next to the video (redrawing thumbnails won't change it)
    pub saved: String,     // "YYYY-MM-DD HH:MM"
    pub published: bool,
    pub youtube_id: String,
    pub publish_at: Option<String>, // UTC, only after YouTube accepts a scheduled upload
    pub hidden: bool, // removed from the list: kept so the folder scan doesn't bring it back
    pub auto: bool,   // listed by the folder scan and never saved by the user: its texts follow the suggestions
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Meta {
    pub player: String,
    pub map: String,
    pub kills: usize,
    pub hs: usize,
    pub multi: serde_json::Map<String, serde_json::Value>, // {"ACE": 1, "3K": 2}
    pub clutches: usize,
    pub credit: String, // of the music
    pub demos: Vec<PathBuf>, // of the matches; none = older runs
    pub music: String,
}

#[derive(Serialize)]
pub struct Texts {
    pub titles: Vec<String>, // best first
    pub description: String,
    pub tags: Vec<String>,
}

/// Me for meus_highlights.mp4 or meus_highlights_2.mp4 (a later run of the same demo); None if not a final video.
pub fn kind_of(video: &Path) -> Option<Kind> {
    let name = video.file_name()?.to_string_lossy();
    static VIDEO: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| Regex::new(r"^(meus_highlights|pov_vitimas|partida_inteira|short)(_\d+)?\.mp4$").unwrap());
    let c = VIDEO.captures(&name)?;
    Some(match &c[1] {
        "meus_highlights" => Kind::Me,
        "pov_vitimas" => Kind::Victim,
        "short" => Kind::Short,
        _ => Kind::Match,
    })
}

fn key(video: &str) -> String {
    video.replace('/', "\\").to_lowercase()
}

fn file() -> PathBuf {
    app_dir().join("videos_salvos.json")
}

/// A missing list is new. An unreadable one must never be replaced with an empty list.
fn read_entries(path: &Path) -> Res<Vec<Entry>> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(err(e)),
    };
    let items = serde_json::from_slice::<Vec<serde_json::Value>>(&bytes);
    let count = items.as_ref().ok().map(Vec::len);
    let items = items.unwrap_or_default();
    let mut out: Vec<Entry> = items.into_iter().filter_map(|v| serde_json::from_value(v).ok()).filter(|e: &Entry| !e.video.is_empty()).collect();
    if count != Some(out.len()) {
        // Keep even malformed bytes before a scan rebuilds the list. A failed backup blocks writes.
        let mut hash = DefaultHasher::new();
        bytes.hash(&mut hash);
        let backup = path.with_extension(format!("damaged-{:016x}.json", hash.finish()));
        if !backup.is_file() {
            let mut tmp = tempfile::NamedTempFile::new_in(path.parent().unwrap()).map_err(err)?;
            std::io::Write::write_all(&mut tmp, &bytes).map_err(err)?;
            tmp.as_file().sync_all().map_err(err)?;
            tmp.persist_noclobber(backup).map_err(err)?;
        }
    }
    out.sort_by(|a, b| b.saved.cmp(&a.saved));
    Ok(out)
}

fn load() -> Res<Vec<Entry>> {
    read_entries(&file())
}

fn store(entries: &[Entry]) -> Res<()> {
    std::fs::create_dir_all(app_dir()).map_err(err)?;
    let bytes = serde_json::to_vec_pretty(entries).map_err(err)?;
    replace(&file(), |out| std::io::Write::write_all(out, &bytes))
}

/// Don't truncate an existing list or cover if writing or flushing the new one fails.
fn replace(dst: &Path, write: impl FnOnce(&mut std::fs::File) -> std::io::Result<()>) -> Res<()> {
    let mut tmp = tempfile::NamedTempFile::new_in(dst.parent().unwrap()).map_err(err)?;
    write(tmp.as_file_mut()).map_err(err)?;
    tmp.as_file().sync_all().map_err(err)?;
    tmp.persist(dst).map_err(err)?;
    Ok(())
}

/// Adds or replaces the entry of `entry.video`. Its thumbnail is copied next to the video.
pub fn save(mut entry: Entry) -> Res<Entry> {
    let _guard = WRITES.lock().unwrap_or_else(|e| e.into_inner());
    if entry.title.trim().is_empty() {
        return Err(tr!("Write a title.", "Escreva um título.").into());
    }
    if !entry.thumbnail.is_empty() {
        let (video, src) = (Path::new(&entry.video), Path::new(&entry.thumbnail));
        let ext = src.extension().unwrap_or_default().to_string_lossy().to_lowercase();
        let dst = video.with_file_name(format!("{}_thumbnail.{ext}", video.file_stem().unwrap_or_default().to_string_lossy()));
        if key(&entry.thumbnail) != key(&dst.to_string_lossy()) {
            replace(&dst, |tmp| std::io::copy(&mut std::fs::File::open(src)?, tmp).map(|_| ()))
                .map_err(|e| t!("Could not copy the thumbnail: {e}", "Não consegui copiar a thumbnail: {e}"))?;
        }
        entry.thumbnail = dst.to_string_lossy().into();
    }
    if entry.saved.is_empty() {
        entry.saved = Local::now().format(STAMP).to_string();
    }
    (entry.hidden, entry.auto) = (false, false);
    let mut all = load()?;
    // A pending autosave can arrive after an upload finishes.
    if let Some(old) = all.iter().find(|e| key(&e.video) == key(&entry.video)) {
        entry.youtube_id.clone_from(&old.youtube_id);
        entry.publish_at.clone_from(&old.publish_at);
        entry.published = old.published;
    }
    all.retain(|e| key(&e.video) != key(&entry.video));
    all.insert(0, entry.clone());
    store(&all)?;
    Ok(entry)
}

fn update(video: &str, change: impl Fn(&mut Entry)) -> Res<()> {
    let _guard = WRITES.lock().unwrap_or_else(|e| e.into_inner());
    let mut all = load()?;
    all.iter_mut().filter(|e| key(&e.video) == key(video)).for_each(change);
    store(&all)
}

// Upload completion, recovery and editor autosaves share the same JSON file.
static WRITES: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub fn published() -> impl Iterator<Item = Entry> {
    load().unwrap_or_default().into_iter().filter(|e| e.published && !e.hidden)
}

pub fn restore_uploads(found: &[(String, String)]) -> Res<usize> {
    if found.is_empty() { return Ok(0) }
    let _guard = WRITES.lock().unwrap_or_else(|e| e.into_inner());
    let mut all = load()?;
    let mut count = 0;
    for (path, id) in found {
        if all.iter().any(|e| &e.youtube_id == id) { continue }
        if let Some(e) = all.iter_mut().find(|e| &e.video == path && e.published && !e.hidden && e.youtube_id.is_empty()) {
            e.youtube_id.clone_from(id);
            count += 1;
        }
    }
    if count > 0 { store(&all)? }
    Ok(count)
}

pub fn link_youtube(video: &str, id: &str, publish_at: Option<String>) -> Res<()> {
    update(video, |e| {
        e.youtube_id = id.into();
        e.publish_at.clone_from(&publish_at);
        e.published = true;
    })
}

pub fn set_published(video: &str, on: bool) -> Res<()> {
    update(video, |e| e.published = on)
}

/// Hides (or brings back) the entry; the files stay and the folder scan won't add it again.
pub fn set_hidden(video: &str, on: bool) -> Res<()> {
    update(video, |e| e.hidden = on)
}

/// To the recycle bin, with its summary and thumbnail, and off the list. The separate clips stay, for the next video.
pub fn delete(video: &str) -> Res<()> {
    let _guard = WRITES.lock().unwrap_or_else(|e| e.into_inner());
    let mut all = load()?;
    let at = all.iter().position(|e| key(&e.video) == key(video)).ok_or(tr!("That video is not on the list.", "Esse vídeo não está na lista."))?;
    let file = Path::new(&all[at].video);
    if file.exists() {
        crate::win::recycle(file)?;
    }
    let stem = file.file_stem().unwrap_or_default().to_string_lossy();
    for extra in [file.with_extension("json"), file.with_file_name(format!("{stem}_thumbnail.jpg"))] {
        if extra.exists() {
            let _ = crate::win::recycle(&extra); // the video is gone: one of these left behind does no harm
        }
    }
    if kind_of(file) == Some(Kind::Short) {
        for own in thumbnails(file) { let _ = std::fs::remove_file(own); } // or the next Short with this name would have them
    }
    all.remove(at);
    store(&all)
}

/// What the texts need from an analysis; saved next to the video.
pub fn meta(info: &Info) -> Meta {
    let (multi, clutches) = plan::multis(info);
    Meta {
        player: info.me_name.clone(),
        map: plan::place(info),
        kills: info.kills.len(),
        hs: plan::hs_percent(info),
        multi: multi.into_iter().map(|(t, n)| (t.into(), n.into())).collect(),
        clutches,
        ..Default::default()
    }
}

/// The video's summary, the one of its run, or what the folder name tells (<date>_<time>_<map>).
pub fn read_meta(video: &Path) -> Meta {
    let folder = video.parent().unwrap_or(Path::new(""));
    let read = |p: PathBuf| serde_json::from_str::<Meta>(&std::fs::read_to_string(p).ok()?).ok().filter(|m| !m.map.is_empty());
    if let Some(m) = read(video.with_extension("json")).or_else(|| read(folder.join(META))) {
        return m;
    }
    let name = folder.file_name().unwrap_or_default().to_string_lossy().into_owned();
    Meta { map: plan::map_name(name.splitn(3, '_').nth(2).unwrap_or(&name)), ..Default::default() }
}

/// Title variations (best first), the song and the hashtags as the description, and the tags.
pub fn suggest(m: &Meta, kind: Kind) -> Texts {
    let (p, mp, k) = (&m.player, if m.map.is_empty() { "?" } else { &m.map }, m.kills);
    let count = |t: &str| m.multi.get(t).and_then(|n| n.as_u64()).filter(|n| *n > 0);
    let top = ["ACE", "4K", "3K"].into_iter().find(|t| count(t).is_some()).unwrap_or("");
    let who = if p.is_empty() { String::new() } else { format!("{p} ") };
    let mut titles = match (kind, k) {
        (Kind::Match, 0) => vec![format!("{who}CS2 Full Match - {mp}"), format!("{who}CS2 Full Match POV - {mp}")],
        (Kind::Match, _) => vec![format!("{who}CS2 Full Match - {k} Kills - {mp}"), format!("{who}CS2 Full Match POV - {mp}")],
        (_, 0) => vec![format!("{who}CS2 Highlights - {mp}")],
        (Kind::Short, _) => {
            let one_round = k <= [("ACE", 5), ("4K", 4), ("3K", 3)].into_iter().find(|t| t.0 == top).map_or(0, |t| t.1);
            let what = if one_round { top.into() } else if k == 1 { "1 Kill".into() } else { format!("{k} Kills") };
            let clutch = if m.clutches > 0 { " Clutch" } else { "" };
            vec![format!("{who}CS2 {what}{clutch} - {mp} #Shorts"), format!("{what}{clutch} {} {mp} - {who}CS2 #Shorts", if mp.ends_with(" Matches") { "from" } else { "on" })]
        }
        _ => {
            let mut t = vec![format!("{who}CS2 Highlights - {k} Kills - {mp}")];
            if !top.is_empty() {
                t.push(format!("{who}CS2 Highlights - {top} - {mp}"));
                t.push(format!("{who}CS2 Highlights - {k} Kills, {top} - {mp}"));
            }
            t.push(format!("{who}CS2 Highlights | {k} Kills | {mp}"));
            t.push(format!("{who}CS2 Highlights - {mp} - {k} Kills"));
            if !p.is_empty() {
                t.push(format!("CS2 Highlights - {p} - {k} Kills - {mp}"));
            }
            t
        }
    };
    for t in &mut titles {
        *t = t.chars().take(100).collect(); // YouTube's limit
    }
    let place = if mp == "?" || mp.ends_with(" Matches") { "" } else { mp }; // a compilation: see `plan::place`
    let tags: Vec<String> = ["CS2", "Counter-Strike 2", "CS2 highlights", place, p, top].iter().filter(|t| !t.is_empty()).map(|t| t.to_string()).collect();
    let hashtags = tags.iter().map(|t: &String| format!("#{}", t.replace(|c: char| !c.is_alphanumeric(), ""))).filter(|t| t.len() > 1).collect::<Vec<_>>().join(" ");
    Texts { titles, description: [m.credit.as_str(), &hashtags].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n\n"), tags }
}

pub fn texts_for(video: &Path) -> Texts {
    suggest(&read_meta(video), kind_of(video).unwrap_or(Kind::Me))
}

/// How the generated thumbnails of a video start: the videos of a run share them, and each Short has its own.
pub fn thumb_prefix(video: &Path) -> String {
    if kind_of(video) == Some(Kind::Short) { format!("{}-thumb_", video.file_stem().unwrap_or_default().to_string_lossy()) } else { "thumb_".into() }
}

/// The generated thumbnails of a video (thumb_01_cena.jpg…; short_2-thumb_01_cena.jpg…), in order.
pub fn thumbnails(video: &Path) -> Vec<PathBuf> {
    let start = thumb_prefix(video);
    let mut out: Vec<PathBuf> = std::fs::read_dir(video.with_file_name("thumbnails")).into_iter().flatten().flatten().map(|e| e.path())
        .filter(|p| {
            let n = p.file_name().unwrap_or_default().to_string_lossy();
            n.starts_with(&start) && n.ends_with(".jpg")
        })
        .collect();
    out.sort();
    out
}

fn fresh(video: &Path) -> Entry {
    let t = texts_for(video);
    let time = video.metadata().and_then(|m| m.modified()).map(DateTime::<Local>::from).unwrap_or_else(|_| Local::now());
    Entry {
        video: video.to_string_lossy().into(),
        title: t.titles[0].clone(),
        description: t.description,
        tags: t.tags,
        thumbnail: thumbnails(video).first().map(|p| p.to_string_lossy().into()).unwrap_or_default(),
        saved: time.format(STAMP).to_string(),
        auto: true,
        ..Default::default()
    }
}

/// Lists every final video under `output_dir` and refreshes the ones the user never saved; returns the visible entries.
pub fn sync(output_dir: &Path) -> Res<Vec<Entry>> {
    let _guard = WRITES.lock().unwrap_or_else(|e| e.into_inner());
    let mut all = load()?;
    let before = all.clone();
    let mut index = std::collections::HashMap::new();
    for (i, e) in all.iter().enumerate() { index.entry(key(&e.video)).or_insert(i); }
    let dirs = std::fs::read_dir(output_dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir());
    let files = dirs.flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()));
    for video in files.filter(|f| kind_of(f).is_some() && f.is_file()) {
        let name = key(&video.to_string_lossy());
        match index.get(&name).map(|&i| &mut all[i]) {
            Some(e) if e.auto => *e = Entry { hidden: e.hidden, published: e.published, youtube_id: e.youtube_id.clone(), publish_at: e.publish_at.clone(), ..fresh(&video) },
            Some(_) => {}
            None => {
                index.insert(name, all.len());
                all.push(fresh(&video));
            }
        }
    }
    all.sort_by(|a, b| b.saved.cmp(&a.saved));
    if all != before {
        store(&all)?;
    }
    all.retain(|e| !e.hidden);
    Ok(all)
}

/// The folders of the matches and of the compilations (<date>_<time>_<map>): beside them there may be others of the person.
pub fn matches(dir: &Path) -> Vec<PathBuf> {
    static NAME: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| Regex::new(r"^\d{4}-\d\d-\d\d_\d{4}(\d\d)?_").unwrap());
    std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir() && NAME.is_match(&p.file_name().unwrap_or_default().to_string_lossy())).collect()
}

/// Takes them to another folder and returns how many files; the list follows, with the texts of each video.
pub fn relocate(from: &Path, to: &Path, problems: &mut Vec<String>) -> usize {
    matches(from).into_iter().map(|home| {
        let new = to.join(home.file_name().unwrap());
        let moved = crate::folders::carry(&home, &new, problems);
        if let Err(e) = follow(&home, &new) { problems.push(e) } // one by one: the app may be closed halfway
        moved
    }).sum()
}

fn follow(from: &Path, to: &Path) -> Res<()> {
    let _guard = WRITES.lock().unwrap_or_else(|e| e.into_inner());
    let there = |p: &str| Path::new(p).strip_prefix(from).ok().map(|p| to.join(p)).filter(|p| p.is_file()).map(|p| p.to_string_lossy().into_owned());
    let (mut moved, mut others): (Vec<Entry>, Vec<Entry>) = load()?.into_iter().partition(|e| there(&e.video).is_some());
    for e in &mut moved {
        (e.video, e.thumbnail) = (there(&e.video).unwrap(), there(&e.thumbnail).unwrap_or(std::mem::take(&mut e.thumbnail)));
    }
    others.retain(|o| !moved.iter().any(|e| key(&e.video) == key(&o.video))); // the scan may have found it there first
    others.append(&mut moved);
    store(&others)
}

/// The picture of a video without a thumbnail, made once.
/// shortcut: the ones of deleted videos stay (some 80 KB each), clean the folder if it ever matters.
pub fn cover(ffmpeg: &Path, video: &Path) -> Res<PathBuf> {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(()); // a full list would start dozens of FFmpegs
    let m = video.metadata().map_err(err)?;
    let mut h = DefaultHasher::new();
    (key(&video.to_string_lossy()), m.len(), m.modified().ok()).hash(&mut h);
    let dir = app_dir().join("capas");
    let file = dir.join(format!("{:016x}.jpg", h.finish()));
    let _one = if file.is_file() { return Ok(file) } else { ONE.lock().unwrap_or_else(|e| e.into_inner()) };
    if file.is_file() {
        return Ok(file); // made while this one waited
    }
    std::fs::create_dir_all(&dir).map_err(err)?;
    let half = dir.join("nova.jpg");
    crate::post::grab(ffmpeg, video, 4.0, "scale=960:-2", &half).or_else(|_| crate::post::grab(ffmpeg, video, 0.0, "scale=960:-2", &half))?;
    std::fs::rename(&half, &file).map_err(err)?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::tests::synthetic;

    #[test]
    fn suggested_texts() {
        let m = meta(&synthetic());
        let t = suggest(&m, Kind::Me);
        assert_eq!(t.titles[0], "Eu CS2 Highlights - 4 Kills - Mirage");
        assert!(t.titles.contains(&"Eu CS2 Highlights - 3K - Mirage".to_string()) && t.titles.len() > 3);
        assert_eq!(t.description, "#CS2 #CounterStrike2 #CS2highlights #Mirage #Eu #3K");
        assert_eq!(suggest(&Meta { credit: "Song: A - B".into(), ..m.clone() }, Kind::Me).description, format!("Song: A - B\n\n{}", t.description));
        assert_eq!(suggest(&m, Kind::Match).titles[0], "Eu CS2 Full Match - 4 Kills - Mirage");
        assert_eq!(suggest(&m, Kind::Short).titles[0], "Eu CS2 4 Kills Clutch - Mirage #Shorts"); // of two rounds
        assert_eq!(suggest(&Meta { kills: 3, ..m.clone() }, Kind::Short).titles[0], "Eu CS2 3K Clutch - Mirage #Shorts");
        let many = suggest(&Meta { map: "3 Matches".into(), ..m.clone() }, Kind::Me);
        assert!(many.titles[0].ends_with("4 Kills - 3 Matches") && !many.description.contains("Matches"));
        let bare = Meta { map: "Inferno".into(), ..Default::default() };
        assert_eq!(suggest(&bare, Kind::Me).titles, ["CS2 Highlights - Inferno"]);
    }

    /// The only test that touches the library file: CS2HL_DATA points it to a temporary folder.
    #[test]
    fn scan_save_and_hide() {
        let d = tempfile::tempdir().unwrap();
        std::env::set_var("CS2HL_DATA", d.path());
        let (out, new) = (d.path().join("out"), d.path().join("out").join("2026-12-06_2151_de_mirage"));
        let touch = |p: PathBuf| {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, "x").unwrap();
            p.to_string_lossy().into_owned()
        };
        let me = touch(new.join("meus_highlights.mp4"));
        let second = touch(new.join("meus_highlights_2.mp4"));
        touch(new.join("meus_highlights.part.mp4")); // unfinished / not ours: left out
        touch(new.join("outro.mp4"));
        std::fs::write(new.join("meus_highlights_2.json"), serde_json::to_string(&Meta { kills: 2, ..meta(&synthetic()) }).unwrap()).unwrap();
        let thumb = touch(new.join("thumbnails").join("thumb_1_impacto.jpg"));
        let nuke = touch(out.join("2025-01-01_1000_de_nuke").join("meus_highlights.mp4"));
        std::fs::write(new.join(META), serde_json::to_string(&meta(&synthetic())).unwrap()).unwrap();
        let of = |v: &str, all: &[Entry]| all.iter().find(|e| e.video == v).cloned();

        let all = sync(&out).unwrap();
        assert_eq!(all.len(), 3);
        assert_eq!((of(&me, &all).unwrap().title.as_str(), of(&me, &all).unwrap().thumbnail), ("Eu CS2 Highlights - 4 Kills - Mirage", thumb.clone()));
        assert_eq!(of(&second, &all).unwrap().title, "Eu CS2 Highlights - 2 Kills - Mirage"); // each video counts its own kills
        assert_eq!(of(&nuke, &all).unwrap().title, "CS2 Highlights - Nuke"); // no summary: the folder name tells the map

        let saved = save(Entry { video: me.clone(), title: "My title".into(), thumbnail: thumb.clone(), ..Default::default() }).unwrap();
        assert!(saved.thumbnail.ends_with("meus_highlights_thumbnail.jpg") && Path::new(&saved.thumbnail).is_file());
        set_published(&second, true).unwrap();
        let links = [(second.clone(), "ABC-123_xyz".into()), (nuke.clone(), "not_sent_01".into())];
        assert_eq!(restore_uploads(&links).unwrap(), 1);
        assert_eq!(restore_uploads(&links).unwrap(), 0);
        assert!(of(&nuke, &load().unwrap()).unwrap().youtube_id.is_empty());
        let when = Some("2099-01-01T02:30:00Z".to_string());
        link_youtube(&me, "ABC-123_xyz", when.clone()).unwrap();
        let after = save(saved).unwrap();
        assert_eq!(after.youtube_id, "ABC-123_xyz");
        assert_eq!(after.publish_at, when);
        set_hidden(&nuke, true).unwrap();
        let all = sync(&out).unwrap();
        assert_eq!((all.len(), of(&me, &all).unwrap().title.as_str()), (2, "My title")); // the scan keeps edits
        assert_eq!(of(&second, &all).unwrap().youtube_id, "ABC-123_xyz");
        assert!(of(&second, &all).unwrap().published && of(&nuke, &all).is_none());
        set_hidden(&nuke, false).unwrap();
        assert_eq!(sync(&out).unwrap().len(), 3);
        assert!(save(Entry { video: me, ..Default::default() }).is_err());
        std::fs::remove_file(&second).unwrap(); // gone already, so the test leaves nothing in the recycle bin
        delete(&second).unwrap();
        assert!(delete(&second).is_err() && delete("C:\\outro.mp4").is_err()); // only what is on the list
        assert_eq!(sync(&out).unwrap().len(), 2);
        // the thumbnails of a Short are its own, and leave with it
        let short = touch(new.join("short_2.mp4"));
        assert_eq!(of(&short, &sync(&out).unwrap()).unwrap().thumbnail, "");
        let own = touch(new.join("thumbnails").join("short_2-thumb_01_cena.jpg"));
        assert_eq!((of(&short, &sync(&out).unwrap()).unwrap().thumbnail, thumbnails(&new.join("short.mp4")).len(), thumbnails(&new.join("meus_highlights.mp4"))), (own.clone(), 0, vec![PathBuf::from(&thumb)]));
        std::fs::remove_file(&short).unwrap();
        delete(&short).unwrap();
        assert!(!Path::new(&own).exists() && Path::new(&thumb).exists());
        // to another folder, with their texts, also when the scan sees them there before
        let (there, mut bad) = (d.path().join("other"), vec![]);
        std::fs::create_dir(&there).unwrap();
        let early = there.join("2025-01-01_1000_de_nuke");
        assert_eq!(crate::folders::carry(Path::new(&nuke).parent().unwrap(), &early, &mut bad), 1);
        assert_eq!(sync(&there).unwrap().len(), 3);
        follow(Path::new(&nuke).parent().unwrap(), &early).unwrap();
        assert!(relocate(&out, &there, &mut bad) > 3 && bad.is_empty());
        let all = sync(&there).unwrap();
        assert_eq!((all.len(), all.iter().filter(|e| e.title == "My title" && Path::new(&e.video).starts_with(&there) && Path::new(&e.thumbnail).starts_with(&there)).count()), (2, 1));
        std::fs::write(file(), "{broken").unwrap();
        assert!(load().unwrap().is_empty()); // a damaged file never breaks the app
    }

    #[test]
    fn disk_full_leaves_the_previous_file_and_no_half_copy() {
        let d = tempfile::tempdir().unwrap();
        let dst = d.path().join("previous.json");
        std::fs::write(&dst, b"original").unwrap();
        let result = replace(&dst, |tmp| {
            std::io::Write::write_all(tmp, b"incomplete")?;
            Err(std::io::ErrorKind::StorageFull.into())
        });
        assert!(result.is_err());
        assert_eq!(std::fs::read(&dst).unwrap(), b"original");
        assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), 1);
    }

    #[test]
    fn preserves_the_original_when_recovering_a_damaged_list() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("list.json");
        assert!(read_entries(&path).unwrap().is_empty());
        assert!(read_entries(d.path()).is_err());
        let mixed = br#"[{"video":"ok.mp4","published":true},{"video":3}]"#;
        std::fs::write(&path, mixed).unwrap();
        for _ in 0..2 {
            let saved = read_entries(&path).unwrap();
            assert_eq!(saved.len(), 1);
            assert!(saved[0].published);
        }
        let backups: Vec<_> = std::fs::read_dir(d.path()).unwrap().flatten().map(|e| e.path()).filter(|f| f != &path).collect();
        assert_eq!(backups.len(), 1);
        assert_eq!(std::fs::read(&backups[0]).unwrap(), mixed);
    }
}

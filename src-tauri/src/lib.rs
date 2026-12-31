//! Commands the interface calls. Long ones run off the UI thread (`async`); a generation reports through events:
//! "say" (text), "progress" ([done, total]) and "finished" ({ok} or {error}).
#[macro_use]
mod lang;
mod accounts;
mod audio;
mod cams;
mod card;
mod cine;
mod clips;
mod coach;
mod clutch;
mod config;
mod cs2;
mod demo;
mod discord;
mod downloads;
mod effects;
mod extra;
mod file_cache;
mod folders;
mod fps;
mod glass;
mod history;
mod library;
mod live;
mod matches;
mod music;
mod nades;
mod optimize;
mod overlay;
mod pipeline;
mod plan;
mod post;
mod presence;
mod rating;
mod record;
mod replay;
mod report;
mod skins;
mod songs;
mod stats;
mod steam;
mod tools;
mod transitions;
mod update;
mod walls;
mod weather;
mod win;
mod youtube;

use chrono::{DateTime, Local};
use config::{app_dir, err, Res, Settings};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use tauri::window::{ProgressBarState, ProgressBarStatus};
use tauri::{AppHandle, Emitter, Manager, State, UserAttentionType};

#[derive(Default)]
struct App {
    analysis: Mutex<Option<(Vec<PathBuf>, demo::Info)>>, // the matches chosen, joined
    asked: AtomicU32, // the newest analysis: an older one that ends after it is dropped
    last: Mutex<Option<pipeline::Outcome>>,
    reel: Mutex<Option<(PathBuf, pipeline::Reel)>>, // the video whose rounds are being chosen for Shorts
    downloads: Mutex<HashSet<PathBuf>>,
    busy: AtomicBool, // a generation is using CS2
    cancel: Arc<AtomicBool>,
    skins: skins::Skins,
}

#[derive(Serialize)]
struct Demo {
    path: PathBuf,
    name: String,
    date: i64,   // ms
    ready: bool, // false: in the history only, not downloaded
    can_download: bool,
    info: Option<history::Past>,
    used: Vec<String>, // maps of the matches downloaded in the same minute that are in a video; "*": this one is
}

fn demo_item(path: PathBuf, account: u32) -> Demo {
    let info = matches::info(&path, account);
    let metadata = path.metadata().ok().filter(|m| m.is_file() && m.len() > 0);
    let modified = metadata.as_ref().and_then(|m| m.modified().ok()).map(|t| DateTime::<Local>::from(t).timestamp_millis()).unwrap_or(0);
    Demo { name: path.file_name().unwrap_or_default().to_string_lossy().into(), date: info.as_ref().map_or(modified, |i| i.date), ready: metadata.is_some(), can_download: false, info, used: vec![], path }
}

#[tauri::command]
fn settings() -> Settings {
    Settings::load()
}

#[tauri::command]
fn save_settings(handle: AppHandle, settings: Settings) -> Res<()> {
    settings.save()?;
    optimize::changed();
    record::shortcut(&handle, settings.record.key.clone(), log);
    let before = lang::pt();
    lang::set(&settings.language);
    if lang::pt() != before {
        handle.state::<App>().skins.forget();
        overlay::forget(&handle);
        if let Some(tray) = handle.tray_by_id("main") {
            tray.set_menu(Some(tray_menu(&handle).map_err(err)?)).map_err(err)?;
        }
    }
    Ok(())
}

#[tauri::command]
fn language() -> &'static str {
    tr!("en", "pt")
}

/// Downloaded demos, local match records and Steam history, newest first.
#[tauri::command(async)]
fn demos() -> Res<Vec<Demo>> {
    let s = Settings::load();
    let dir = steam::replays_dir(&steam::find_cs2(&s.cs2_dir)?);
    let (whole, made) = pipeline::made(Path::new(&s.output_dir));
    // Hold a single account snapshot through both scans, even if Steam changes users.
    let me = steam::my_steamid64();
    let account = me.as_deref().map_or(0, steam::account);
    let mut out: Vec<Demo> = steam::list_demos(&dir).into_iter().map(|p| demo_item(p, account)).filter(|d| d.ready).collect();
    let mut downloaded = HashSet::new();
    for d in &mut out {
        if !made.is_empty() {
            d.used = pipeline::minute(&d.path).map(|t| made.iter().filter(|m| m.0 == t).map(|m| m.1.clone()).collect()).unwrap_or_default();
        }
        let name = d.name.to_lowercase();
        if whole.contains(&name) { d.used.push("*".into()) }
        downloaded.insert(name);
    }
    let oldest = (Local::now() - chrono::Duration::days(matches::KEPT_DAYS)).timestamp_millis();
    for name in matches::names() {
        if downloaded.contains(&name.to_lowercase()) { continue }
        let mut d = demo_item(dir.join(name), account);
        if d.info.is_some() {
            // A download may have finished between list_demos and the .info scan.
            d.can_download = !d.ready && d.date > oldest;
            out.push(d);
        }
    }
    if let Some(me) = me { add_history(&mut out, history::known(&me)); }
    out.sort_by_key(|d| std::cmp::Reverse(d.date));
    Ok(out)
}

// A website-only match has no usable replay URL. Its path is a UI key only.
fn add_history(out: &mut Vec<Demo>, history: Vec<history::Past>) {
    let mut seen: HashSet<_> = out.iter().filter_map(|d| d.info.as_ref().map(|i| i.date / 1000)).collect();
    for past in history {
        if past.date > 0 && seen.insert(past.date / 1000) {
            out.push(Demo { name: past.map.clone(), date: past.date, ready: false, can_download: false,
                path: PathBuf::from(format!("history-{}", past.date)), info: Some(past), used: vec![] });
        }
    }
}

#[test]
fn history_does_not_duplicate_demos_or_offer_a_missing_url() {
    let past = |date| history::Past { date, premier: true, map: "Mirage".into(), score: (13, 7),
        kills: 20, deaths: 8, assists: 4, mvps: 1, hs: 50, seconds: 1200 };
    let mut out = vec![Demo { path: "a.dem".into(), name: "a.dem".into(), date: 5500, ready: true,
        can_download: false, info: Some(past(5500)), used: vec![] }];
    add_history(&mut out, vec![past(0), past(5000), past(7000), past(7000)]);
    assert_eq!(out.len(), 2);
    assert!(out[0].ready && !out[1].ready && !out[1].can_download);
    assert_eq!(out[1].date, 7000);
}

#[tauri::command(async)]
fn stats() -> Res<stats::Known> {
    stats::known()
}

#[tauri::command(async)]
fn add_stats(path: PathBuf) -> Res<()> {
    stats::add(&path)
}

/// The page of a match: of a downloaded demo, or of the one with this date (ms) in the history.
#[tauri::command(async)]
fn match_report(app: State<App>, demo: Option<PathBuf>, date: Option<i64>) -> Res<report::Report> {
    report::get(demo.as_deref(), date, &app.skins)
}

/// The Analysis tab: what I do well and what to improve, over all the matches counted.
#[tauri::command(async)]
fn coach() -> Res<coach::Coach> {
    coach::all()
}

/// Reads every match of the account in Steam's site. Asks for the sign-in if needed.
#[tauri::command(async)]
fn refresh_history(handle: AppHandle) -> Res<()> {
    history::refresh(&handle)
}

/// Asks Steam for the last matches, without opening CS2.
#[tauri::command(async)]
fn refresh_matches() -> Res<()> {
    matches::refresh(&steam::find_cs2(&Settings::load().cs2_dir)?)
}

/// Downloads the demo of a match listed by `demos`. Emits "download" [path, percent].
#[tauri::command(async)]
fn download_demo(handle: AppHandle, app: State<App>, path: PathBuf) -> Res<Demo> {
    let to = steam::replays_dir(&steam::find_cs2(&Settings::load().cs2_dir)?).join(path.file_name().ok_or(tr!("Invalid match.", "Partida inválida."))?);
    if !app.downloads.lock().unwrap().insert(to.clone()) {
        return Err(tr!("That match is already being downloaded.", "Essa partida já está sendo baixada.").into());
    }
    let last = std::cell::Cell::new(0);
    let result = matches::download(&to, &|done, total| {
        let percent = if total == 0 { 0 } else { (done.saturating_mul(100) / total).min(100) };
        if last.replace(percent) != percent {
            let _ = handle.emit("download", (&path, percent));
        }
    });
    app.downloads.lock().unwrap().remove(&to);
    if let Err(e) = &result {
        log(e);
    }
    result.map(|_| demo_item(to, steam::my_account()))
}

/// A .dem or .dem.bz2 the user picked.
#[tauri::command(async)]
fn open_demo(path: PathBuf) -> Res<Demo> {
    Ok(demo_item(if path.extension().is_some_and(|e| e == "bz2") { steam::unpack(&path)? } else { path }, steam::my_account()))
}

#[tauri::command]
fn find_by_code(demos: Vec<PathBuf>, code: String) -> Res<Option<PathBuf>> {
    Ok(steam::demo_for_sharecode(&demos, &code)?.cloned())
}

#[tauri::command(async)]
fn summary(path: PathBuf) -> Res<demo::Summary> {
    let mut s = demo::summary(&path)?;
    s.map = plan::map_name(&s.map);
    Ok(s)
}

/// Who played all the demos, the Steam account of this PC and the player to start with: the last one chosen, else that
/// account (null if neither did).
#[tauri::command(async)]
fn players(paths: Vec<PathBuf>) -> Res<Value> {
    let mut all = paths.iter().map(|p| demo::players(p)).collect::<Res<Vec<_>>>()?;
    let mut list = all.pop().ok_or(tr!("Choose a match.", "Escolha uma partida."))?;
    list.retain(|p| all.iter().all(|a| a.iter().any(|b| b.0 == p.0)));
    if list.is_empty() {
        return Err(tr!("No player is in all of these matches.", "Nenhum jogador está em todas essas partidas.").into());
    }
    let own = steam::my_steamid64().unwrap_or_default();
    let me = [Settings::load().steamid, own.clone()].into_iter().find(|id| list.iter().any(|p| p.0 == *id));
    Ok(json!({ "players": list, "own": own, "me": me }))
}

#[tauri::command(async)]
fn analyze(app: State<App>, paths: Vec<PathBuf>, steamid: String) -> Res<()> {
    let turn = app.asked.fetch_add(1, Relaxed) + 1;
    let all = paths.iter().map(|p| demo::parse(p, &steamid)).collect::<Res<Vec<_>>>()?;
    let mut now = app.analysis.lock().unwrap();
    if app.asked.load(Relaxed) == turn { *now = Some((paths, demo::join(all))) }
    Ok(())
}

/// What the current options would produce. `moments`: one for each round, unchecked ones included.
#[tauri::command(async)]
fn preview(app: State<App>, settings: Settings, skip: HashSet<i32>) -> Res<Value> {
    let guard = app.analysis.lock().unwrap();
    let (demos, info) = guard.as_ref().ok_or(tr!("Choose a match.", "Escolha uma partida."))?;
    let whole = settings.mode == "match";
    let skip = if whole { HashSet::new() } else { skip };
    let song = settings.ffmpeg_path().and_then(|f| music::Music::cached(&f, &settings.music)).unwrap_or(None); // the generation tells what is wrong with it
    let (all, used) = (plan::build(info, &settings, &HashSet::new()), pipeline::plan(info, &settings, &skip, song.as_deref(), &|j| cine::free(demos, info, j), &|j| cine::outdoors(demos, info, j), &effects::History::load()));
    let best = used.me.iter().max_by(|a, b| a.impact.total_cmp(&b.impact)).map(|j| j.round);
    let seconds = pipeline::timings(&used, &settings);
    let rounds: std::collections::BTreeSet<i32> = all.me.iter().chain(&all.whole).map(|j| j.round).collect();
    let moments: Vec<Value> = rounds.iter().map(|r| {
        let rd = &info.rounds[r];
        let kills: Vec<Value> = rd.kills.iter()
            .map(|k| json!({ "tick": k.tick, "weapon": plan::weapon_name(&k.weapon), "victim": k.victim, "tags": plan::tags(k) }))
            .collect();
        let long = seconds.get(r).copied().unwrap_or_else(|| all.all().filter(|j| j.round == *r).map(plan::Job::shown).sum());
        json!({ "match": r / demo::ROUNDS, "round": r % demo::ROUNDS, "badge": rd.label(), "kills": kills, "seconds": long, "best": best == Some(*r) })
    }).collect();
    // The video as it will be, for the person to see and to change the order of.
    let strip: Vec<Value> = used.rounds.iter().enumerate().map(|(place, r)| {
        let of = || used.me.iter().filter(|j| j.round == *r);
        json!({
            "id": r, "match": r / demo::ROUNDS, "round": r % demo::ROUNDS, "badge": info.rounds[r].label(), "seconds": seconds[r],
            "big": used.big.iter().find(|b| b.1 == place).map(|b| b.0), "slow": settings.slowmo && of().any(|j| j.slow), "clutch": of().find_map(|j| j.card).map(|c| c.1),
        })
    }).collect();
    let count = used.me.iter().chain(&used.whole).map(|j| j.round).collect::<HashSet<_>>().len();
    Ok(json!({
        "player": info.me_name, "map": plan::place(info), "stats": plan::stats(info), "moments": moments, "count": count, "strip": strip,
        "notice": used.notice(&settings),
        "seconds": seconds.values().sum::<f64>(), "shorts": pipeline::choices(&used.me.iter().collect::<Vec<_>>(), info),
    }))
}

fn log(text: &str) {
    let _ = std::fs::create_dir_all(app_dir());
    if let Ok(mut f) = std::fs::File::options().create(true).append(true).open(app_dir().join("app.log")) {
        let _ = writeln!(f, "[{}] {text}", Local::now().format("%Y-%m-%d %H:%M:%S"));
    }
}

/// Runs `job` on its own thread with CS2 reserved, then emits "finished".
fn with_cs2(handle: &AppHandle, job: impl FnOnce(&AppHandle, &(dyn Fn(&str) + Sync)) -> Res<Value> + Send + 'static) -> Res<()> {
    let app = handle.state::<App>();
    if app.busy.swap(true, Relaxed) {
        return Err(tr!("CS2 is already in use by this app.", "O CS2 já está em uso por este app.").into());
    }
    app.cancel.store(false, Relaxed);
    let handle = handle.clone();
    std::thread::spawn(move || {
        let emitter = handle.clone();
        let say = move |t: &str| {
            log(t);
            let _ = emitter.emit("say", t);
        };
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| job(&handle, &say)))
            .unwrap_or_else(|_| Err(tr!("The app ran into an unexpected error. The log has the details.", "O app encontrou um erro inesperado. O log tem os detalhes.").into()));
        handle.state::<App>().busy.store(false, Relaxed);
        let _ = handle.emit("finished", match &result {
            Ok(v) => json!({ "ok": v }),
            Err(e) => { log(e); json!({ "error": e, "cancelled": e == post::cancelled() }) }
        });
        if let Some(w) = handle.get_window("main") {
            let _ = w.set_progress_bar(ProgressBarState { status: Some(ProgressBarStatus::None), progress: None });
            let _ = w.request_user_attention(Some(UserAttentionType::Informational));
        }
    });
    Ok(())
}

#[tauri::command]
fn start(handle: AppHandle, app: State<App>, settings: Settings, skip: HashSet<i32>) -> Res<()> {
    let (demos, info) = app.analysis.lock().unwrap().clone().ok_or(tr!("Choose a match.", "Escolha uma partida."))?;
    let skip = if settings.mode == "match" { HashSet::new() } else { skip };
    with_cs2(&handle, move |handle, say| {
        let app = handle.state::<App>();
        let o = pipeline::run(&settings, &demos, &info, &skip, say, &|done, total| show_progress(handle, done, total), &app.cancel)?;
        let out = serde_json::to_value(&o).map_err(err)?;
        *app.last.lock().unwrap() = Some(o);
        Ok(out)
    })
}

fn show_progress(handle: &AppHandle, done: f64, total: usize) {
    let _ = handle.emit("progress", (done, total));
    if let Some(w) = handle.get_window("main") {
        let percent = Some((100.0 * done / total.max(1) as f64) as u64);
        let _ = w.set_progress_bar(ProgressBarState { status: Some(ProgressBarStatus::Normal), progress: percent });
    }
}

fn reel(video: &Path) -> Res<pipeline::Reel> {
    let s = Settings::load();
    let replays = steam::find_cs2(&s.cs2_dir).map(|d| steam::list_demos(&steam::replays_dir(&d))).unwrap_or_default();
    pipeline::reel(&s, video, &replays)
}

/// The rounds of a video already made that Shorts can be made of.
#[tauri::command(async)]
fn short_rounds(app: State<App>, video: PathBuf) -> Res<Vec<pipeline::Choice>> {
    let reel = reel(&video)?;
    let choices = reel.choices();
    *app.reel.lock().unwrap() = Some((video, reel));
    Ok(choices)
}

/// More Shorts of a video already made. `rounds`: of each one. Ends as `start` does.
#[tauri::command]
fn make_shorts(handle: AppHandle, video: PathBuf, rounds: Vec<Vec<i32>>) -> Res<()> {
    with_cs2(&handle, move |handle, say| {
        say(tr!("Reading the match…", "Lendo a partida…"));
        let read = handle.state::<App>().reel.lock().unwrap().take().filter(|r| r.0 == video); // when the rounds were listed
        let videos = read.map_or_else(|| reel(&video), |r| Ok(r.1))?.shorts(&video, rounds, say, &|done, total| show_progress(handle, done as f64, total), &handle.state::<App>().cancel)?;
        Ok(json!({ "folder": video.parent(), "videos": videos, "script": null, "failed": [] }))
    })
}

/// What can be chosen for each weapon, and what was.
#[tauri::command(async)]
fn skins(app: State<App>) -> Res<Value> {
    Ok(json!({ "catalog": app.skins.catalog()?, "picks": skins::picks(&Settings::load()) }))
}

#[tauri::command]
fn cancel(app: State<App>) {
    app.cancel.store(true, Relaxed);
}

/// Plays the sound of a saved clip, to choose one.
#[tauri::command(async)]
fn play_chime(name: String) {
    win::chime(&name);
}

/// Closes the app; a generation is cancelled first so CS2 exits cleanly.
#[tauri::command(async)]
fn quit(handle: AppHandle, app: State<App>) {
    app.cancel.store(true, Relaxed);
    handle.state::<youtube::Youtube>().stop();
    if record::finish(&handle, log).is_err() {
        let _ = handle.emit("record-kept", ()); // closing would lose it: the page says why it was not saved
        return show(&handle);
    }
    for _ in 0..100 {
        if !app.busy.load(Relaxed) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    handle.state::<clips::Clips>().finish();
    handle.state::<replay::Preview>().stop();
    handle.state::<replay::Replay>().finish();
    optimize::leave();
    handle.exit(0);
}

// ---------- videos and publishing ----------

#[tauri::command(async)]
fn videos(app: AppHandle) -> Res<Vec<library::Entry>> {
    let list = library::sync(Path::new(&Settings::load().output_dir))?;
    for e in &list {
        app.asset_protocol_scope().allow_file(&e.video).map_err(err)?; // the player reads only the listed videos
    }
    Ok(list)
}

/// The clips folder and what the recorder is doing.
#[tauri::command(async)]
fn clips(app: AppHandle, state: State<clips::Clips>) -> Value {
    let s = Settings::load();
    let list = clips::list(&s);
    let _ = app.asset_protocol_scope().allow_directory(clips::folder(&s), false);
    let status = state.status.lock().unwrap().clone();
    json!({ "list": list, "status": status, "folder": clips::folder(&s) })
}

/// The newer version there is; None: this is the last one.
#[tauri::command]
async fn check_update() -> Res<Option<String>> {
    tauri::async_runtime::spawn_blocking(update::check).await.map_err(err)?
}

#[tauri::command]
fn install_update(handle: AppHandle) {
    update::start(handle);
}

/// A small frame of a video, for the lists.
#[tauri::command]
async fn cover(video: PathBuf) -> Res<tauri::ipc::Response> {
    // off the threads of the commands: the first time the covers wait for each other, and the page could not load
    let read = move || std::fs::read(library::cover(&Settings::load().ffmpeg_path()?, &video)?).map_err(err);
    Ok(tauri::ipc::Response::new(tauri::async_runtime::spawn_blocking(read).await.map_err(err)??))
}

/// How many files go along if the folders become the ones of `settings`.
#[tauri::command(async)]
fn files_to_move(settings: Settings) -> usize {
    folders::count(&Settings::load(), &settings)
}

/// Validate before switching folders. Report any files left behind after the switch.
#[tauri::command(async)]
fn change_folders(handle: AppHandle, app: State<App>, mut settings: Settings, progress: tauri::ipc::Channel<folders::Progress>) -> Res<Value> {
    if handle.state::<downloads::Downloads>().working() || handle.state::<youtube::Youtube>().working() || handle.state::<record::Record>().working() || app.busy.swap(true, Relaxed) {
        return Err(tr!("Wait for the recording, the downloads and the upload to finish before changing the folder.", "Espere a gravação, os downloads e o envio terminarem antes de trocar a pasta.").into());
    }
    app.cancel.store(false, Relaxed);
    let old = Settings::load();
    let window = handle.get_window("main");
    let out = folders::prepare(&old, &settings).and_then(|_| settings.save()).and_then(|_| {
        // The main window writes the settings: it has to know the new folder now, or its next change would bring the old one back.
        let _ = handle.emit("folders", folders::chosen(&settings));
        let music = settings.music.clone();
        let (moved, stayed, mut problems) = folders::bring(&old, &mut settings, &app.cancel, |update| {
            if let Some(w) = &window {
                let _ = w.set_progress_bar(ProgressBarState { status: Some(ProgressBarStatus::Normal), progress: Some(update.percent) });
            }
            let _ = progress.send(update);
        });
        if settings.music != music {
            let _ = handle.emit("folders", json!({ "music": settings.music }));
            // only the song: other settings may have changed meanwhile
            if let Err(e) = (Settings { music: settings.music.clone(), ..Settings::load() }).save() { problems.push(e) }
        }
        if stayed > 0 { log(&format!("Folder change: {moved} files moved, {stayed} left in the old folder")) }
        Ok(json!({ "music": settings.music, "moved": moved, "stayed": stayed, "problem": problems.first() }))
    });
    if let Some(w) = window {
        let _ = w.set_progress_bar(ProgressBarState { status: Some(ProgressBarStatus::None), progress: None });
    }
    app.busy.store(false, Relaxed);
    for list in ["clips", "replay", "record"] { let _ = handle.emit(list, ()); }
    out
}

#[tauri::command(async)]
fn delete_clip(path: PathBuf) -> Res<()> {
    if path.parent() != Some(&clips::folder(&Settings::load())) {
        return Err(tr!("That file is not a clip.", "Esse arquivo não é um clipe.").into());
    }
    win::recycle(&path)
}

/// The replays folder and whether it is recording.
#[tauri::command(async)]
fn replay_state(app: AppHandle, state: State<replay::Replay>, status_only: Option<bool>) -> Value {
    if status_only == Some(true) {
        return json!({ "status": state.status.lock().unwrap().clone(), "list": [], "folder": "" });
    }
    let folder = replay::folder(&Settings::load());
    let _ = app.asset_protocol_scope().allow_directory(&folder, false);
    let status = state.status.lock().unwrap().clone();
    json!({ "list": replay::list(&folder, replay::REPLAY), "status": status, "folder": folder })
}

#[tauri::command(async)]
fn replay_windows() -> Vec<win::Window> {
    win::windows()
}

/// JPEG, empty for closed, or [1] for a minimized window with no new pictures.
#[tauri::command(async)]
fn replay_preview(app: String, window: tauri::WebviewWindow, preview: State<replay::Preview>, to: tauri::ipc::Channel<tauri::ipc::Response>) -> Res<()> {
    let shown = || window.is_visible().unwrap_or(false);
    preview.show(&app, shown, move |jpeg| { let _ = to.send(tauri::ipc::Response::new(jpeg)); })
}

#[tauri::command]
fn replay_restore(app: String) -> Res<()> {
    let w = win::windows().into_iter().find(|w| w.exe.eq_ignore_ascii_case(&app))
        .ok_or(tr!("Window closed.", "A janela foi fechada."))?;
    if !win::restore_preview(w.window) {
        return Err(tr!("Could not restore the window.", "Não foi possível restaurar a janela.").into());
    }
    Ok(())
}

#[tauri::command]
fn replay_preview_stop(preview: State<replay::Preview>) {
    preview.stop();
}

/// Writes the last minutes to a file.
#[tauri::command(async)]
fn replay_save(handle: AppHandle) -> Res<PathBuf> {
    replay::save(&handle, log)
}

#[tauri::command(async)]
fn replay_delete(path: PathBuf) -> Res<()> {
    if !replay::ours(&replay::folder(&Settings::load()), &path, replay::REPLAY) {
        return Err(tr!("That file is not a replay.", "Esse arquivo não é um replay.").into());
    }
    win::recycle(&path)
}

/// The recordings folder and what is being recorded.
#[tauri::command(async)]
fn record_state(app: AppHandle, state: State<record::Record>) -> Value {
    let folder = replay::recordings(&Settings::load());
    let _ = app.asset_protocol_scope().allow_directory(&folder, false);
    json!({ "list": replay::list(&folder, replay::RECORDING), "status": state.status(), "folder": folder })
}

#[tauri::command(async)]
fn record_start(handle: AppHandle) -> Res<()> {
    record::start(&handle, log)
}

/// Stops and writes the file; also tries again what could not be saved.
#[tauri::command(async)]
fn record_stop(handle: AppHandle) -> Res<PathBuf> {
    record::stop(&handle, log)
}

#[tauri::command(async)]
fn record_discard(handle: AppHandle) -> Res<()> {
    record::discard(&handle)
}

#[tauri::command(async)]
fn record_delete(path: PathBuf) -> Res<()> {
    if !replay::ours(&replay::recordings(&Settings::load()), &path, replay::RECORDING) {
        return Err(tr!("That file is not a recording.", "Esse arquivo não é uma gravação.").into());
    }
    win::recycle(&path)
}

#[tauri::command(async)]
fn save_video(entry: library::Entry) -> Res<library::Entry> {
    library::save(entry)
}

#[tauri::command(async)]
fn set_published(video: String, on: bool) -> Res<()> {
    library::set_published(&video, on)
}

#[tauri::command(async)]
fn set_hidden(video: String, on: bool) -> Res<()> {
    library::set_hidden(&video, on)
}

#[tauri::command(async)]
fn delete_video(video: String) -> Res<()> {
    library::delete(&video)
}

#[tauri::command(async)]
fn open_music(handle: AppHandle, page: String, area: songs::Area) -> Res<()> {
    songs::open(&handle, &page, area)
}

#[tauri::command(async)]
fn place_music(handle: AppHandle, area: songs::Area) -> Res<()> {
    songs::place(&handle, area)
}

#[tauri::command(async)]
fn close_music(handle: AppHandle) -> Res<()> {
    songs::close(&handle)
}

#[tauri::command(async)]
fn playing_song(handle: AppHandle) -> Res<(String, String)> {
    songs::playing(&handle)
}

#[tauri::command(async)]
fn texts(video: PathBuf) -> library::Texts {
    library::texts_for(&video)
}

/// What the thumbnails of `video` are drawn from. The round can be chosen right after a generation; later, the frames
/// that run left behind are used (none for runs older than them).
#[tauri::command(async)]
fn thumb_source(app: State<App>, video: PathBuf, round: i32) -> Res<Value> {
    let folder = video.parent().ok_or(tr!("Invalid video.", "Vídeo inválido."))?;
    let meta = library::read_meta(&video);
    let last = app.last.lock().unwrap().clone().filter(|o| o.folder == folder && !o.plan.me.is_empty());
    let (frames, rounds) = match &last {
        Some(o) => (pipeline::thumb_frames(o, round)?, pipeline::thumb_rounds(o)),
        None => (pipeline::frames(folder), vec![]), // the last ones used
    };
    let places = pipeline::places(&settings(), &meta.demos);
    let best = ["ACE", "4K", "3K"].into_iter().find(|t| meta.multi.contains_key(*t)).unwrap_or("");
    Ok(json!({ "player": meta.player, "map": meta.map, "kills": meta.kills, "hs": meta.hs, "clutches": meta.clutches, "best": best, "places": places, "frames": frames, "rounds": rounds, "existing": library::thumbnails(&video) }))
}

/// Replaces the thumbnails of a video (JPG in base64, drawn by the interface); returns their paths.
#[tauri::command(async)]
fn save_thumbs(video: PathBuf, images: Vec<(String, String)>) -> Res<Vec<PathBuf>> {
    use base64::Engine;
    let folder = video.parent().ok_or(tr!("Invalid video.", "Vídeo inválido."))?;
    let images: Vec<(String, Vec<u8>)> = images.into_iter()
        .map(|(n, b)| Ok((n, base64::engine::general_purpose::STANDARD.decode(b).map_err(err)?)))
        .collect::<Res<_>>()?;
    let start = library::thumb_prefix(&video);
    for old in library::thumbnails(&video) {
        std::fs::remove_file(old).map_err(err)?; // a previous run may have used other styles
    }
    std::fs::create_dir_all(folder.join("thumbnails")).map_err(err)?;
    for (i, (style, bytes)) in images.into_iter().enumerate() {
        std::fs::write(folder.join("thumbnails").join(format!("{start}{:02}_{}.jpg", i + 1, plan::safe(&style))), bytes).map_err(err)?;
    }
    Ok(library::thumbnails(&video))
}

/// Bytes of a JPG/PNG, for the interface to show.
#[tauri::command(async)]
fn image(path: PathBuf) -> Res<tauri::ipc::Response> {
    let ext = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    if !["jpg", "jpeg", "png"].contains(&ext.as_str()) {
        return Err(tr!("Unsupported image format.", "Formato de imagem não suportado.").into());
    }
    Ok(tauri::ipc::Response::new(std::fs::read(path).map_err(err)?))
}

/// Turns on what is behind the window, for its glass, with the tone of a theme. False: this Windows does not have it.
#[tauri::command]
fn glass(handle: AppHandle, on: bool, dark: bool) -> Res<bool> {
    let window = handle.get_window("main").ok_or("no window")?.hwnd().map_err(err)?;
    Ok(glass::set(handle, window, on, dark))
}

/// The WebView owns the page zoom. Windows owns the window bounds, including
/// snapped layouts and per-monitor DPI changes.
#[tauri::command]
fn zoom(page: tauri::Webview, percent: u32) -> Res<()> {
    page.set_zoom(f64::from(percent) / 100.0).map_err(err)
}

/// Opens Explorer with the file selected.
#[tauri::command]
fn reveal(path: PathBuf) -> Res<()> {
    use std::os::windows::process::CommandExt;
    if !path.exists() {
        return Err(t!("The file is no longer at {}.", "O arquivo não está mais em {}.", path.display()));
    }
    std::process::Command::new("explorer").raw_arg(format!("/select,\"{}\"", path.display())).spawn().map_err(err)?;
    Ok(())
}

/// Plays a video or opens a folder with the user's default program.
#[tauri::command]
fn open(path: PathBuf) -> Res<()> {
    if !path.is_dir() && !path.extension().is_some_and(|e| ["mp4", "txt", "jpg", "png"].iter().any(|x| e.eq_ignore_ascii_case(x))) {
        return Err(tr!("That file cannot be opened.", "Não dá para abrir esse arquivo.").into());
    }
    if !path.exists() {
        return Err(t!("The file is no longer at {}.", "O arquivo não está mais em {}.", path.display()));
    }
    std::process::Command::new("explorer").arg(path).spawn().map_err(err)?;
    Ok(())
}

/// The upload page of a site in a window of the app. It only shows the site: the app's commands are not available there.
#[tauri::command(async)]
fn open_upload(handle: AppHandle, site: String) -> Res<()> {
    let (title, page) = match site.as_str() {
        "youtube" => ("YouTube", "https://www.youtube.com/upload"),
        "instagram" => ("Instagram", "https://www.instagram.com/"), // it has no page of its own for it: the button Create opens it
        "tiktok" => ("TikTok", "https://www.tiktok.com/tiktokstudio/upload"),
        _ => return Err(t!("Unknown service: {site}", "Serviço desconhecido: {site}")),
    };
    if let Some(w) = handle.get_webview_window(&site) {
        let _ = w.unminimize();
        return w.set_focus().map_err(err);
    }
    let url = tauri::WebviewUrl::External(page.parse().map_err(err)?);
    tauri::WebviewWindowBuilder::new(&handle, &site, url).title(title).inner_size(1180.0, 780.0).center()
        .disable_drag_drop_handler() // or Tauri keeps the files dropped there, and the site never sees them
        .build().map_err(err)?;
    Ok(())
}

/// Whether this copy of the app can publish on YouTube, the channel, and the video on its way.
#[tauri::command(async)]
fn youtube(state: State<youtube::Youtube>) -> Value {
    json!({ "ready": youtube::ready(), "channel": youtube::channel(), "upload": state.now() })
}

/// The keys of the person's project in Google Cloud; empty ones take them off.
#[tauri::command(async)]
fn youtube_keys(state: State<youtube::Youtube>, id: String, secret: String) -> Res<()> {
    youtube::set_keys(&state, &id, &secret)
}

/// Waits for the person to sign in, in their browser, and brings the app back to the front.
#[tauri::command(async)]
fn youtube_sign_in(handle: AppHandle, state: State<youtube::Youtube>) -> Res<()> {
    let done = youtube::sign_in(&state);
    if let Some(w) = handle.get_webview_window("main") {
        let _ = w.set_focus();
    }
    done
}

#[tauri::command(async)]
fn youtube_sign_out(state: State<youtube::Youtube>) -> Res<()> {
    youtube::sign_out(&state)
}

#[tauri::command(async)]
fn publish(handle: AppHandle, entry: library::Entry, privacy: String, kids: bool, publish_at: Option<String>) -> Res<()> {
    youtube::publish(handle, entry, privacy, kids, publish_at)
}

#[tauri::command(async)]
fn stop_publishing(state: State<youtube::Youtube>) {
    state.stop()
}

#[tauri::command(async)]
fn youtube_studio(handle: AppHandle, channel: String, video: String, days: u32, page: String) -> Res<Value> {
    youtube::studio(handle, channel, video, days, page)
}

#[tauri::command(async)]
fn youtube_dashboard(days: u32, video: String) -> Res<Value> {
    youtube::dashboard(days, &video)
}

#[tauri::command(async)]
fn youtube_reach(days: u32, enable: bool) -> Res<Value> {
    youtube::reach(days, enable)
}

#[tauri::command]
fn youtube_visit(video: String, studio: bool, edit: Option<bool>) -> Res<()> {
    if edit == Some(true) { return youtube::edit_schedule(&video) }
    youtube::visit(&video, studio)
}

#[tauri::command(async)]
fn sync_youtube_uploads() -> Res<(usize, usize)> {
    youtube::sync_uploads()
}

#[tauri::command]
fn open_published(state: State<youtube::Youtube>) -> Res<()> {
    youtube::open(&state)
}

/// Whether the user is signed in to each service.
#[tauri::command(async)]
fn accounts(handle: AppHandle) -> Res<accounts::Accounts> {
    accounts::list(&handle)
}

#[tauri::command(async)]
fn sign_in(handle: AppHandle, service: String) -> Res<bool> {
    accounts::sign_in(&handle, &service)
}

#[tauri::command(async)]
fn sign_out(handle: AppHandle, service: String) -> Res<()> {
    accounts::sign_out(&handle, &service)
}

/// The programs the app needs, and whether this PC has them.
#[tauri::command(async)]
fn tools() -> Vec<Value> {
    tools::list(&Settings::load())
}

#[tauri::command(async)]
fn install_tools(handle: AppHandle, ids: Vec<String>) -> Res<()> {
    tools::install(&ids, &|id, done, total| { let _ = handle.emit("tool", (id, done, total)); })
}

#[tauri::command(async)]
fn media_info(handle: AppHandle, url: String) -> Res<downloads::Media> {
    let cookies = accounts::youtube_cookies_file(&handle);
    downloads::info(&url, cookies.as_deref())
}

#[tauri::command(async)]
fn downloads(state: State<downloads::Downloads>) -> Vec<downloads::Download> {
    state.list()
}

#[tauri::command(async)]
fn download(handle: AppHandle, url: String, title: String, video: bool, quality: u32) -> Res<u32> {
    downloads::start(&handle, url, title, video, quality)
}

/// Stops one that is running, or takes a finished one off the list (the file stays).
#[tauri::command(async)]
fn drop_download(handle: AppHandle, id: u32) {
    downloads::remove(&handle, id);
}

// ---------- optimization ----------

/// Event "load" every second while the tab is open; it also comes while CS2 is.
#[tauri::command]
fn watch_load(window: tauri::Window, on: bool) {
    optimize::watch(window.label(), on);
}

#[tauri::command]
fn fps_facts() -> fps::Fps {
    fps::read()
}

#[tauri::command]
async fn clean_ram() -> Res<optimize::Freed> {
    tauri::async_runtime::spawn_blocking(optimize::clean_ram).await.map_err(err)? // waits for the prompt of Windows
}

#[tauri::command(async)]
fn clean_temp() -> optimize::Cleaned {
    optimize::clean_temp()
}

#[tauri::command(async)]
fn bin_size() -> Res<optimize::Bin> {
    optimize::bin_size()
}

#[tauri::command(async)]
fn empty_bin() -> Res<()> {
    optimize::empty_bin()
}

#[tauri::command(async)]
fn windows_status() -> optimize::Status {
    optimize::windows_status()
}

#[tauri::command]
fn open_windows_page(page: String) -> Res<()> {
    optimize::open_windows_page(&page)
}

fn show(handle: &AppHandle) {
    if let Some(w) = handle.get_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

/// Icon by the clock. Unless the settings say otherwise, closing the window leaves the app there.
fn tray_menu(handle: &AppHandle) -> tauri::Result<tauri::menu::Menu<tauri::Wry>> {
    let item = |id: &str, text: &str| tauri::menu::MenuItem::with_id(handle, id, text, true, None::<&str>);
    tauri::menu::Menu::with_items(handle, &[&item("open", tr!("Open", "Abrir"))?, &item("quit", tr!("Quit", "Sair"))?])
}

fn tray(app: &tauri::App) -> tauri::Result<()> {
    use tauri::tray::{MouseButton, TrayIconBuilder, TrayIconEvent};
    TrayIconBuilder::with_id("main")
        .icon(app.default_window_icon().unwrap().clone())
        .tooltip("CS2 Highlights")
        .menu(&tray_menu(app.handle())?)
        .show_menu_on_left_click(false)
        .on_menu_event(|handle, e| {
            if e.id() == "open" {
                return show(handle);
            }
            let handle = handle.clone();
            std::thread::spawn(move || quit(handle.clone(), handle.state::<App>()));
        })
        .on_tray_icon_event(|tray, e| {
            if let TrayIconEvent::Click { button: MouseButton::Left, .. } = e {
                show(tray.app_handle());
            }
        })
        .build(app)?;
    Ok(())
}

pub fn main() {
    lang::set(&Settings::load().language);
    let args: Vec<_> = std::env::args_os().collect();
    if args.len() == 3 && args[1] == "--matches" {
        std::process::exit(matches::child(Path::new(&args[2])));
    }
    if args.len() == 2 && args[1] == "--clean-ram" {
        std::process::exit(optimize::child());
    }
    std::panic::set_hook(Box::new(|p| log(&format!("INTERNAL ERROR: {p}"))));
    if let Err(e) = songs::bring() { log(&format!("Songs: {e}")) } // before the interface reads the settings
    let mut app = tauri::Builder::default();
    if std::env::var_os("CS2HL_DATA").is_none() { // a test runs next to the user's own
        app = app.plugin(tauri_plugin_single_instance::init(|handle, _, _| show(handle)));
    }
    app.plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .manage(App::default())
        .manage(overlay::Overlay::default())
        .manage(clips::Clips::default())
        .manage(replay::Replay::default())
        .manage(replay::Preview::default())
        .manage(record::Record::default())
        .manage(downloads::Downloads::default())
        .manage(youtube::Youtube::default())
        .on_window_event(|window, event| if window.label() == "main" {
            if matches!(event, tauri::WindowEvent::Resized(_) | tauri::WindowEvent::Focused(true)) { optimize::sync_visibility(window.app_handle()) }
            if matches!(event, tauri::WindowEvent::Moved(_) | tauri::WindowEvent::Resized(_) | tauri::WindowEvent::Focused(true)) { glass::follow() }
        })
        .setup(|app| {
            // Here only the first app of this folder is left: another one could be recording.
            if let Err(e) = cs2::recover_settings() { log(&format!("CS2 settings not put back: {e}")) }
            if let Ok(cs2) = steam::find_cs2(&Settings::load().cs2_dir) { steam::drop_parts(&steam::replays_dir(&cs2)) }
            tray(app)?;
            let handle = app.handle().clone();
            overlay::init(&handle);
            replay::run(handle.clone(), log);
            record::init(&handle, log);
            optimize::run(handle.clone(), log);
            clips::run(handle.clone(), move || handle.state::<App>().busy.load(Relaxed), log);
            Ok(())
        })
        .register_asynchronous_uri_scheme_protocol("skin", |cx, request, answer| {
            let (handle, path) = (cx.app_handle().clone(), request.uri().path().trim_start_matches('/').to_string());
            tauri::async_runtime::spawn_blocking(move || {
                let image = handle.state::<App>().skins.image(&path);
                let r = tauri::http::Response::builder().status(if image.is_ok() { 200 } else { 404 }).header("Cache-Control", "max-age=86400");
                answer.respond(r.body(image.unwrap_or_default()).unwrap());
            });
        })
        .invoke_handler(tauri::generate_handler![
            overlay::overlay_options, overlay::overlay_toggle, overlay::strategy_page,
            nades::nade_maps, nades::nade_list, nades::nade_radars, nades::nade_source, nades::nade_details, nades::nade_cancel,
            settings, save_settings, language, demos, refresh_matches, download_demo, open_demo, find_by_code, summary, players, analyze, preview, start, skins,
            cancel, quit, check_update, install_update, stats, add_stats, match_report, coach, refresh_history, play_chime, clips, files_to_move, change_folders, delete_clip, replay_state, replay_windows, replay_restore, replay_preview, replay_preview_stop, replay_save, replay_delete, record_state, record_start, record_stop, record_discard, record_delete, videos, save_video, set_published, set_hidden, delete_video, make_shorts, short_rounds, texts, thumb_source, save_thumbs, cover, image, glass, reveal,
            zoom, watch_load, fps_facts, clean_ram, clean_temp, bin_size, empty_bin, windows_status, open_windows_page,
            open, accounts, sign_in, sign_out, open_upload, youtube, youtube_keys, youtube_sign_in, youtube_sign_out, publish, stop_publishing, open_published, youtube_studio, youtube_dashboard, youtube_reach, youtube_visit, sync_youtube_uploads, open_music, place_music, close_music, playing_song, tools, install_tools, media_info, downloads, download, drop_download
        ])
        .run(tauri::generate_context!())
        .expect("could not open the window");
}

#[cfg(test)]
mod tests;

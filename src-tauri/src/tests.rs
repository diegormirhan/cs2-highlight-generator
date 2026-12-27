//! Checks on the real demos of this PC (skipped where they don't exist) and, with --ignored, on the real CS2.
use super::*;

/// A value of this PC: the environment, or the .env file in the project's folder.
pub fn local(key: &str) -> Option<String> {
    let file = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../.env")).unwrap_or_default();
    let line = || file.lines().find_map(|l| l.split_once('=').filter(|(k, _)| k.trim() == key).map(|(_, v)| v.trim().trim_matches(['"', '\'']).to_string()));
    std::env::var(key).ok().or_else(line).filter(|v| !v.is_empty())
}

pub fn me() -> Option<String> {
    local("STEAMID").or_else(steam::my_steamid64)
}

fn local_demo(code: &str) -> Option<PathBuf> {
    let demos = steam::list_demos(&steam::replays_dir(&steam::find_cs2("").ok()?));
    demos.into_iter().find(|d| d.to_string_lossy().contains(code))
}

/// Dumps the analysis of every local demo, to compare with the Python version.
/// cargo test --release dump -- --ignored --nocapture
#[test]
#[ignore]
fn dump() {
    let out: Vec<Value> = steam::list_demos(&steam::replays_dir(&steam::find_cs2("").unwrap())).iter().map(|d| {
        let t = std::time::Instant::now();
        let s = demo::summary(d).unwrap();
        let i = demo::parse(d, &me().unwrap());
        eprintln!("{} {:.1}s", d.file_name().unwrap().to_string_lossy(), t.elapsed().as_secs_f64());
        json!({ "demo": d.file_name().unwrap().to_string_lossy(), "summary": s, "info": i.ok() })
    }).collect();
    std::fs::write(std::env::var("DUMP").unwrap(), serde_json::to_string(&out).unwrap()).unwrap();
}

/// How every round of every local demo is rated: cargo test --release impact -- --ignored --nocapture
#[test]
#[ignore]
fn impact() {
    for d in steam::list_demos(&steam::replays_dir(&steam::find_cs2("").unwrap())) {
        let Ok(i) = demo::parse(&d, &me().unwrap()) else { continue };
        eprintln!("== {} {} over {:?} last end {:?}", i.maps[0], d.file_name().unwrap().to_string_lossy(), i.over, i.rounds.values().last().map(|r| r.end));
        let cut = plan::cut(&i);
        for r in i.rounds.values().filter(|r| !r.kills.is_empty()) {
            let n = plan::impact(r);
            let ks: Vec<String> = r.kills.iter().map(|k| format!("{:.0}s {} sw{:.2} hp{} {}/{}{}{}", (k.tick - r.start) as f64 / 64.0, k.weapon, k.swing, k.hp, k.gear.0, k.gear.1, if k.opening { " OPEN" } else { "" }, plan::tags(k).iter().map(|t| format!(" {t}")).collect::<String>())).collect();
            eprintln!("{} R{:02} {n:5.1} {:14} {}{} | {}", if n >= cut { "*" } else { " " }, r.num, r.label(), if r.won { "W" } else { "L" }, if r.tight { "!" } else { " " }, ks.join(" ; "));
        }
    }
}

/// Records clips with the real CS2, hidden: nothing may take the focus, show a window or play on the speakers.
/// Several matches: DEMO=a,b ROUNDS=3,1005 (round 5 of the second one).
/// [SET='{"shake": true}'] OUT=<folder> [HUD=1] [MUSIC=<file>] [BIG='{"3": "dive", "5": null}'] [SHORTS=5 or SHORT_ROUNDS=[[3],[5,1005]]] [SKINS='{"gun 7": "paint=675 wear=0.01"}'] DEMO=<part of the name> [ROUNDS=21,22] cargo test --release real_cs2 -- --ignored --nocapture
#[test]
#[ignore]
fn real_cs2() {
    use windows::Win32::UI::WindowsAndMessaging::*;
    let paths: Vec<PathBuf> = local("DEMO").expect("fill in DEMO in .env").split(',').map(|d| local_demo(d).unwrap()).collect();
    let out = PathBuf::from(std::env::var("OUT").unwrap());
    let s = Settings { chosen: std::env::var("BIG").map_or(Default::default(), |b| serde_json::from_str(&b).unwrap()), clean_hud: std::env::var("HUD").is_err(), output_dir: out.to_string_lossy().into(), music: std::env::var("MUSIC").unwrap_or_default(), skins: std::env::var("SKINS").ok().map(|s| serde_json::from_str(&s).unwrap()), shorts: std::env::var("SHORTS").map_or(1, |n| n.parse().unwrap()), short_rounds: std::env::var("SHORT_ROUNDS").map_or(vec![], |r| serde_json::from_str(&r).unwrap()), ..Settings::parse(&std::env::var("SET").unwrap_or_default()) };
    let info = demo::join(paths.iter().map(|p| demo::parse(p, &me().unwrap()).unwrap()).collect());
    let play = || info.rounds.values().find(|r| r.kills.len() > 3 || r.clutch > 0).unwrap().num; // has slow motion
    let rounds: Vec<i32> = std::env::var("ROUNDS").map_or_else(|_| vec![info.kills[0].round, play()], |r| r.split(',').map(|n| n.parse().unwrap()).collect());
    let skip = info.kills.iter().filter(|k| !rounds.contains(&k.round)).map(|k| k.tick).collect();
    let (stop, seen) = (Arc::new(AtomicBool::new(false)), Arc::new(Mutex::new((0, 0f32, 0))));
    let (stop2, seen2) = (stop.clone(), seen.clone());
    let t = std::time::Instant::now();
    let watch = std::thread::spawn(move || {
        while !stop2.load(Relaxed) {
            let ours = win::pids("cs2.exe");
            let mut pid = 0;
            unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid)) };
            let visible = unsafe { FindWindowW(None, windows::core::w!("Counter-Strike 2")) }.is_ok();
            let mut s = seen2.lock().unwrap();
            s.0 += ours.contains(&pid) as i32;
            s.2 += visible as i32;
            if let Some(v) = ours.first().and_then(|p| win::peak(*p)) {
                s.1 = s.1.max(v);
                if v > 0.001 {
                    eprintln!("[{:6.1}] som nas caixas: {v:.4}", t.elapsed().as_secs_f64());
                }
            }
            drop(s);
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
    });
    let say = |m: &str| eprintln!("[{:6.1}] {m}", t.elapsed().as_secs_f64());
    let r = pipeline::run(&s, &paths, &info, &skip, &say, &|d, n| eprintln!("         {d}/{n}"), &Default::default());
    stop.store(true, Relaxed);
    watch.join().unwrap();
    let (focus, peak, visible) = *seen.lock().unwrap();
    eprintln!("stole the focus: {focus}x | window visible: {visible}x | loudest at the speakers: {peak:.4}");
    let o = r.unwrap();
    eprintln!("{:?} falhas: {:?} quadro: {:?}", o.videos, o.failed, pipeline::thumb_frames(&o, 0).unwrap().frame);
    assert!(o.failed.is_empty() && focus == 0 && visible == 0 && !win::is_running("cs2.exe"));
}

/// A clip already recorded, again with the settings of now, to compare: OUT=<folder> CLIP=<file name> SIZE=2560x1440 [SHARP=1]
/// cargo test --release same_clip -- --ignored --nocapture
#[test]
#[ignore]
fn same_clip() {
    let (out, clip) = (PathBuf::from(std::env::var("OUT").unwrap()), std::env::var("CLIP").unwrap());
    let c = regex::Regex::new(r"^R(\d+)_.*_(\d+)-(\d+)\.mp4$").unwrap().captures(&clip).unwrap();
    let (round, start, end): (i32, i32, i32) = (c[1].parse().unwrap(), c[2].parse().unwrap(), c[3].parse().unwrap());
    let (w, h) = std::env::var("SIZE").unwrap().split_once('x').map(|(w, h)| (w.parse().unwrap(), h.parse().unwrap())).unwrap();
    let s = Settings { width: w, height: h, clean_hud: false, blur: std::env::var("SHARP").is_err(), bitrate: "60M".into(), focus: true, sky: "storm".into(), ..Default::default() };
    let demo = local_demo(&local("DEMO").unwrap()).unwrap();
    let info = demo::parse(&demo, &me().unwrap()).unwrap();
    let jobs = plan::build(&info, &s, &HashSet::new()).me;
    let j = jobs.iter().find(|j| j.round == round && j.kills.iter().all(|k| (start..end).contains(&k.tick))).expect("another demo");
    let j = plan::Job { lead: start, start, end, stop: end, cut: (start, end), slow: false, cine: None, ..j.clone() };
    let encoder = post::pick_encoder(&s.ffmpeg_path().unwrap(), &s.encoder);
    let t = std::time::Instant::now();
    let say = |m: &str| eprintln!("[{:6.1}] {m}", t.elapsed().as_secs_f64());
    let mut cs2 = cs2::Session::open(&s, &encoder, &demo, &out.join("console.log"), &Default::default(), &say).unwrap();
    say("recording");
    assert!(cs2.record(&j, &out.join("clip.mp4"), None).unwrap());
    say("done");
    drop(cs2);
    for (filter, weather, vertical) in [("cinema", "", false), ("cold", "snow", false)] {
        let s = Settings { filter: filter.into(), weather: weather.into(), ..s.clone() };
        let c = post::Clip { path: out.join("clip.mp4"), from: 6.0, to: 15.0, ..Default::default() };
        post::compile_video(&s, &s.ffmpeg_path().unwrap(), &encoder, post::Edit { clips: vec![c], vertical, ..Default::default() }, &out.join(format!("{filter}.mp4")), &Default::default()).unwrap();
        say(filter);
    }
}

/// What the songs of this PC are understood as, and how a real match fits them:
/// [DEMO=<part of the name>] [SONGS=<folder>] cargo test --release real_songs -- --ignored --nocapture
#[test]
#[ignore]
fn real_songs() {
    let ff = Settings::default().ffmpeg_path().unwrap();
    let demo = local_demo(&local("DEMO").unwrap()).unwrap();
    let info = demo::parse(&demo, &me().unwrap()).unwrap();
    let folder = std::env::var("SONGS").map_or(Settings::load().download_dir.into(), PathBuf::from);
    for song in std::fs::read_dir(folder).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "mp3")) {
        let s = Settings { music: song.to_string_lossy().into(), ..Default::default() };
        let t = std::time::Instant::now();
        let m = music::Music::load(&ff, &song).unwrap();
        let heard = t.elapsed().as_secs_f64();
        let t = std::time::Instant::now();
        let p = pipeline::plan(&info, &s, &HashSet::new(), Some(&m), &|j| cine::free(std::slice::from_ref(&demo), &info, j), &|_| true, &Default::default());
        eprintln!("   {:?} em {:?}", p.big, p.rounds);
        eprintln!("== {}\n   {} | ouvir {heard:.1}s, planejar {:.2}s, video {:.0}s", song.file_stem().unwrap().to_string_lossy(), m.describe(), t.elapsed().as_secs_f64(), pipeline::duration(&p, &s));
        pipeline::report(&p, &s, &m);
    }
}

#[test]
#[ignore]
fn real_round_effects() {
    let paths: Vec<PathBuf> = local("DEMO").unwrap().split(',').map(|d| local_demo(d).unwrap()).collect();
    let info = demo::join(paths.iter().map(|p| demo::parse(p, &me().unwrap()).unwrap()).collect());
    let s = Settings { weather: "rain".into(), only_highlights: false, order: "match".into(), intro: false, ..Default::default() };
    let p = pipeline::plan(&info, &s, &HashSet::new(), None, &|j| cine::free(&paths, &info, j), &|j| cine::outdoors(&paths, &info, j), &Default::default());
    assert_eq!(p.rounds.len(), p.can.len());
    for (effect, i) in &p.big { assert!(p.can[*i].contains(effect)) }
    for (r, c) in p.rounds.iter().zip(&p.can) { println!("{r} {} {:?}", info.rounds[r].label(), c) }
}

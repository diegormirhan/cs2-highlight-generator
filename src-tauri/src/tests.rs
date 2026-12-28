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

/// CLIPS=<folder with mp4 files> cargo test --release probe_clips -- --ignored --nocapture
#[test]
#[ignore]
fn probe_clips() {
    let ff = Settings::default().ffmpeg_path().unwrap();
    let dir = local("CLIPS").unwrap();
    let files: Vec<_> = std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "mp4")).collect();
    assert!(!files.is_empty());
    let read = || {
        let start = std::time::Instant::now();
        let results: Vec<_> = files.iter().map(|p| post::probe(&ff, p).unwrap()).collect();
        eprintln!("{} clips in {:?}", files.len(), start.elapsed());
        results
    };
    assert_eq!(read(), read());
}

/// DEMO=code[,code...] cargo test --release reopen_matches -- --ignored --nocapture
#[test]
#[ignore]
fn reopen_matches() {
    let paths: Vec<_> = local("DEMO").unwrap().split(',').map(|code| local_demo(code).unwrap()).collect();
    let id = me().unwrap();
    let read = || {
        let start = std::time::Instant::now();
        let mut matches = vec![];
        for p in &paths {
            let roster = demo::players(p).unwrap();
            let info = demo::parse(p, &id).unwrap();
            matches.push((roster, info));
        }
        eprintln!("{} demos in {:?}", matches.len(), start.elapsed());
        serde_json::to_value(matches).unwrap()
    };
    assert_eq!(read(), read());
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

/// Check individual sightlines throughout each demo, including places where we never leave cover.
#[test]
#[ignore]
fn real_rain_sightlines() {
    for name in local("DEMO").unwrap().split(',') {
        let path = local_demo(name).unwrap();
        let info = demo::parse(&path, &me().unwrap()).unwrap();
        let walls = cams::walls_of(&info.maps[0]).unwrap();
        let rounds: Vec<_> = info.rounds.values().filter_map(|r| {
            Some((r.my_slot?, r.start + 128, r.my_death.unwrap_or(r.end).min(r.end)))
        }).collect();
        let tracks = cine::tracks(&path, rounds.iter().flat_map(|&(_, a, b)| (a..b).step_by(320)).collect()).unwrap();
        let open = |p: &[f64; 3]| walls.clear(p, &[p[0], p[1], p[2] + 4096.]);
        let (mut outside, mut covered, mut openings, mut inclined) = (0, 0, 0, 0);
        for (slot, a, b) in rounds {
            let Some((ticks, points)) = tracks.get(&i64::from(slot)) else { continue };
            for (&t, p) in ticks.iter().zip(points).filter(|&(&t, _)| (a..b).contains(&(t as i32))) {
                let eye = [p[0], p[1], p[2] + cine::EYE];
                let events = extra::rains(&walls, &[vec![(t as i32, slot, eye, eye, p[4])]]);
                if open(&eye) {
                    outside += 1;
                    assert!(matches!(events[0].rain, Some((_, extra::Rain::Start([0., 0., 0.])))));
                } else if let Some((_, extra::Rain::Start(offset))) = events.first().and_then(|e| e.rain) {
                    let source = std::array::from_fn(|k| eye[k] + f64::from(offset[k]));
                    assert!(offset[0].hypot(offset[1]) > 390. && open(&source) && walls.clear(&eye, &source),
                        "{} tick {t}", info.maps[0]);
                    openings += 1;
                    if offset[2] != 0. { inclined += 1 }
                } else {
                    assert!(events.is_empty());
                    covered += 1;
                }
            }
        }
        eprintln!("{} outside={outside} covered={covered} openings={openings} inclined={inclined}", info.maps[0]);
        assert!(outside + covered + openings > 0);
    }
}

/// One crossing from cover to daylight per map. SLOPE=1 selects a view blocked at eye height.
#[test]
#[ignore]
fn real_doorways() {
    let slope = std::env::var_os("SLOPE").is_some();
    let out = PathBuf::from(std::env::var("OUT").unwrap());
    std::fs::create_dir_all(&out).unwrap();
    let copies = tempfile::tempdir().unwrap();
    let s = Settings { weather: "rain".into(), sky: "storm".into(), clean_hud: true, fps: 60, ..Default::default() };
    let encoder = post::pick_encoder(&s.ffmpeg_path().unwrap(), &s.encoder);
    let say = |m: &str| eprintln!("{m}");
    let cancel = Arc::new(AtomicBool::new(false));
    let mut idle = None;
    let mut done = HashSet::new();
    let mut clips = vec![];
    for name in local("DEMO").unwrap().split(',') {
        let path = local_demo(name).unwrap();
        let Ok(info) = demo::parse(&path, &me().unwrap()) else { continue };
        let map = &info.maps[0];
        if done.contains(map) { continue }
        let walls = cams::walls_of(map).unwrap();
        let rounds = info.rounds.values().filter_map(|r| Some((r.my_slot?, r.start+128, r.my_death.unwrap_or(r.end).min(r.end)-128))).collect::<Vec<_>>();
        let ticks = rounds.iter().flat_map(|&(_,a,b)| (a..b).step_by(16)).collect();
        let tracks = cine::tracks(&path, ticks).unwrap();
        let mut found = None;
        'search: for &(slot, a, b) in &rounds {
            let Some((ticks, points)) = tracks.get(&i64::from(slot)) else { continue };
            for i in ticks.partition_point(|t| *t < a as f64)..ticks.partition_point(|t| *t < b as f64).saturating_sub(8) {
                let eye = |k: usize| [points[k][0], points[k][1], points[k][2] + cine::EYE];
                let open = |p: [f64;3]| walls.clear(&p, &[p[0],p[1],p[2]+4096.]);
                let (p,q) = (eye(i), eye(i+7));
                let (sin,cos) = points[i][4].to_radians().sin_cos();
                if (q[0]-p[0])*cos+(q[1]-p[1])*sin < 160. || open(p) || open(eye(i+2)) || !open(q) { continue }
                let t = ticks[i] as i32;
                let probe = extra::rains(&walls, &[vec![(t,slot,p,p,points[i][4])]]);
                if let Some((_,extra::Rain::Start(offset))) = probe.first().and_then(|e| e.rain) {
                    if slope && offset[2] == 0. { continue }
                    let source = std::array::from_fn(|k| p[k]+f64::from(offset[k]));
                    assert!(open(source) && walls.clear(&p, &source));
                    found = Some((slot,t));
                    break 'search;
                }
            }
        }
        let Some((slot,t)) = found else { eprintln!("No crossing in {map} {name}"); continue };
        eprintln!("Crossing {map} {name} tick {t}");
        let (start,end) = (t-96,t+224);
        let template = plan::build(&info,&s,&HashSet::new()).me.into_iter().next().unwrap();
        let job = plan::Job { start, end, slot, lead:start-128, cut:(start,end), stop:end, round_end:end+128,
            slow:false, switches:vec![], cine:None, ..template };
        let (extras, wet) = pipeline::rain(&path,map,std::slice::from_ref(&job),&[None]).unwrap();
        let copy = copies.path().join(format!("{map}.dem"));
        extra::copy(&path,&copy,&extras).unwrap();
        let mut session = cs2::Session::next(idle,&s,&encoder,&copy,&out.join(format!("{map}.log")),&cancel,&say).unwrap();
        let video = out.join(format!("{map}.mp4"));
        assert!(session.record_wet(&job,&video,None,&wet[0], &[], &|_| {}).unwrap());
        assert!(video.with_extension("wet").is_file(), "{map}");
        idle = Some(session);
        done.insert(map.clone());
        clips.push(post::Clip { path: video, to: 5.0, round: clips.len() as i32 + 1, ..Default::default() });
    }
    drop(idle);
    eprintln!("Recorded {done:?}");
    assert!(!done.is_empty());
    let s = Settings { width: 1920, height: 1080, crossfade: 0.0, ..s };
    post::compile_video(&s, &s.ffmpeg_path().unwrap(), &encoder, post::Edit { clips, ..Default::default() }, &out.join("doorways.mp4"), &Default::default()).unwrap();
}

/// The transitions over clips already recorded, without CS2. A line of CLIPS is "from;to;second of the kill;path", with "slow" at
/// its end; JOINS says the kinds, or the scenes and SONG choose them:
/// CLIPS=<file> OUT=<video> [JOINS=Scope,Wide] [SONG=<mp3>] [TALL=1] cargo test --release real_transitions -- --ignored --nocapture
#[test]
#[ignore]
fn real_transitions() {
    use transitions::Kind::*;
    let s = Settings { encoder: "libx264".into(), bitrate: "14M".into(), ..Default::default() };
    let ff = s.ffmpeg_path().unwrap();
    let list = std::fs::read_to_string(local("CLIPS").unwrap()).unwrap();
    let clips: Vec<post::Clip> = list.lines().filter(|l| !l.is_empty()).enumerate().map(|(i, l)| {
        let p: Vec<&str> = l.split(';').collect();
        let [from, to, kill] = [0, 1, 2].map(|i| p[i].parse::<f64>().unwrap());
        let kills = if kill > 0.0 { vec![kill] } else { vec![] };
        post::Clip { path: p[3].into(), from, to, slow: kills.first().copied().filter(|_| p.contains(&"slow")), kills, round: i as i32, least: (1.0, 0.45), weight: 0.5, ..Default::default() }
    }).collect();
    let joins: Vec<_> = local("JOINS").map_or(vec![], |j| j.split(',').map(|j| [Cut, Fade, Scope, Wide, Flash, Turn, Weapon, Focus].into_iter().find(|k| format!("{k:?}") == j).unwrap()).collect());
    let song = local("SONG").map(|m| music::Music::load(&ff, std::path::Path::new(&m)).unwrap());
    for w in clips.windows(2) {
        let (a, b) = transitions::see(&ff, &w[0], &w[1], s.crossfade);
        eprintln!("{:?}\n  {a:?}\n  {b:?}", transitions::choose(None, &a, &b, &[]));
    }
    let start = std::time::Instant::now();
    let vertical = local("TALL").is_some();
    post::compile_video(&s, &ff, "libx264", post::Edit { clips, joins, vertical, music: song.as_ref(), ..Default::default() }, std::path::Path::new(&local("OUT").unwrap()), &Default::default()).unwrap();
    eprintln!("made in {:?}", start.elapsed());
}

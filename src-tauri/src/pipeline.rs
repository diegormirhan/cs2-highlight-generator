//! End-to-end run: plan -> record (one hidden CS2 session) -> join the clips. UI-agnostic.
use crate::config::{err, Res, Settings};
use crate::cs2::{Say, Session};
use crate::extra::Extra;
use crate::demo::{Info, Kill, Round, ROUNDS, TICKRATE};
use crate::effects::{self, Big, History};
use crate::music::{self, Music};
use crate::plan::{self, Job, Kind, Plan};
use crate::post::{self, Clip, Edit, cancelled, CUT, SLOW};
use crate::library;
use chrono::{DateTime, Local};
use serde::Serialize;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;

/// (final video, clips folder, what the opening calls it)
fn names(kind: Kind) -> (&'static str, &'static str, [&'static str; 2]) {
    match kind {
        Kind::Me => ("meus_highlights.mp4", "meu_pov", ["BEST", "PLAYS"]),
        Kind::Victim => ("pov_vitimas.mp4", "pov_vitimas", ["", ""]),
        Kind::Match => ("partida_inteira.mp4", "partida", ["FULL", "MATCH"]),
        Kind::Replay => ("replay.mp4", "replay", ["", ""]),
        Kind::Short => ("short.mp4", "", ["", ""]), // made of the Me clips
    }
}

/// `roots`: the folder of each match. A clip stays in the one of its match, for any video to use.
fn clip_path(roots: &[PathBuf], j: &Job) -> PathBuf {
    roots[j.of()].join(names(j.kind).1).join(format!("{}.mp4", j.name))
}

/// The other side of the split screen of `j`: the same ticks, as the victim of its last kill sees them.
fn beside(info: &Info, j: &Job) -> Job {
    let mut b = Job { name: format!("{}_lado", j.name), kind: Kind::Victim, slot: j.kills[j.kills.len() - 1].victim_slot, switches: vec![], ..j.clone() };
    plan::finish(info, &mut b); // he may be flashed where it starts
    b
}

/// meus_highlights.mp4, then meus_highlights_2.mp4…: another run of the same demo never overwrites the earlier video.
fn new_name(path: PathBuf) -> PathBuf {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let numbered = (2..).map(|n| path.with_file_name(format!("{stem}_{n}.mp4")));
    std::iter::once(path.clone()).chain(numbered).find(|p| !p.exists()).unwrap()
}

/// When a demo was downloaded, as the folder of its match says.
pub fn minute(demo: &Path) -> Res<String> {
    let time: DateTime<Local> = demo.metadata().and_then(|m| m.modified()).map_err(err)?.into();
    Ok(time.format("%Y-%m-%d_%H%M").to_string())
}

fn output_folder(s: &Settings, demo: &Path, map: &str) -> Res<PathBuf> {
    Ok(Path::new(&s.output_dir).join(plan::safe(&format!("{}_{map}", minute(demo)?))))
}

/// The matches of the videos still in the videos folder, Shorts aside: the files of their demos and, for a video from before
/// those were written down, the minute and map of its folder. The clips, which stay when a video is deleted, do not count.
pub fn made(output_dir: &Path) -> (HashSet<String>, Vec<(String, String)>) {
    let (mut demos, mut folders) = (HashSet::new(), vec![]);
    for home in library::matches(output_dir) {
        let files = std::fs::read_dir(&home).into_iter().flatten().flatten().map(|f| f.path());
        for video in files.filter(|f| library::kind_of(f).is_some_and(|k| k != Kind::Short)) {
            let of = library::read_meta(&video).demos;
            let name = home.file_name().unwrap_or_default().to_string_lossy().into_owned();
            if !of.is_empty() {
                demos.extend(of.iter().filter_map(|d| Some(d.file_name()?.to_string_lossy().to_lowercase())));
            } else if let (Some(time), Some(map)) = (name.get(..15), name.get(16..)) {
                folders.push((time.into(), plan::map_name(map)));
            }
        }
    }
    (demos, folders)
}

/// Double sampling only where the edit will slow down: `clips` are the ways it shows one recording. Replays have
/// their own rate.
fn capture_windows(clips: &[Clip], start: i32, stop: i32) -> Vec<(i32, i32)> {
    let mut all: Vec<(i32, i32)> = clips.iter().filter(|c| c.pace() == 1.0).flat_map(|c| c.slowed().into_iter().map(|[a, .., b]| {
        let tick = |s: f64| (s + c.from) * TICKRATE as f64;
        ((start + tick(a).floor() as i32).max(start), (start + tick(b).ceil() as i32).min(stop))
    })).filter(|(a, b)| a < b).collect();
    all.sort();
    let mut ranges: Vec<(i32, i32)> = vec![];
    for (a, b) in all {
        if let Some(last) = ranges.last_mut().filter(|last| last.1 + TICKRATE / 2 >= a) { // not to stop and start again for so little
            last.1 = last.1.max(b);
        } else {
            ranges.push((a, b));
        }
    }
    ranges
}

/// A clip from a previous run is reused only if it is readable and has the planned length.
fn reusable(ffmpeg: &Path, path: &Path, seconds: f64) -> bool {
    // A missing fraction of a second can already hide the decisive shot.
    path.is_file() && post::probe(ffmpeg, path).is_ok_and(|(d, _)| (d - seconds).abs() < 0.125)
}

/// Final videos: my kills, the POV of my victims and the replays become one video, round by round, in the planned order.
fn finals(plan: &Plan) -> Vec<(Kind, Vec<&Job>)> {
    let mut mine: Vec<&Job> = vec![];
    let mut seen = HashSet::new();
    for r in plan.me.iter().map(|j| j.round).filter(|r| seen.insert(*r)) {
        mine.extend(plan.me.iter().chain(&plan.victim).chain(&plan.replay).filter(|j| j.round == r));
    }
    [(Kind::Me, mine), (Kind::Match, plan.whole.iter().collect())].into_iter().filter(|f| !f.1.is_empty()).collect()
}

/// Second of the clip's file where the kill at `tick` happens.
fn at(j: &Job, tick: i32) -> f64 {
    (tick - j.start) as f64 / TICKRATE as f64
}

/// What the video may show of the clip: with a song all that was recorded, as `music::arrange` chooses.
fn whole(roots: &[PathBuf], s: &Settings, j: &Job, top: f64) -> Clip {
    let kills: Vec<f64> = j.kills.iter().map(|k| at(j, k.tick)).collect();
    let (from, to) = if s.music.is_empty() || s.continuous() { (at(j, j.cut.0), at(j, j.cut.1)) } else { (0.0, j.seconds()) };
    // A cached recording may include the spectator switch, even with music.
    let to = if j.kind == Kind::Victim { to.min(kills[0] + plan::VICTIM_TAIL) } else { to };
    let slow = kills.last().copied().filter(|_| s.slowmo && j.slow && j.freeze.is_none());
    let cam = j.cine.filter(|b| b.opens());
    let least = match j.kind {
        Kind::Victim => (1.4, 0.2),
        Kind::Replay => (0.4 * (kills[0] - from) * j.rate() as f64, 0.4 * (to - kills[0]) * j.rate() as f64),
        Kind::Match => (kills.first().map_or(0.2, |k| k - from - 0.8), to - kills.last().unwrap_or(&(from + 1.0)) - 0.8),
        _ => (cam.map_or(1.0, |b| b.latest() as f64 / TICKRATE as f64), if slow.is_some() || j.freeze.is_some() { 0.6 } else { 0.45 }), // the camera needs this long
    };
    let card = j.card.map(|(t, n)| (at(j, t), n));
    // the clutch's text is never cut; one from before the clip comes in with it (`Clip::card_at`), over the camera
    let least = (card.map_or(least.0, |c| if cam.is_some() { least.0 } else if c.0 < from { post::CARD_ROOM } else { least.0.max(kills[0] - c.0 + 0.3) }), least.1);
    let hard = j.kills.iter().filter(|k| j.kind != Kind::Replay && ["awp", "deagle", "hegrenade"].contains(&k.weapon.as_str())).map(|k| at(j, k.tick)).collect();
    Clip {
        pov: card.map(|_| (j.local().start, j.slot)),
        path: clip_path(roots, j), enemy: j.kind == Kind::Victim || j.cine == Some(Big::Enemy), from, to, card, slow, least, round: j.round, weight: j.impact / top.max(0.1), hard, rate: j.rate(),
        camera_start: cam.map_or(0.0, |b| kills[0] - b.span().0 as f64 / TICKRATE as f64),
        cine: cam.map(|b| kills[0] - b.span().1 as f64 / TICKRATE as f64), beside: j.split.then(|| clip_path(roots, &Job { name: format!("{}_lado", j.name), kind: Kind::Victim, ..j.clone() })).filter(|p| p.is_file()),
        word: kills.last().copied().zip(j.freeze.clone()), freeze: j.freeze.is_some(), kills,
        hold: if j.kind == Kind::Victim && (s.music.is_empty() || s.continuous()) { s.crossfade.min(0.25) } else { 0.0 }, // a song has its own cuts
        ..Default::default()
    }
}

/// What the text over the last kill of a round says.
fn word(rd: &Round) -> String {
    if rd.kills.len() < 3 && rd.clutch > 0 { format!("1x{}", rd.clutch) } else { rd.multi().into() }
}

/// Makes a camera open the clip.
fn fly(info: &Info, j: &mut Job, big: Big) {
    j.cine = Some(big);
    j.start = j.kills[0].tick - big.span().0;
    plan::finish(info, j);
    j.cut = (j.start, j.end);
}

/// Kill `k` of `j` again, as `big` shows it.
fn replay(info: &Info, s: &Settings, big: Big, k: &Kill, j: &Job) -> Job {
    let (before, after) = big.span();
    let mut r = Job {
        name: plan::safe(&format!("R{:02}_{}_{}", j.round % ROUNDS, k.weapon, k.victim)) + &plan::take(s),
        kind: Kind::Replay, start: k.tick - before, end: k.tick + after, slot: if big == Big::Enemy { k.victim_slot } else { k.my_slot }, switches: vec![], title: String::new(), badge: String::new(),
        kills: vec![k.clone()], slow: false, cine: Some(big), split: false, freeze: None, card: None, ..j.clone()
    };
    plan::finish(info, &mut r);
    r.cut = (r.start, r.end);
    r
}

/// Seconds the first clip needs before its kill: for the title, and then the clutch's text.
fn opening(c: &Clip) -> f64 {
    if c.card.is_some() { 2.8 } else { 2.5 }
}

/// Most impact first; among the clips of one round, the best of them.
fn better(a: &Job, b: &Job) -> std::cmp::Ordering {
    (b.impact, b.score).partial_cmp(&(a.impact, a.score)).unwrap_or(std::cmp::Ordering::Equal)
}

/// The most impact a round of these has.
fn top<'a>(jobs: impl Iterator<Item = &'a Job>) -> f64 {
    jobs.map(|j| j.impact).fold(0.0, f64::max)
}

/// The clips to record and their order. The best round opens the video, whole, so that it never starts with a stray kill
/// (with "best at the end", the second best does). A song then says what is shown of each clip, and, with the automatic
/// order, in which of its parts each round comes; only that is recorded. The big effects go in once the order is known.
/// `free`: whether the camera of a clip (`Job::cine`) can be made.
pub fn plan(info: &Info, s: &Settings, skip: &HashSet<i32>, song: Option<&Music>, free: &dyn Fn(&Job) -> bool, sky: &dyn Fn(&Job) -> bool, past: &History) -> Plan {
    let song = song.filter(|_| !s.continuous()); // no beat cuts or rounds dropped to fit the song
    const LONG: f64 = 6.0; // before the first kill of the video, for the title and the song to build up
    const SPARE: i32 = 16; // recorded around each cut: a quarter of a second
    let mut plan = plan::build(info, &Settings { include_victims: true, ..s.clone() }, skip); // `wanted` says whether they go in by themselves
    if plan.me.is_empty() {
        return plan;
    }
    let (raw, views) = (plan.me.clone(), std::mem::take(&mut plan.victim));
    let wanted = effects::wanted(s);
    let auto = s.order == "auto";
    let mut best: Vec<(f64, i32)> = plan.me.iter().map(|j| (j.impact, j.round)).collect();
    best.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    best.dedup();
    let mut rounds: Vec<i32> = vec![];
    for j in &plan.me { if !rounds.contains(&j.round) { rounds.push(j.round) } }
    let many = best.len() > 2;
    if s.order == "custom" {
        rounds.sort_by_key(|r| s.rounds.iter().position(|x| x == r).unwrap_or(usize::MAX));
    } else if auto || s.intro {
        let first = best[(s.order == "best_last" && many) as usize].1;
        rounds.retain(|r| *r != first);
        rounds.insert(0, first);
    }
    if auto && many {
        rounds.retain(|r| *r != best[1].1);
        rounds.push(best[1].1);
    }
    let sort = |plan: &mut Plan, rounds: &[i32]| plan.me.sort_by_key(|j| rounds.iter().position(|r| *r == j.round)); // stable
    sort(&mut plan, &rounds);
    let lead = |plan: &mut Plan| if let Some(opens) = plan.me.first_mut().filter(|_| song.is_some()) {
        opens.start = opens.start.min(opens.kills[0].tick - (LONG * TICKRATE as f64) as i32);
    };
    lead(&mut plan);
    let clips = |plan: &Plan| -> Vec<(Job, Clip)> {
        let top = top(plan.me.iter());
        let all = finals(plan).swap_remove(0).1;
        all.into_iter().enumerate().map(|(i, j)| {
            let mut c = whole(&vec![PathBuf::new(); info.maps.len().max(1)], s, j, top);
            if i == 0 && s.intro { c.least.0 = c.least.0.max(opening(&c)) }
            (j.clone(), c)
        }).collect()
    };
    // The video has the song from its start: what does not fit in it leaves, the weakest rounds first.
    let death = 1.6 * info.rounds.keys().map(|r| views.iter().filter(|v| v.round == *r).count()).max().unwrap_or(0) as f64; // the round with most views
    let room = |rounds: usize| if s.auto_effects { effects::covered(rounds) as f64 * 1.8 + (death - 1.8).max(0.0) } else { wanted.iter().map(|(b, n)| *n.min(&rounds.div_ceil(2)) as f64 * match b { Big::Death => death, Big::Freeze => 1.2, Big::Split => 0.0, Big::Dive => 3.5, b if b.opens() => 1.75, _ => 1.5 }).sum::<f64>() };
    let fit = |plan: &Plan, m: &Music, rounds: usize| clips(plan).iter().map(|(_, c)| music::least(c) + 0.3).sum::<f64>() + room(rounds) <= m.length - 2.0;
    let weakest = |plan: &Plan, rounds: &[i32]| rounds[1..rounds.len() - 1].iter().copied().min_by(|a, b| {
        let of = |r: i32| plan.me.iter().filter(|j| j.round == r).map(|j| j.impact).fold(0.0, f64::max);
        of(*a).total_cmp(&of(*b))
    }).unwrap();
    while let Some(m) = song.filter(|_| auto && rounds.len() > 3) {
        if fit(&plan, m, rounds.len()) { break }
        let weak = weakest(&plan, &rounds);
        rounds.retain(|r| *r != weak);
        plan.me.retain(|j| j.round != weak);
    }
    if let Some(m) = song.filter(|_| auto && rounds.len() > 3) {
        let mut groups: Vec<Vec<Clip>> = vec![];
        for (j, c) in clips(&plan) {
            match groups.last_mut() { Some(g) if g[0].round == j.round => g.push(c), _ => groups.push(vec![c]) }
        }
        rounds = music::order(&groups, m, s.crossfade.max(CUT), CUT).into_iter().map(|i| rounds[i]).collect();
        sort(&mut plan, &rounds);
        lead(&mut plan); // the song may open with another one
    }
    let of = |plan: &Plan, r: i32| (plan.me.iter().position(|j| j.round == r).unwrap(), plan.me.iter().rposition(|j| j.round == r).unwrap());
    // The last kill of the round that suits it; the orbit is of the last one or of none.
    let again = |plan: &Plan, big: Big, r: i32| -> Option<Job> {
        let rd = &info.rounds[&r];
        if big == Big::Enemy && rd.clutch > 0 && rd.alone_at > 0 { return None } // a clutch has no view of a victim
        let kills = plan.me.iter().rev().filter(|j| j.round == r).flat_map(|j| j.kills.iter().rev().map(move |k| (j, k)));
        kills.take(if big == Big::Orbit { 1 } else { 9 }).map(|(j, k)| replay(info, s, big, k, j)).find(|j| free(j))
    };
    let on = |b: Big| wanted.iter().any(|w| w.0 == b && w.1 > 0);
    let with = |j: &Job, big: Big| Job { cine: Some(big), ..j.clone() };
    let mut can: Vec<Vec<Big>> = rounds.iter().map(|r| {
        let (rd, (first, last)) = (&info.rounds[r], of(&plan, *r));
        let whole = plan.me[last].kills.last().map(|k| k.tick) == rd.kills.iter().map(|k| k.tick).max();
        effects::ALL.into_iter().filter(|b| match b {
            Big::Death => views.iter().any(|j| j.round == *r),
            Big::Freeze | Big::Split => whole && !rd.label().is_empty(),
            b if b.opens() => free(&with(&plan.me[first], *b)),
            b => again(&plan, *b, *r).is_some(),
        }).collect()
    }).collect();
    plan.can = can.clone();
    // What the person chose for a round stays there, and the others make room for it.
    let fixed: effects::Used = rounds.iter().enumerate().filter_map(|(i, r)| Some((s.chosen.get(r).copied().flatten()?, i))).collect();
    for (i, r) in rounds.iter().enumerate() {
        can[i].retain(|b| on(*b));
        let beside = !s.auto_effects && fixed.iter().any(|f| f.1.abs_diff(i) == 1);
        if beside || fixed.iter().any(|f| f.1 == i) || s.chosen.get(r) == Some(&None) { can[i].clear() }
    }
    // The dive is for the rounds under the open sky; the ones under a roof are for when those are not enough.
    let (open, roofed): (Vec<usize>, Vec<usize>) = (0..can.len()).filter(|i| can[*i].contains(&Big::Dive)).partition(|i| sky(&with(&plan.me[of(&plan, rounds[*i]).0], Big::Dive)));
    if open.len() >= if s.auto_effects { 2 } else { s.dives } {
        for i in roofed { can[i].retain(|b| *b != Big::Dive) }
    }
    plan.big = if s.auto_effects {
        let weight: Vec<usize> = rounds.iter().map(|r| info.rounds[r].kills.len() + if info.rounds[r].clutch > 0 { 2 } else { 0 }).collect();
        effects::fill(&can, &weight, &past.videos, &fixed)
    } else {
        let left = wanted.map(|(b, n)| (b, n.saturating_sub(fixed.iter().filter(|f| f.0 == b).count())));
        let mut all = [effects::pick(&left, &can, &past.videos), fixed].concat();
        all.sort_by_key(|b| b.1);
        all
    };
    for (big, place) in plan.big.clone() {
        let (first, last) = of(&plan, rounds[place]);
        match big {
            Big::Death => plan.victim.extend(views.iter().filter(|j| j.round == rounds[place]).cloned()),
            Big::Freeze => {
                let label = word(&info.rounds[&rounds[place]]);
                plan.me[last].freeze = Some(if label.is_empty() { "1K".into() } else { label });
                // its take has no extra frames for slow motion: the name keeps another video from using it so
                if std::mem::take(&mut plan.me[last].slow) { plan.me[last].name.push_str("_normal") }
            }
            Big::Split => plan.me[last].split = true,
            b if b.opens() => {
                let j = &mut plan.me[first];
                let start = j.start;
                fly(info, j, b);
                if s.play_length == crate::config::PlayLength::FullRound || s.continuous() && start < j.start {
                    j.start = start;
                    j.cut.0 = start;
                    plan::finish(info, j);
                }
            }
            b => {
                let j = &plan.me[last];
                // Prefer a fitting kill. For a manual replay any selected kill works.
                let job = again(&plan, b, rounds[place]).unwrap_or_else(|| replay(info, s, b, j.kills.last().unwrap(), j));
                plan.replay.push(job);
            }
        }
    }
    plan.rounds = rounds;
    // The strong rounds of a Short have a camera before them, or a freeze frame: those not flown to in the video are recorded again.
    let mut last = past.shorts.last().and_then(|p| p.first()).map(|b| b.0);
    let chosen: Vec<i32> = shorts(&plan.me.iter().collect::<Vec<_>>(), s).iter().flat_map(|r| playing(r)).collect();
    for &r in &chosen {
        let (j, rd) = (raw.iter().find(|j| j.round == r).unwrap(), &info.rounds[&r]);
        let there = |b: Big| plan.me.iter().any(|j| j.round == r && j.cine == Some(b));
        let big = next_big(|b| there(b) || (rd.kills.len() > 2 || rd.clutch > 0) && (b == Big::Path || on(b)) && free(&with(j, b)), last, !word(rd).is_empty());
        last = big.or(last);
        if let Some(b) = big.filter(|b| b.opens() && !there(*b)) {
            let mut j = j.clone();
            fly(info, &mut j, b);
            plan.short.push(j);
        }
    }
    let Some(m) = song else { return plan };
    let (jobs, mut cuts): (Vec<Job>, Vec<Clip>) = clips(&plan).into_iter().unzip();
    let fades = post::fades(&cuts, s.crossfade);
    if music::arrange(&mut cuts, m, &fades, true).is_empty() && auto && plan.rounds.len() > 3 {
        // The effects took more than `room` had left for them: with the weakest rounds out the video follows the song again.
        // When that does not help either, none leaves for nothing: the song just plays.
        let (mut left, mut fewer, mut skip) = (plan.rounds.clone(), cuts.clone(), skip.clone());
        while left.len() > 3 {
            let weak = weakest(&plan, &left);
            left.retain(|r| *r != weak);
            fewer.retain(|c| c.round != weak);
            skip.extend(info.rounds[&weak].kills.iter().map(|k| k.tick));
            let fades = post::fades(&fewer, s.crossfade);
            if !music::arrange(&mut fewer, m, &fades, true).is_empty() {
                let p = self::plan(info, s, &skip, song, free, sky, past);
                let mut c: Vec<Clip> = clips(&p).into_iter().map(|c| c.1).collect();
                let fades = post::fades(&c, s.crossfade);
                if !music::arrange(&mut c, m, &fades, true).is_empty() { return p }
                break;
            }
        }
    }
    for j in plan.me.iter_mut().chain(&mut plan.victim).chain(&mut plan.replay) {
        // Two victims can share a name and die to the same weapon.
        let Some(c) = jobs.iter().position(|o| o.name == j.name && o.round == j.round && o.kind == j.kind && o.start == j.start && o.slot == j.slot).map(|i| &cuts[i]) else { continue };
        let tick = |t: f64| j.start + (t * TICKRATE as f64).round() as i32;
        j.cut = (tick(c.from), tick(c.to));
        if j.kind == Kind::Replay { continue } // short, and its camera is of all of it: recorded whole
        let mut room = (j.cut.0 - SPARE, j.cut.1 + SPARE);
        if j.kind == Kind::Me && chosen.contains(&j.round) { // a Short has no song to follow, and shows more of it
            room = (room.0.min((j.kills[0].tick - (AROUND.0 * TICKRATE as f64) as i32).max(j.start)), room.1.max(j.kills[j.kills.len() - 1].tick + (WORD * TICKRATE as f64) as i32));
        }
        (j.start, j.end) = (room.0, room.1.min(j.end.max(j.cut.1)));
        plan::finish(info, j);
    }
    plan
}

/// Resolve paths before naming recordings. A missing opening still has a POV,
/// whereas a missing replay or alternate Short camera needs no extra take.
fn available_cameras(plan: &mut Plan, mut available: impl FnMut(&Job) -> bool) {
    let keep = |j: &Job| j.cine.is_none() || j.cine == Some(Big::Enemy);
    for j in &mut plan.me {
        if !keep(j) && !available(j) { j.cine = None; }
    }
    plan.short.retain(|j| keep(j) || available(j));
    plan.replay.retain(|j| keep(j) || available(j));
    plan.big.retain(|&(b, i)| {
        b.shot().is_none() && b != Big::Path ||
            plan.me.iter().chain(&plan.replay).any(|j| j.round == plan.rounds[i] && j.cine == Some(b))
    });
}

/// Names each clip after the ticks it has, or takes a recorded one that has them all: another song shows other parts.
fn settle(plan: &mut Plan, roots: &[PathBuf]) {
    // List each POV folder once even when a compilation has dozens of kills.
    let mut folders = std::collections::HashMap::new();
    for j in plan.me.iter_mut().chain(&mut plan.victim).chain(&mut plan.replay).chain(&mut plan.short) {
        let l = j.local();
        let start = format!("{}_", j.name);
        if let Some(big) = j.cine {
            j.name = format!("{start}{}-{}_{}", l.start, l.end, big.tag()); // never one recorded without the camera (_cine: those of a version that left it out)
            continue;
        }
        let folder = clip_path(roots, j);
        let dir = folder.parent().unwrap();
        let takes = folders.entry(dir.to_owned()).or_insert_with(|| {
            let mut takes = std::collections::HashMap::<String, Vec<(i32, i32)>>::new();
            for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let file = entry.file_name();
                let name = file.to_string_lossy();
                let Some((base, ticks)) = name.strip_suffix(".mp4").and_then(|s| s.rsplit_once('_')) else { continue };
                let Some((a, b)) = ticks.split_once('-') else { continue };
                if let (Ok(a), Ok(b)) = (a.parse(), b.parse()) {
                    takes.entry(base.to_owned()).or_default().push((a, b));
                }
            }
            takes
        });
        let old = takes.get(&j.name).into_iter().flatten().filter_map(|&(a, b)| {
            (a <= l.cut.0 && b >= l.cut.1.min(l.end)).then_some((b - a, a, b))
        }).min();
        let (a, b) = old.map_or((l.start, l.end), |o| (o.1, o.2));
        let moved = j.start - l.start;
        if old.is_some() { (j.start, j.end, j.stop) = (a + moved, b + moved, j.stop.min(b + moved)) }
        j.name = format!("{start}{a}-{b}");
    }
}

/// The effect of a round of a Short, never the kind that came before: the cameras it can have (`free`) take turns, from
/// the camera path on, and with none left there is the freeze frame, if the round has a name to put over it (`named`).
fn next_big(free: impl Fn(Big) -> bool, last: Option<Big>, named: bool) -> Option<Big> {
    let all = effects::OPENERS;
    let from = all.iter().position(|b| Some(*b) == last).map_or(0, |i| i + 1);
    (0..all.len()).map(|i| all[(from + i) % all.len()]).find(|b| last != Some(*b) && free(*b)).or(Some(Big::Freeze).filter(|b| named && last != Some(*b)))
}

/// The rounds of a Short as they play: the best opens it, the second best comes last.
fn playing<T: Clone>(best_first: &[T]) -> Vec<T> {
    let mut out = best_first.to_vec();
    if let Some(rest) = out.get_mut(1..) { rest.reverse() }
    out
}

const AROUND: (f64, f64) = (2.5, 1.5); // seconds of a Short before the first kill and after the last one
const WORD: f64 = 1.9; // after the last kill of the round, for the text over it
const EARLY: i32 = 96; // ticks the playback starts before the clip, for the rain to reach the ground and the kill feed to settle
const ROUND: f64 = 29.0; // the most of a round in a Short: what comes first in a long one is what gets cut

/// Seconds round `r` takes in a Short.
fn tight(me: &[&Job], r: i32) -> f64 {
    let of = me.iter().filter(|j| j.round == r);
    of.map(|j| at(j, j.kills[j.kills.len() - 1].tick) - at(j, j.kills[0].tick) + AROUND.0 + AROUND.1 + if j.slow || j.freeze.is_some() { SLOW } else { 0.0 }).sum::<f64>().min(ROUND)
}

/// Which rounds go to each Short, best first: the ones the person chose (`short_rounds`), or the best ones, dealt to as many
/// Shorts as asked until each has a minute, and never more than 90 s. They never repeat a round.
pub fn shorts(me: &[&Job], s: &Settings) -> Vec<Vec<i32>> {
    const EXTRA: f64 = 1.2; // seconds a big effect adds
    const MAX: f64 = 89.0; // YouTube and friends count a little differently
    let mut jobs = me.to_vec();
    jobs.sort_by(|a, b| better(a, b));
    let mut rounds: Vec<i32> = vec![];
    for j in jobs {
        if !rounds.contains(&j.round) { rounds.push(j.round) }
    }
    if !s.short_rounds.is_empty() {
        return s.short_rounds.iter().map(|g| rounds.iter().copied().filter(|r| g.contains(r)).collect::<Vec<_>>()).filter(|g| !g.is_empty()).collect();
    }
    let n = s.shorts.min(rounds.len());
    (0..n).map(|i| {
        let mut total = 0.0;
        rounds.iter().copied().skip(i).step_by(n).filter(|r| {
            let more = tight(me, *r) + EXTRA;
            let fits = total == 0.0 || total < 60.0 && total + more <= MAX;
            if fits { total += more }
            fits
        }).collect()
    }).collect()
}

/// A round Shorts can be made of, for the person to choose.
#[derive(Debug, Serialize)]
pub struct Choice { id: i32, #[serde(rename = "match")] of: i32, map: String, round: i32, badge: String, kills: Vec<String>, seconds: f64 }

pub fn choices(me: &[&Job], info: &Info) -> Vec<Choice> {
    let rounds: std::collections::BTreeSet<i32> = me.iter().map(|j| j.round).collect();
    rounds.into_iter().map(|r| Choice {
        id: r, of: r / ROUNDS, map: plan::map_name(&info.maps[(r / ROUNDS) as usize]), round: r % ROUNDS, badge: info.rounds[&r].label(), seconds: tight(me, r),
        kills: me.iter().filter(|j| j.round == r).flat_map(|j| &j.kills).map(|k| plan::weapon_name(&k.weapon)).collect(),
    }).collect()
}

/// The clips of a Short: the best of `rounds` opens it, the others follow, the second best last. Each is tighter than in
/// the long video. The rounds take turns: the cameras that one of `flown` has, and the freeze frame. `last`: the effect
/// before, never repeated.
fn short(roots: &[PathBuf], s: &Settings, me: &[&Job], flown: &[&Job], rounds: &[i32], info: &Info, last: &mut Option<Big>) -> (Vec<Clip>, effects::Used) {
    let top = top(me.iter().copied());
    let (mut out, mut used) = (vec![], vec![]);
    for (place, round) in playing(rounds).into_iter().enumerate() {
        let mut jobs: Vec<&&Job> = me.iter().filter(|j| j.round == round).collect();
        jobs.sort_by_key(|j| -j.start);
        let (mut left, mut clips) = (ROUND, vec![]);
        for j in jobs {
            let mut c = whole(roots, s, &Job { freeze: None, ..(**j).clone() }, top);
            let before = j.cine.map_or(AROUND.0, |b| b.span().1 as f64 / TICKRATE as f64); // without its camera, from my eyes
            c.cine = None;
            (c.from, c.to) = ((c.kills[0] - before).max(c.from), (c.kills[c.kills.len() - 1] + AROUND.1).min(c.to));
            let seconds = c.to - c.from + if c.slow.is_some() { SLOW } else { 0.0 };
            if seconds > left && !clips.is_empty() {
                break;
            }
            c.from += (seconds - left).max(0.0);
            c.kills.retain(|k| *k > c.from + 0.5);
            c.card = c.card.filter(|_| c.kills.first().is_some_and(|k| k - c.from >= post::CARD_ROOM));
            left -= seconds.min(left);
            clips.insert(0, c);
        }
        let kills = clips.first().map_or(0, |c| c.kills.len());
        let of = |b: Big| flown.iter().find(|j| j.round == round && j.cine == Some(b) && j.kills.len() == kills);
        let word = Some(word(&info.rounds[&round])).filter(|w| !w.is_empty());
        let big = next_big(|b| of(b).is_some(), *last, word.is_some());
        if let Some((b, j)) = big.and_then(|b| Some((b, of(b)?))) {
            let mut c = whole(roots, s, &Job { freeze: None, ..(**j).clone() }, top);
            c.from = c.from.max(c.kills[0] - b.span().0 as f64 / TICKRATE as f64);
            (c.to, c.slow) = ((c.to).min(c.kills[c.kills.len() - 1] + AROUND.1), clips[0].slow.and(c.kills.last().copied()));
            clips[0] = c;
        }
        *last = big.or(*last);
        used.extend(big.map(|b| (b, place)));
        if let Some(c) = clips.last_mut() {
            c.word = c.kills.last().copied().zip(word);
            if let Some((kill, _)) = c.word {
                // a clip cut for a song may end before the text does: the picture stops for it
                let soon = c.to - kill + if c.slow.is_some() { SLOW } else { 0.0 } < 1.2;
                if big == Some(Big::Freeze) || soon { (c.freeze, c.slow) = (true, None) } else { c.to = c.to.max(kill + WORD) } // the editing stops at the end of the file
            }
        }
        out.extend(clips);
    }
    (out, used)
}

/// Preview the same stretches, overlaps and final hold as the export.
pub fn timings(plan: &Plan, s: &Settings) -> std::collections::HashMap<i32, f64> {
    let roots = vec![PathBuf::new(); plan.all().map(Job::of).max().unwrap_or(0) + 1];
    let mut seconds = std::collections::HashMap::new();
    for (_, jobs) in finals(plan) {
        let clips: Vec<_> = jobs.iter().map(|j| {
            let mut c = whole(&roots, s, j, 1.);
            c.from = c.from.max(at(j, j.cut.0));
            c.to = c.to.min(at(j, j.cut.1));
            c
        }).collect();
        for (c, overlap) in clips.iter().zip(post::fades(&clips, s.crossfade)) {
            *seconds.entry(c.round).or_default() += c.length() - overlap;
        }
        if let Some(last) = clips.last() {
            *seconds.entry(last.round).or_default() += post::ending(last).0;
        }
    }
    seconds
}

#[cfg(test)]
pub fn duration(plan: &Plan, s: &Settings) -> f64 {
    timings(plan, s).values().sum()
}

#[derive(Clone, Serialize)]
pub struct Outcome {
    pub folder: PathBuf, // of the videos
    #[serde(skip)]
    pub roots: Vec<PathBuf>,
    pub videos: Vec<PathBuf>,
    pub script: Option<PathBuf>,
    pub failed: Vec<String>,
    #[serde(skip)]
    pub maps: Vec<String>, // of each match
    #[serde(skip)]
    pub plan: Plan,
    #[serde(skip)]
    pub settings: Settings,
}

/// `info`: of all `demos`, joined. `progress(done, total)`: clips recorded plus final videos joined.
pub fn run(
    s: &Settings, demos: &[PathBuf], info: &Info, skip: &HashSet<i32>, say: Say, progress: &dyn Fn(f64, usize), cancel: &Arc<AtomicBool>,
) -> Res<Outcome> {
    let ffmpeg = s.ffmpeg_path()?;
    let script = s.recorder == "script";
    if !s.music.is_empty() && !script { say(tr!("Listening to the song…", "Ouvindo a música…")) }
    let music = if script { None } else { Music::cached(&ffmpeg, &s.music)? };
    say(tr!("Choosing the effects…", "Escolhendo os efeitos…"));
    let past = History::load();
    let mut plan = self::plan(info, s, skip, music.as_deref(), &|j| crate::cine::free(demos, info, j), &|j| crate::cine::outdoors(demos, info, j), &past);
    if let Some(text) = plan.notice(s) { say(&text) }
    let roots = demos.iter().zip(&info.maps).map(|(d, m)| output_folder(s, d, m)).collect::<Res<Vec<_>>>()?;
    let mut paths = std::collections::HashMap::new();
    let key = |j: &Job| (j.round, j.cine, j.start, j.end);
    if script {
        plan.replay.retain(|j| j.cine == Some(Big::Enemy)); // the others need the free camera of HLAE
        plan.short.clear();
    } else {
        // A take made without the extra frames cannot be reused for slow motion later.
        for j in plan.me.iter_mut().chain(&mut plan.short) {
            if j.slow && !s.slowmo {
                j.name.push_str("_normal");
            }
        }
        let mut kills = std::collections::HashMap::new();
        available_cameras(&mut plan, |j| {
            let (m, local) = (j.of(), j.local());
            let ticks = kills.entry(m).or_insert_with(|| crate::cine::kills(info, m));
            if let Some(points) = recording_camera(s, &demos[m], ticks, &local).filter(|p| !p.is_empty()) {
                paths.insert(key(&local), points);
                true
            } else {
                say(&t!("The camera chosen does not fit in round {}. Keeping your view.", "A câmera escolhida não cabe no round {}. Mantive a sua visão.", j.round % ROUNDS));
                false
            }
        });
        settle(&mut plan, &roots);
        plan.beside = plan.me.iter().filter(|j| j.split).map(|j| beside(info, j)).collect(); // now that the ticks of mine are settled
    }
    let jobs: Vec<&Job> = plan.all().chain(&plan.short).chain(&plan.beside).collect();
    if jobs.is_empty() {
        return Err(tr!("No plays selected.", "Nenhum momento selecionado.").into());
    }
    if script && demos.len() > 1 {
        return Err(tr!("The script for OBS is made for one match at a time. For a compilation, change the recording method in the video settings.", "O roteiro para o OBS é de uma partida por vez. Para o compilado, troque o método de gravação nos ajustes dos vídeos.").into());
    }
    let root = match &roots[..] {
        [one] => one.clone(),
        all => Path::new(&s.output_dir).join(format!("{}_compilado_{}_partidas", Local::now().format("%Y-%m-%d_%H%M%S"), all.len())),
    };
    let make = |dir: &Path| std::fs::create_dir_all(dir).map_err(|e| t!("Could not create the folder {}: {e}", "Não consegui criar a pasta {}: {e}", dir.display()));
    let outcome = |videos, script, failed| Outcome {
        folder: root.clone(), roots: roots.clone(), maps: info.maps.clone(), videos, script, failed, plan: plan.clone(), settings: s.clone(),
    };
    if script {
        let all: Vec<Job> = jobs.into_iter().cloned().collect();
        let script = plan::export_script(&all, &demos[0], &root.join("roteiro"), &ffmpeg)?;
        return Ok(outcome(vec![], Some(script), vec![]));
    }

    say(tr!("Getting ready…", "Preparando…"));
    if let Some(m) = &music { say(&t!("Music: {}.", "Música: {}.", m.describe())) }
    let encoder = post::pick_encoder(&ffmpeg, &s.encoder);
    if encoder != s.encoder {
        say(tr!("Your graphics card did not accept the chosen encoder. The processor will be used, which is slower.", "Sua placa de vídeo não aceitou o codificador escolhido. Vou usar o processador, que é mais lento."));
    }
    let finals = finals(&plan);
    let total = jobs.len() + finals.len() + shorts(&plan.me.iter().collect::<Vec<_>>(), s).len();
    let mut todo: Vec<&&Job> = jobs.iter().filter(|j| !reusable(&ffmpeg, &clip_path(&roots, j), j.seconds())).collect();
    todo.sort_by_key(|j| j.end); // match by match, the last round last: if the end of the match shows up, no clip comes after it
    let missing = todo.len();
    let mut done = jobs.len() - missing;
    if done > 0 {
        say(&t!("{done} clips were already done.", "{done} clipes já estavam prontos."));
    }
    progress(done as f64, total);

    let (mut failed, mut tried) = (vec![], 0);
    let look = format!("{}{}{}", crate::skins::tag(s), s.sky, s.filter);
    for old in roots.iter().map(|r| r.join(SCENES)) {
        if std::fs::read_to_string(old.join("skins.txt")).ok().as_ref() != Some(&look) {
            let _ = std::fs::remove_dir_all(old); // taken with other skins, sky or colors
        }
    }
    let scenes = scenes(&roots, &plan, info);
    // One CS2 for all the matches: opening it again takes much longer than changing the demo.
    let copies = tempfile::tempdir().map_err(err)?; // before `idle`: CS2 leaves them first
    let mut idle: Option<Session> = None;
    for (m, (demo, home)) in demos.iter().zip(&roots).enumerate() {
        let earlier = |j: &Job| -> Vec<(i32, i32)> { j.before.iter().copied().filter(|_| s.feed && j.kind == Kind::Me).collect() };
        let todo: Vec<Job> = todo.iter().filter(|j| j.of() == m).map(|j| {
            let (mut j, moved) = (j.local(), j.start - j.local().start);
            if !earlier(&j).is_empty() || s.weather == "rain" { j.lead = j.lead.min(plan::lead(info, j.start + moved - EARLY, j.slot) - moved) }
            j
        }).collect();
        let mut extras: Vec<Extra> = todo.iter().filter(|j| s.weather == "rain" || !earlier(j).is_empty())
            .map(|j| Extra { at: resend(j, &todo), slot: j.slot, kills: earlier(j).into_iter().filter(|k| k.0 < j.lead).collect(), ..Default::default() }).collect();
        let scenes: Vec<&Scene> = scenes.iter().filter(|s| s.of == m && !portrait_files(&s.files[0])[1].is_file()).collect();
        if todo.is_empty() && scenes.is_empty() {
            continue;
        }
        let map = if demos.len() > 1 { format!("{}: ", plan::map_name(&info.maps[m])) } else { String::new() };
        let of_match = |e: String| if e == cancelled() { e } else { format!("{map}{e}") };
        make(home)?;
        crate::skins::write(s, &info.me_id, &info.me_name)?;
        let mut session: Option<Session> = None;
        let mut played = demo.clone();
        let cameras: Vec<_> = todo.iter().map(|j| paths.get(&key(j)).cloned()).collect();
        let mut exposure = vec![];
        if s.weather == "rain" && !todo.is_empty() {
            match rain(demo, &info.maps[m], &todo, &cameras) {
                Ok((rain, times)) => { extras.extend(rain); exposure = times; }
                Err(e) => say(&t!("Warning: without the rain in this match. {e}", "Aviso: sem a chuva nesta partida. {e}")),
            }
        }
        if !extras.is_empty() {
            let copy = copies.path().join(format!("{m}.dem"));
            match crate::extra::copy(demo, &copy, &extras) {
                Ok(()) => played = copy,
                Err(e) => say(&t!("Warning: without the rain and the fixed kill feed in this match. {e}", "Aviso: sem a chuva e o kill feed fixo nesta partida. {e}")),
            }
        }
        if !scenes.is_empty() {
            // before the clips: the last one may end the match
            match Session::next(idle.take(), s, &encoder, &played, &home.join("console.log"), cancel, say) {
                Ok(mut open) => {
                    say(&t!("{map}Taking the thumbnail pictures…", "{map}Fotografando para a thumbnail…"));
                    std::fs::create_dir_all(home.join(SCENES)).map_err(err)?;
                    std::fs::write(home.join(SCENES).join("skins.txt"), &look).map_err(err)?;
                    for Scene { tick, slot, files: [with, without], .. } in scenes {
                        if let Err(e) = open.scene(*tick, *slot, &thumb_look(s), with, without) {
                            say(&t!("Warning: a picture for the thumbnail failed: {e}", "Aviso: uma foto para a thumbnail falhou: {e}"));
                        }
                        // at the shot itself: the gun fires in the picture
                        if let Err(e) = open.portrait(*tick + TICKRATE / 2 - 6, *slot, &thumb_look(s), &portrait_files(with)) {
                            say(&t!("Warning: the picture of your player for the thumbnail failed: {e}", "Aviso: a foto do seu jogador para a thumbnail falhou: {e}"));
                        }
                    }
                    session = Some(open);
                }
                Err(e) if !todo.is_empty() || e == cancelled() => return Err(of_match(e)),
                Err(e) => say(&t!("Warning: the Speed thumbnail was left out. {e}", "Aviso: a thumbnail Velocidade ficou de fora. {e}")), // the clips are all there
            }
        }
        for (n, j) in todo.iter().enumerate() {
            if n > 0 && todo[n - 1].stop < todo[n - 1].end {
                idle = session.take(); // once the match is over the camera never leaves the winners: load it again
            }
            let session = match &mut session {
                Some(open) => open,
                none => none.insert(Session::next(idle.take(), s, &encoder, &played, &home.join("console.log"), cancel, say).map_err(of_match)?),
            };
            let path = clip_path(&roots, j);
            std::fs::create_dir_all(path.parent().unwrap()).map_err(err)?;
            tried += 1;
            say(&t!("{map}Recording clip {tried} of {missing}", "{map}Gravando clipe {tried} de {missing}"));
            let camera = &cameras[n];
            let wet = exposure.get(n).filter(|_| played != *demo).map_or("", String::as_str);
            // The text of a clutch waits for the title in a clip that opens a video, and comes later in a Short, which may
            // be made from the same clip another day.
            let mut ways = vec![whole(&roots, s, j, 1.0)];
            if ways[0].card.is_some() && !ways[0].kills.is_empty() {
                let short = Clip { from: ways[0].from.max(ways[0].kills[0] - AROUND.0), ..ways[0].clone() };
                let mut opens = Clip { from: at(j, j.cut.0), ..ways[0].clone() };
                opens.after_title();
                ways.extend([opens, short]);
            }
            let windows = capture_windows(&ways, j.start, j.stop);
            if !session.record_wet(j, &path, camera.as_deref(), wet, &windows, &|part| progress(done as f64 + part, total))? {
                let _ = std::fs::remove_file(&path);
                say(&t!("Warning: clip {} failed.", "Aviso: o clipe {} falhou.", j.name));
                failed.push(j.name.clone());
                if failed.len() == 2 && tried == 2 {
                    // nothing works: stop instead of failing every clip at its timeout
                    return Err(tr!("The first two clips failed. If CS2 was updated recently, HLAE needs a new version.", "Os dois primeiros clipes falharam. Se o CS2 atualizou há pouco, o HLAE precisa de uma versão nova.").into());
                }
            }
            done += 1;
            progress(done as f64, total);
        }
        idle = session;
    }
    if idle.is_some() { say(tr!("Closing CS2…", "Fechando o CS2…")) }
    drop(idle);
    make(&root)?; // only now: a run that stops leaves no empty folder
    if demos.len() > 1 {
        // The pictures too, as the thumbnails look only at the folder of the video.
        std::fs::create_dir_all(root.join(SCENES)).map_err(err)?;
        for s in scenes.iter().filter(|s| s.files.iter().all(|f| f.is_file())) {
            let to = scene_files(&root, s.round);
            let all = s.files.iter().cloned().zip(to.clone()).chain(portrait_files(&s.files[0]).into_iter().zip(portrait_files(&to[0])));
            for (from, to) in all.filter(|(from, _)| from.is_file()) {
                std::fs::copy(from, to).map_err(err)?;
            }
        }
    }

    let count = std::cell::Cell::new(done);
    let studio = Studio { s, ffmpeg: &ffmpeg, encoder: &encoder, roots: &roots, root: &root, demos, info, music: music.as_deref(), past: &past, say, cancel, step: &|| {
        count.set(count.get() + 1);
        progress(count.get() as f64, total)
    } };
    let mut videos = vec![];
    for (kind, jobs) in finals {
        let jobs: Vec<&Job> = jobs.into_iter().filter(|j| clip_path(&roots, j).is_file()).collect();
        if jobs.is_empty() {
            continue;
        }
        let mut clips: Vec<Clip> = jobs.iter().map(|j| whole(&roots, s, j, top(jobs.iter().copied()))).collect();
        say(&t!("Putting the video together with {} clips…", "Montando o vídeo com {} clipes…", clips.len()));
        if s.intro && kind == Kind::Me {
            clips[0].least.0 = clips[0].least.0.max(opening(&clips[0]));
        }
        let [best, plays] = names(kind).2;
        let map = if info.maps.len() > 1 { "CS2".into() } else { plan::place(info) };
        // The numbers are of the whole match, also when the video has only a part of it.
        let lines = s.intro.then(|| [format!("{} - {best} {map} {plays}", info.me_name), plan::stats(info)]);
        videos.push(studio.save(kind, clips, lines, library::meta(info), &plan.big)?);
        let mine: Vec<&Job> = jobs.into_iter().filter(|j| j.kind == Kind::Me).collect();
        let flown: Vec<&Job> = plan.me.iter().chain(&plan.short).filter(|j| j.cine.is_some() && clip_path(&roots, j).is_file()).collect();
        videos.extend(studio.shorts(&mine, &flown)?);
    }
    if videos.is_empty() {
        return Err(tr!("No clip was recorded.", "Nenhum clipe foi gravado.").into());
    }
    Ok(outcome(videos, None, failed))
}

/// When the earlier kills are sent again for `j`: before it starts, but not inside a clip that ends just before it, which
/// would show them twice.
fn resend(j: &Job, all: &[Job]) -> i32 {
    let at = j.lead + 8;
    all.iter().filter(|o| o.lead <= at && (at..=j.start).contains(&o.stop)).map(|o| (o.stop + 1).min(j.start)).max().unwrap_or(at)
}

/// Recording and rain use the same path, including when a manual shot needs a tighter route.
fn recording_camera(s: &Settings, demo: &Path, kills: &[i32], j: &Job) -> Option<Vec<crate::cine::Point>> {
    let b = j.cine?;
    if b == Big::Enemy { return None }
    let mut shot = j.clone();
    shot.start = shot.start.max(j.kills.first()?.tick - b.span().0);
    crate::cine::camera(b, demo, kills, &shot).or_else(|| {
        if s.chosen.get(&j.round) == Some(&Some(b)) { crate::cams::requested(b, demo, kills, &shot) } else { None }
    })
}

pub(crate) fn rain(demo: &Path, map: &str, jobs: &[Job], cameras: &[Option<Vec<crate::cine::Point>>]) -> Res<(Vec<Extra>, Vec<String>)> {
    const EACH: usize = 8; // ticks
    let walls = crate::cams::walls_of(map).ok_or(tr!("The map is not in this CS2.", "O mapa não está neste CS2."))?;
    let ticks: std::collections::BTreeSet<i32> = jobs.iter().flat_map(|j| (j.lead + 8..=j.end).step_by(EACH)).collect();
    let all = crate::cine::tracks(demo, ticks.into_iter().collect())?;
    let clips: Vec<Vec<_>> = jobs.iter().zip(cameras).map(|(j, camera)| {
        let flight = camera.as_deref().unwrap_or_default();
        (j.lead + 8..=j.end).step_by(EACH).filter_map(|t| {
            // until a camera starts it waits where it will be, and a replay ends where it stopped
            let far = if flight.first().is_some_and(|p| t < p.0 && j.start < p.0 && j.kind == Kind::Me) { None } else { flight.first().filter(|p| t < p.0).or_else(|| flight.iter().find(|p| p.0 >= t)).or(flight.last().filter(|_| j.kind == Kind::Replay)) };
            let slot = j.switches.iter().rev().find(|s| s.0 <= t).map_or(j.slot, |s| s.1);
            let (ticks, at) = all.get(&i64::from(slot))?;
            let i = ticks.partition_point(|x| *x < f64::from(t)).min(ticks.len() - 1);
            let eye = [at[i][0], at[i][1], at[i][2] + crate::cine::EYE];
            Some((t, slot, eye, far.map_or(eye, |p| p.1), far.map_or(at[i][4], |p| p.2[1])))
        }).collect()
    }).collect();
    // Keep a short residual sheen when stepping under cover. A free camera has no viewmodel.
    let exposure = clips.iter().zip(jobs).map(|(clip, j)| {
        let mut spans: Vec<(i32, i32)> = vec![];
        for &(tick, _, eye, camera, _) in clip {
            if tick < j.start || tick > j.stop || eye != camera || !walls.clear(&eye, &[eye[0], eye[1], eye[2] + 4096.0]) { continue }
            match spans.last_mut() {
                Some((_, end)) if *end >= tick => *end = tick + TICKRATE,
                _ => spans.push((tick, tick + TICKRATE)),
            }
        }
        // HLAE writes at the capture FPS. Slow motion only changes playback in post.
        let time = |tick| (tick - j.start) as f64 / TICKRATE as f64;
        spans.iter().map(|&(a,b)| format!("between(t,{:.3},{:.3})", time(a), time(b))).collect::<Vec<_>>().join("+")
    }).collect();
    Ok((crate::extra::rains(&walls, &clips), exposure))
}

/// Makes videos of the clips already recorded.
struct Studio<'a> {
    s: &'a Settings, ffmpeg: &'a Path, encoder: &'a str, roots: &'a [PathBuf], root: &'a Path, demos: &'a [PathBuf], info: &'a Info, music: Option<&'a Music>, past: &'a History,
    say: Say<'a>, cancel: &'a AtomicBool, step: &'a dyn Fn(),
}

impl Studio<'_> {
    fn save(&self, kind: Kind, clips: Vec<Clip>, lines: Option<[String; 2]>, meta: library::Meta, big: &effects::Used) -> Res<PathBuf> {
        if self.cancel.load(Relaxed) {
            return Err(cancelled().into());
        }
        let (out, short) = (new_name(self.root.join(names(kind).0)), kind == Kind::Short);
        let song = if short { "" } else { &self.s.music }; // a Short has the sound of the game and of the effects only
        let titles = clips.iter().filter(|c| c.card.is_some()).count() as u32;
        // `past` is from before the first video of this run
        let nth_title = History::load().titles;
        let scene = |c: &Clip| {
            let m = (c.round / ROUNDS) as usize;
            crate::clutch::Scene::read(self.demos.get(m)?, self.info.maps.get(m)?, c)
        };
        post::compile_video(self.s, self.ffmpeg, self.encoder, Edit { joins: vec![], nth_title, clips, lines, vertical: short, music: self.music.filter(|_| !short), vary: self.past.made.wrapping_add(short as u32), scene: Some(&scene) }, &out, self.cancel)?;
        // lets "Videos" suggest the texts of this video, and make Shorts of it later
        let meta = library::Meta { credit: crate::songs::credit(song), music: song.into(), demos: self.demos.to_vec(), ..meta };
        std::fs::write(out.with_extension("json"), serde_json::to_string(&meta).map_err(err)?).map_err(err)?;
        // Offline test recordings must not change the next automatic selection.
        if !cfg!(test) && kind != Kind::Match { History::add(short, big, titles)? }
        (self.step)();
        Ok(out)
    }

    fn shorts(&self, mine: &[&Job], flown: &[&Job]) -> Res<Vec<PathBuf>> {
        let all = shorts(mine, self.s);
        let mut last = self.past.shorts.last().and_then(|p| p.first()).map(|b| b.0); // starts unlike the last one
        all.iter().enumerate().map(|(n, rounds)| {
            (self.say)(&if all.len() == 1 { tr!("Putting the Short together…", "Montando o Short…").into() } else { t!("Putting Short {} of {} together…", "Montando o Short {} de {}…", n + 1, all.len()) });
            let (clips, big) = short(self.roots, self.s, mine, flown, rounds, self.info, &mut last);
            let only = plan::shown(self.info, &mine.iter().filter(|j| rounds.contains(&j.round)).copied().collect::<Vec<_>>());
            // One round is named after its play; more of them, after the kills of the whole matches they are of.
            let mut of = if rounds.len() > 1 { self.info.clone() } else { only.clone() };
            of.kills.retain(|k| rounds.iter().any(|r| r / ROUNDS == k.round / ROUNDS));
            let meta = library::Meta { kills: of.kills.len(), hs: plan::hs_percent(&of), ..library::meta(&only) };
            self.save(Kind::Short, clips, None, meta, &big)
        }).collect()
    }
}

/// The demos a video came from and its player. Older runs did not write them down: the folder tells the time and the map.
fn source(s: &Settings, folder: &Path, meta: &library::Meta, replays: &[PathBuf]) -> Res<(Vec<PathBuf>, Info)> {
    let gone = tr!("The demo of this match is no longer on this PC. Download it again in Matches and try once more.", "A demo desta partida não está mais neste PC. Baixe-a de novo em Partidas e tente outra vez.");
    let read = |demos: &[PathBuf]| -> Res<Info> {
        let all = demos.iter().map(|d| {
            let who = crate::demo::players(d)?.into_iter().find(|p| p.1 == meta.player).ok_or(gone)?.0;
            crate::demo::parse(d, &who)
        }).collect::<Res<Vec<_>>>()?;
        Ok(crate::demo::join(all))
    };
    if !meta.demos.is_empty() {
        return if meta.demos.iter().all(|d| d.is_file()) { Ok((meta.demos.clone(), read(&meta.demos)?)) } else { Err(gone.into()) };
    }
    let name = folder.file_name().unwrap_or_default().to_string_lossy();
    for d in replays {
        let same = |map: &str| output_folder(s, d, map).is_ok_and(|f| name.starts_with(&*f.file_name().unwrap().to_string_lossy()));
        if !same("") { continue } // another time
        if let Some(info) = read(std::slice::from_ref(d)).ok().filter(|i| same(&i.maps[0])) {
            return Ok((vec![d.clone()], info));
        }
    }
    Err(gone.into())
}

/// Points each job to the newest clip recorded of it, with any skins, and drops the others. `cine`: the ones with this
/// camera, or the ones without any. `probe`: seconds of a clip.
fn recorded(jobs: Vec<Job>, roots: &[PathBuf], look: &str, cine: Option<Big>, probe: &dyn Fn(&Path) -> Option<f64>) -> Vec<Job> {
    let kind = format!(r"^({})(_s[0-9a-f]{{4}})?(?:_normal)?(_(\d+)-(\d+)){}\.mp4$", plan::TAKES, cine.map_or("?".into(), |b| format!("_{}", b.tag())));
    let kind = regex::Regex::new(&kind).unwrap();
    jobs.into_iter().filter_map(|mut j| {
        let l = j.local();
        let base = j.name.strip_suffix(look)?.to_string();
        let files = std::fs::read_dir(clip_path(roots, &j).parent()?).ok()?.flatten();
        let (_, file, (a, b)) = files.filter_map(|f| {
            let name = f.file_name().to_string_lossy().into_owned();
            // or an older one, without them
            let c = kind.captures([&base, &base.replace(plan::MATE, ""), &base.replace(plan::FED, ""), &base.replace(plan::FED, "").replace(plan::MATE, "")].into_iter().find_map(|b| name.strip_prefix(b.as_str()))?)?;
            let ticks = match c.get(3) {
                Some(_) => (c[4].parse().ok()?, c[5].parse().ok()?),
                None => probe(&f.path()).filter(|d| (d - l.seconds()).abs() < 1.0).map(|_| (l.start, l.end))?, // older: always the planned length
            };
            let all = l.kills.iter().all(|k| (ticks.0..ticks.1).contains(&k.tick));
            all.then(|| (f.metadata().and_then(|m| m.modified()).ok(), f.path(), ticks))
        }).max()?;
        let moved = j.start - l.start;
        (j.start, j.end) = (a + moved, b + moved);
        j.cut = (j.cut.0.max(j.start), j.cut.1.min(j.end));
        j.name = file.file_stem()?.to_string_lossy().into();
        j.cine = cine;
        Some(j)
    }).collect()
}

/// What there is of a video already made, for Shorts: CS2 does not open.
pub struct Reel { s: Settings, demos: Vec<PathBuf>, info: Info, roots: Vec<PathBuf>, mine: Vec<Job>, flown: Vec<Job> }

pub fn reel(s: &Settings, video: &Path, replays: &[PathBuf]) -> Res<Reel> {
    let root = video.parent().ok_or(tr!("Invalid video.", "Vídeo inválido."))?;
    let (demos, info) = source(s, root, &library::read_meta(video), replays)?;
    // The clips of one match are in the folder of the video; those of a compilation, in the one of each match.
    let roots = if demos.len() == 1 { vec![root.to_path_buf()] } else {
        demos.iter().zip(&info.maps).map(|(d, m)| output_folder(s, d, m)).collect::<Res<Vec<_>>>()?
    };
    let (ffmpeg, look) = (s.ffmpeg_path()?, plan::take(s));
    let probe = |p: &Path| post::probe(&ffmpeg, p).ok().map(|d| d.0);
    // A song changes which kills share a clip, and the run may have had one or not: whichever finds more.
    let (mine, found, s) = ["", "song"].map(|music| {
        let s = Settings { music: music.into(), mode: "kills".into(), only_highlights: false, ..s.clone() };
        let jobs = plan::build(&info, &s, &HashSet::new()).me;
        // Those without a camera first: a play that opened with one may have been recorded only with it.
        let found: Vec<Job> = std::iter::once(None).chain(effects::OPENERS.map(Some)).flat_map(|cine| recorded(jobs.clone(), &roots, &look, cine, &probe)).collect();
        let mine: Vec<Job> = jobs.iter().filter_map(|j| found.iter().find(|f| f.kills[0].tick == j.kills[0].tick).cloned()).collect();
        (mine, found, s)
    }).into_iter().max_by_key(|(mine, ..)| mine.iter().map(|j| j.kills.len()).sum::<usize>()).unwrap();
    if mine.is_empty() {
        return Err(tr!("The separate clips of this match are no longer in the folder. Make the video again, now with the Shorts.", "Os clipes separados desta partida não estão mais na pasta. Gere o vídeo de novo, já com os Shorts.").into());
    }
    let flown = found.into_iter().filter(|j| j.cine.is_some()).collect();
    Ok(Reel { s, demos, info, roots, mine, flown })
}

impl Reel {
    pub fn choices(&self) -> Vec<Choice> {
        choices(&self.mine.iter().collect::<Vec<_>>(), &self.info)
    }

    /// `rounds`: of each Short. They go to the folder of `video`.
    pub fn shorts(&self, video: &Path, rounds: Vec<Vec<i32>>, say: Say, progress: &dyn Fn(usize, usize), cancel: &AtomicBool) -> Res<Vec<PathBuf>> {
        let s = &Settings { short_rounds: rounds, ..self.s.clone() };
        let (mine, flown): (Vec<&Job>, Vec<&Job>) = (self.mine.iter().collect(), self.flown.iter().collect());
        let (total, done) = (shorts(&mine, s).len(), std::cell::Cell::new(0));
        if s.short_rounds.is_empty() || total == 0 {
            return Err(tr!("Choose the rounds of the Shorts.", "Escolha os rounds dos Shorts.").into());
        }
        let ffmpeg = s.ffmpeg_path()?;
        progress(0, total);
        Studio { s, ffmpeg: &ffmpeg, encoder: &post::pick_encoder(&ffmpeg, &s.encoder), roots: &self.roots, root: video.parent().unwrap(), demos: &self.demos, info: &self.info, music: None, past: &History::load(), say, cancel, step: &|| {
            done.set(done.get() + 1);
            progress(done.get(), total)
        } }.shorts(&mine, &flown)
    }
}

/// Rounds with a clip of mine, and their names: the choices for the thumbnail background.
pub fn thumb_rounds(o: &Outcome) -> Vec<(i32, String)> {
    let mut r: Vec<i32> = o.plan.me.iter().filter(|j| clip_path(&o.roots, j).is_file()).map(|j| j.round).collect();
    r.sort();
    r.dedup();
    let map = |r: i32| if o.maps.len() > 1 { format!("{}, ", plan::map_name(&o.maps[(r / ROUNDS) as usize])) } else { String::new() };
    r.into_iter().map(|r| (r, format!("{}round {}", map(r), r % ROUNDS))).collect()
}

const SCENES: &str = "thumbnails/scenes";

fn thumb_look(s: &Settings) -> String {
    format!("scale=1280:720,eq=saturation={}{}", s.saturation, post::filter(&s.filter))
}

/// A picture to take in CS2. `files`: with my weapon, and without it.
struct Scene { of: usize, round: i32, tick: i32, slot: i32, files: [PathBuf; 2] }

fn scene_files(root: &Path, round: i32) -> [PathBuf; 2] {
    ["com", "sem"].map(|w| root.join(SCENES).join(format!("R{round:02}_{w}.png")))
}

/// My player seen from in front, next to the picture `with` of a scene: the photo and the matte that cuts him out.
fn portrait_files(with: &Path) -> [PathBuf; 2] {
    ["_eu.png", "_eu_m.png"].map(|end| PathBuf::from(with.to_string_lossy().replace("_com.png", end)))
}

/// The pictures of my best rounds.
fn scenes(roots: &[PathBuf], plan: &Plan, info: &Info) -> Vec<Scene> {
    let mut jobs: Vec<&Job> = plan.me.iter().collect();
    jobs.sort_by(|a, b| better(a, b));
    let mut rounds = HashSet::new();
    let shot = |j: &Job| {
        let tick = j.kills.last()?.tick - TICKRATE / 2; // still aiming: no flash of the shot
        let blind = info.blinds.iter().any(|b| b.2 == j.slot && (b.0..b.1).contains(&tick));
        let tick = tick - (j.start - j.local().start);
        (!blind).then(|| Scene { of: j.of(), round: j.round, tick, slot: j.slot, files: scene_files(&roots[j.of()], j.round % ROUNDS) })
    };
    let all: Vec<Scene> = jobs.into_iter().filter(|j| rounds.insert(j.round)).filter_map(shot).collect();
    let mut matches = HashSet::new(); // the thumbnails of a compilation show several maps: one of each at least
    all.into_iter().enumerate().filter(|(n, s)| matches.insert(s.of) || *n < 3).map(|(_, s)| s).collect()
}

/// The pictures of all rounds: first `round`, then the ones that show the most (the less flat, the larger the file).
fn taken(folder: &Path, round: i32) -> Vec<[PathBuf; 2]> {
    let size = |p: &PathBuf| p.metadata().map_or(0, |m| m.len());
    let with = |p: &Path| PathBuf::from(p.to_string_lossy().replace("_sem.png", "_com.png"));
    let mut all: Vec<PathBuf> = std::fs::read_dir(folder.join(SCENES)).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.to_string_lossy().ends_with("_sem.png") && with(p).is_file()).collect();
    let own = format!("R{round:02}_sem.png");
    all.sort_by_key(|p| (!p.ends_with(&own), std::cmp::Reverse(size(p))));
    all.into_iter().map(|p| [with(&p), p]).collect()
}

fn scene(folder: &Path, round: i32) -> Option<[PathBuf; 2]> {
    taken(folder, round).into_iter().find(|[with, without]| shows_weapon(with, without))
}

/// One match of a compilation, for the thumbnails that show several maps.
#[derive(Serialize)]
pub struct Place { map: String, scene: [PathBuf; 2], portrait: Option<[PathBuf; 2]> }

/// The matches of a compilation that have pictures, taken from the folder of each one: <date>_<time>_<map>.
pub fn places(s: &Settings, demos: &[PathBuf]) -> Vec<Place> {
    if demos.len() < 2 {
        return vec![];
    }
    let dirs: Vec<PathBuf> = std::fs::read_dir(&s.output_dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    let name = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().to_string();
    demos.iter().filter_map(|d| {
        let start = name(&output_folder(s, d, "").ok()?);
        let mut of: Vec<_> = dirs.iter().filter_map(|f| Some((f, name(f).strip_prefix(&start)?.trim_start_matches('_').to_string()))).collect();
        of.sort_by_key(|(_, map)| map.len()); // not a renamed copy of it
        of.into_iter().find_map(|(f, map)| {
            let scene = scene(f, 0).or_else(|| taken(f, 0).into_iter().next())?;
            Some(Place { map: plan::map_name(&map), scene, portrait: portrait(f, 0) })
        })
    }).collect()
}

/// My player from in front in `round`, or in the round where he fills the most of the picture.
fn portrait(folder: &Path, round: i32) -> Option<[PathBuf; 2]> {
    let size = |p: &PathBuf| p.metadata().map_or(0, |m| m.len());
    let mut all: Vec<[PathBuf; 2]> = std::fs::read_dir(folder.join(SCENES)).ok()?.flatten().map(|e| e.path())
        .filter(|p| p.to_string_lossy().ends_with("_com.png")).map(|p| portrait_files(&p)).filter(|f| f.iter().all(|f| f.is_file()) && !blocked(&f[1])).collect();
    let own = format!("R{round:02}_eu.png");
    all.sort_by_key(|f| (!f[0].ends_with(&own), std::cmp::Reverse(size(&f[1]))));
    all.into_iter().next()
}

/// The bytes of a picture and its width.
fn pixels(p: &Path) -> Option<(Vec<u8>, usize)> {
    let mut r = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(p).ok()?)).read_info().ok()?;
    let mut data = vec![0; r.output_buffer_size()?];
    let w = r.next_frame(&mut data).ok()?.width as usize;
    Some((data, w))
}

/// Whether another player stands between the camera and me: someone in the matte reaches its sides.
fn blocked(matte: &Path) -> bool {
    let Some((data, w)) = pixels(matte) else { return true };
    let (h, px) = (data.len() / (w * 3).max(1), 3); // the mattes are RGB
    let side = (0..h).flat_map(|y| (0..w / 10).chain(w - w / 10..w).map(move |x| y * w + x));
    let total = h * (w / 10) * 2;
    side.filter(|i| data[i * px..i * px + 3].iter().any(|v| *v > 40)).count() * 50 > total
}

/// Whether the two pictures differ: looking through a scope there is no weapon on the screen.
fn shows_weapon(with: &Path, without: &Path) -> bool {
    let (Some((a, _)), Some((b, _))) = (pixels(with), pixels(without)) else { return false };
    a.len() == b.len() && a.iter().zip(&b).filter(|(a, b)| a.abs_diff(**b) > 16).count() * 40 > a.len()
}

/// What the thumbnails are drawn from, as left in thumbnails/frames.
#[derive(Default, Serialize)]
pub struct Frames {
    pub frame: Option<PathBuf>, // my screen at a kill
    pub scene: Option<[PathBuf; 2]>, // no HUD: with my weapon, and without it
    pub portrait: Option<[PathBuf; 2]>, // my player from in front, and the matte that cuts him out
}

pub fn frames(folder: &Path) -> Frames {
    let dir = folder.join("thumbnails").join("frames");
    let one = |n: &str| Some(dir.join(n)).filter(|p| p.is_file());
    let mut all: Vec<_> = std::fs::read_dir(&dir).into_iter().flatten().flatten().collect();
    all.sort_by_key(|e| e.metadata().and_then(|m| m.modified()).ok());
    let newest = all.last().map(|e| e.path()); // older versions: r<round>_<n>.png
    Frames { frame: one("frame.png").or(newest), scene: scene(folder, 0), portrait: portrait(folder, 0) }
}

/// Grabs them for `round` (0 = the round of the best moment), at the kill whose frame shows the most (kills through
/// smoke or walls first left out, flat frames lose).
pub fn thumb_frames(o: &Outcome, round: i32) -> Res<Frames> {
    let ffmpeg = o.settings.ffmpeg_path()?;
    let mut all: Vec<&Job> = o.plan.me.iter().filter(|j| clip_path(&o.roots, j).is_file()).collect();
    all.sort_by(|a, b| better(a, b));
    let mut mine: Vec<&Job> = all.iter().copied().filter(|j| round == 0 || j.round == round).collect();
    let best = mine.first().ok_or(tr!("There is no clip of yours with a kill in that round.", "Não há clipe seu com kill nesse round."))?.round;
    mine.retain(|j| j.round == best);
    let mut kills: Vec<_> = mine.iter().flat_map(|j| j.kills.iter().rev().map(move |k| (*j, k))).collect();
    if kills.iter().any(|(_, k)| !(k.thrusmoke || k.wallbang)) {
        kills.retain(|(_, k)| !(k.thrusmoke || k.wallbang));
    }
    let dir = o.folder.join("thumbnails").join("frames");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(err)?;
    let look = thumb_look(&o.settings);
    let shoot = |j: &Job, tick: i32, name: &str| post::grab(&ffmpeg, &clip_path(&o.roots, j), at(j, tick) - 0.05, &look, &dir.join(name));
    let mut top = -1.0;
    for (j, k) in kills.into_iter().take(4) {
        let busy = shoot(j, k.tick, "next.png")?;
        if busy > top {
            top = busy;
            std::fs::rename(dir.join("next.png"), dir.join("frame.png")).map_err(err)?;
        }
        if busy >= 30.0 {
            break;
        }
    }
    let _ = std::fs::remove_file(dir.join("next.png"));
    Ok(Frames { scene: scene(&o.folder, round), portrait: portrait(&o.folder, best), ..frames(&o.folder) })
}

#[cfg(test)]
pub fn report(p: &Plan, s: &Settings, m: &Music) {
    let jobs = finals(p).swap_remove(0).1;
    let top = top(jobs.iter().copied());
    let mut clips: Vec<Clip> = jobs.iter().map(|j| whole(&vec![PathBuf::new(); 9], s, j, top)).collect();
    clips[0].least.0 = 2.5;
    let fades = post::fades(&clips, s.crossfade);
    m.report(&mut clips, &fades);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_round_doubles_only_the_slow_moments() {
        let mut c = Clip { to: 106.0, kills: vec![30.0, 100.0], slow: Some(100.0), ..Default::default() };
        let windows = |clip: &Clip| capture_windows(std::slice::from_ref(clip), 1000, 7803);
        assert_eq!(windows(&c), [(7374, 7455)]);
        c.card = Some((12.0, 4));
        assert_eq!(windows(&c).len(), 2);
        // the title moves the text: both places are doubled, once each
        let mut later = c.clone();
        later.after_title();
        assert_eq!(windows(&later).len(), 2);
        assert_eq!(capture_windows(&[c.clone(), later.clone(), c.clone()], 1000, 7803).len(), 2);
        later.card = Some((5.0, 4));
        later.after_title();
        assert_eq!(later.card, Some((5.5, 4)));
        assert_eq!(capture_windows(&[c.clone(), later], 1000, 7803).len(), 3);
        c.slow = None;
        c.card = None;
        assert!(windows(&c).is_empty());
        c.rate = 2;
        assert!(windows(&c).is_empty());
    }
    use crate::plan::tests::synthetic;

    #[test]
    fn earlier_kills_come_back_only_in_their_clip() {
        let p = plan::build(&synthetic(), &Settings::default(), &HashSet::new());
        let clip = |lead, start, stop| Job { lead, start, stop, end: stop, ..p.me[0].clone() };
        let (a, b, far) = (clip(110713, 110809, 111157), clip(111090, 111186, 111400), clip(109000, 109096, 109500));
        let all = [far, a, b];
        assert_eq!([0, 1, 2].map(|i| resend(&all[i], &all)), [109008, 110721, 111158]);
    }

    /// One scene of each camera (of the dive two: under the sky and under a roof) with the real CS2, hidden, from the local demo that has the most of them (or the one of DEMO):
    /// OUT=<folder> [CAMS=orbit,angle] cargo test --release real_scenes -- --ignored --nocapture
    #[test]
    fn the_tag_goes_with_the_video() {
        let d = tempfile::tempdir().unwrap();
        let (many, one) = (d.path().join("2026-01-02_030405_compilado_2_partidas"), d.path().join("2026-01-02_0304_de_dust2"));
        for home in [&many, &one] { std::fs::create_dir_all(home.join(names(Kind::Me).1)).unwrap() }
        let video = many.join("meus_highlights.mp4");
        let meta = library::Meta { demos: vec!["X:/a.dem".into(), "X:/B.dem".into()], ..library::meta(&synthetic()) };
        std::fs::write(video.with_extension("json"), serde_json::to_string(&meta).unwrap()).unwrap();
        for f in [&video, &many.join("short.mp4"), &one.join("meus_highlights.mp4")] { std::fs::write(f, "").unwrap() }
        let (demos, folders) = made(d.path());
        assert_eq!((demos, folders), (HashSet::from(["a.dem".to_string(), "b.dem".into()]), vec![("2026-01-02_0304".to_string(), "Dust2".to_string())]));
        for f in [&video, &one.join("meus_highlights.mp4")] { std::fs::remove_file(f).unwrap() }
        assert_eq!(made(d.path()), (HashSet::new(), vec![]));
    }

    #[test]
    #[ignore]
    fn real_scenes() {
        let out = PathBuf::from(std::env::var("OUT").unwrap());
        let s = Settings { clean_hud: false, bars: true, bitrate: "30M".into(), ..Default::default() };
        let only = std::env::var("CAMS").unwrap_or_default();
        let t = std::time::Instant::now();
        let say = |m: &str| eprintln!("[{:6.1}] {m}", t.elapsed().as_secs_f64());
        let demos: Vec<PathBuf> = crate::steam::list_demos(&crate::steam::replays_dir(&crate::steam::find_cs2("").unwrap())).into_iter()
            .filter(|d| std::env::var("DEMO").map_or(true, |x| d.to_string_lossy().contains(&x))).collect();
        let next = std::sync::atomic::AtomicUsize::new(0);
        let found = std::sync::Mutex::new(vec![]);
        std::thread::scope(|scope| for _ in 0..4 {
            scope.spawn(|| while let Some(demo) = demos.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                let Ok(info) = crate::demo::parse(demo, &crate::tests::me().unwrap()) else { continue };
                let me = plan::build(&info, &s, &HashSet::new()).me;
                let scenes: Vec<Job> = crate::effects::ALL.into_iter().filter(|b| (b.shot().is_some() || *b == Big::Enemy) && (only.is_empty() || only.split(',').any(|o| o == b.tag()))).flat_map(|b| [true, false].map(|sky| (b, sky))).filter(|(b, sky)| *sky || *b == Big::Dive).filter_map(|(b, sky)| {
                    me.iter().find_map(|j| if b.opens() {
                        let mut j = j.clone();
                        fly(&info, &mut j, b);
                        Some(j)
                    } else {
                        Some(replay(&info, &s, b, j.kills.last()?, j))
                    }.filter(|j| crate::cine::free(&[demo.clone()], &info, j) && (b != Big::Dive || crate::cine::outdoors(&[demo.clone()], &info, j) == sky)))
                }).collect();
                found.lock().unwrap().push((scenes, demo, info));
            });
        });
        let (scenes, demo, info) = found.into_inner().unwrap().into_iter().max_by_key(|f| f.0.len()).unwrap();
        say(&format!("{}: {:?}", info.maps[0], scenes.iter().map(|j| (j.cine.unwrap(), j.round)).collect::<Vec<_>>()));
        let ff = s.ffmpeg_path().unwrap();
        let encoder = post::pick_encoder(&ff, &s.encoder);
        let mut cs2 = Session::open(&s, &encoder, demo, &out.join("console.log"), &Default::default(), &say).unwrap();
        for j in &scenes {
            let (big, path) = (j.cine.unwrap(), clip_path(&[out.clone()], j));
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            let points = crate::cine::camera(big, demo, &crate::cine::kills(&info, 0), j);
            let ok = cs2.record(j, &path, points.as_deref()).unwrap();
            say(&format!("{big:?} {ok} {} points, {:.1} s", points.map_or(0, |p| p.len()), j.seconds()));
            if ok {
                post::compile_video(&s, &ff, &encoder, post::Edit { clips: vec![whole(&[out.clone()], &s, j, 1.0)], ..Default::default() }, &out.join(format!("{}_R{}.mp4", big.tag(), j.round)), &Default::default()).unwrap();
            }
        }
    }

    /// How many rounds of each local match (or of the ones in DEMO, separated by commas) get an effect chosen by the app.
    #[test]
    #[ignore]
    fn real_cover() {
        let s = Settings { shorts: 0, ..Default::default() };
        let mut bad = 0;
        for demo in crate::steam::list_demos(&crate::steam::replays_dir(&crate::steam::find_cs2("").unwrap())).into_iter().filter(|d| std::env::var("DEMO").map_or(true, |x| x.split(',').any(|c| d.to_string_lossy().contains(c)))) {
            let Ok(info) = crate::demo::parse(&demo, &crate::tests::me().unwrap()) else { continue };
            let (demos, t) = ([demo], std::time::Instant::now());
            let p = plan(&info, &s, &HashSet::new(), None, &|j| crate::cine::free(&demos, &info, j), &|j| crate::cine::outdoors(&demos, &info, j), &History::default());
            let left: Vec<String> = (0..p.rounds.len()).filter(|i| !p.big.iter().any(|b| b.1 == *i)).map(|i| info.rounds[&p.rounds[i]].label()).collect();
            // lone kills that no camera suits, or only the one beside them
            let none = (0..p.can.len()).filter(|i| !p.big.iter().any(|b| b.1 == *i) && p.can[*i].iter().all(|c| p.big.iter().any(|b| b.0 == *c && b.1.abs_diff(*i) == 1))).count();
            bad += (p.big.len() < effects::covered(p.rounds.len()).min(p.rounds.len() - none) || left.iter().any(|l| ["3K", "4K", "ACE"].iter().any(|k| l.contains(k)))) as i32;
            eprintln!("{}: {} of {} in {:.1} s, {:?}, without: {left:?}, {none} take nothing", info.maps[0], p.big.len(), p.rounds.len(), t.elapsed().as_secs_f64(), p.big.iter().map(|b| b.0).collect::<Vec<_>>());
        }
        assert_eq!(bad, 0);
    }

    #[test]
    fn a_teammate_at_the_side_blocks_the_portrait() {
        let dir = std::env::temp_dir().join(format!("hl_blocked_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let save = |name: &str, wide: usize| {
            let (w, h) = (160usize, 90usize);
            let data: Vec<u8> = (0..w * h).flat_map(|i| { let x = i % w; let on = x.abs_diff(80) < 15 || x < wide; [if on { 200 } else { 16 }; 3] }).collect();
            let path = dir.join(name);
            let mut e = png::Encoder::new(std::fs::File::create(&path).unwrap(), w as u32, h as u32);
            e.set_color(png::ColorType::Rgb);
            e.write_header().unwrap().write_image_data(&data).unwrap();
            path
        };
        assert!(!blocked(&save("alone.png", 0)));
        assert!(blocked(&save("legs.png", 30)));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn final_video_goes_round_by_round() {
        let (info, none) = (synthetic(), HashSet::new());
        let order = |s: &Settings| {
            let p = plan::build(&info, s, &none);
            finals(&p).iter().map(|(_, v)| v.iter().map(|j| (j.kind, j.round)).collect::<Vec<_>>()).collect::<Vec<_>>()
        };
        use Kind::*;
        assert_eq!(order(&Settings::default()), [[(Me, 1), (Me, 1), (Victim, 1), (Victim, 1), (Victim, 1), (Me, 2)]]);
        let best = order(&Settings { auto_effects: false, order: "best_last".into(), ..Default::default() });
        assert_eq!(best[0][..2], [(Me, 2), (Me, 1)]); // rounds follow the plan; each ends with its victims
        assert_eq!(order(&Settings { auto_effects: false, include_victims: false, ..Default::default() })[0].len(), 3);
    }

    #[test]
    fn opening_and_short() {
        let (info, s, root) = (synthetic(), Settings::default(), &[PathBuf::from("x")]);
        let p = plan::build(&info, &s, &HashSet::new());
        let (all, me): (Vec<&Job>, Vec<&Job>) = (p.all().collect(), p.me.iter().collect());
        assert_eq!(all.len(), 6);
        let (clips, _) = short(root, &s, &me, &[], &[1], &info, &mut Some(Big::Freeze));
        assert_eq!((clips.len(), clips[0].slow, clips[1].slow, clips[1].freeze), (2, None, Some(4.0), false)); // not two freezes in a row
        let (clips, big) = short(root, &s, &me, &[], &[1], &info, &mut None);
        assert_eq!((clips[1].slow, clips[1].freeze, clips[1].word.clone(), big), (None, true, Some((4.0, "3K".into())), vec![(Big::Freeze, 0)]));
        assert_eq!((clips[0].from, clips[0].to), (1.5, 6.5)); // kills at 4 and 5 s
        let mut long = Job { end: me[0].start + 40 * TICKRATE, cut: (me[0].start, me[0].start + 40 * TICKRATE), ..me[0].clone() };
        long.kills[1].tick = long.start + 38 * TICKRATE;
        assert_eq!(short(root, &s, &[&long], &[], &[1], &info, &mut None).0[0].from, 10.5); // 29 s up to 1.5 s after the last kill
        assert_eq!(short(root, &s, &[&long, me[1]], &[], &[1], &info, &mut None).0.len(), 1); // no room for it
        let (clips, big) = short(root, &s, &me, &[], &[1, 2], &info, &mut Some(Big::Freeze));
        assert_eq!((clips.last().unwrap().round, clips.last().unwrap().word.clone(), big), (2, None, vec![])); // a lone kill has no name to stop for
        // Seven rounds, the first one the best: any of them can be in a Short, dealt without repeating.
        let many: Vec<Job> = (1..8).map(|n| Job { round: n, impact: 9.0 - n as f64, ..me[0].clone() }).collect();
        let many: Vec<&Job> = many.iter().collect();
        let of = |shorts: usize, chosen: &[&[i32]]| super::shorts(&many, &Settings { shorts, short_rounds: chosen.iter().map(|g| g.to_vec()).collect(), ..Default::default() });
        assert_eq!(of(3, &[]), [vec![1, 4, 7], vec![2, 5], vec![3, 6]]);
        assert_eq!((of(1, &[]).len(), of(1, &[])[0][..3].to_vec(), of(0, &[]).len(), of(20, &[]).len()), (1, vec![1, 2, 3], 0, 7));
        assert!(of(1, &[])[0].iter().map(|r| tight(&many, *r) + 1.2).sum::<f64>() < 90.0);
        assert_eq!(of(1, &[&[5, 2], &[7], &[99]]), [vec![2, 5], vec![7]]); // the ones the person chose, but not one that left the video
        assert_eq!(choices(&me, &info).iter().map(|c| (c.id, c.badge.as_str(), c.kills.len())).collect::<Vec<_>>(), [(1, info.rounds[&1].label().as_str(), 3), (2, "", 1)]);
        let raw = 7.0 + 6.0 + 4.0 + 3.0 * (2.0 + plan::VICTIM_TAIL) + 0.8;
        assert!((duration(&p, &s) - (raw + 3.0 * 0.25 - CUT - 3.0 * 0.25 - 0.3)).abs() < 0.01);
    }

    #[test]
    fn opens_with_a_whole_round() {
        let (one, none) = (synthetic(), HashSet::new());
        let rounds = |info: &Info, s: &Settings| { let mut r: Vec<i32> = plan(info, s, &none, None, &|_| false, &|_| true, &History::default()).me.iter().map(|j| j.round).collect(); r.dedup(); r };
        // Round 1 with a lone kill, round 2 with the best play, round 3 in between.
        let mut info = one.clone();
        let (lone, best) = (one.rounds[&2].clone(), one.rounds[&1].clone());
        let mut two = best.clone();
        (two.num, two.clutch) = (3, 0);
        two.kills.truncate(2);
        for (n, rd) in [(1, lone), (2, best), (3, two)] {
            let rd = crate::demo::Round { num: n, kills: rd.kills.iter().map(|k| crate::demo::Kill { round: n, tick: k.tick + n * 10000, ..k.clone() }).collect(), ..rd };
            info.rounds.insert(n, rd);
        }
        assert_eq!(rounds(&info, &Settings::default()), [2, 1, 3]); // the best, the others, the second best
        assert_eq!(rounds(&info, &Settings { auto_effects: false, order: "match".into(), ..Default::default() }), [2, 1, 3]);
        assert_eq!(rounds(&info, &Settings { auto_effects: false, order: "match".into(), intro: false, ..Default::default() }), [1, 2, 3]);
        assert_eq!(rounds(&info, &Settings { auto_effects: false, order: "best_last".into(), ..Default::default() }), [3, 1, 2]);
    }

    /// Nine rounds of two kills: 2 and 2 effects, alternating, with a round free between them; and the order of the page.
    #[test]
    fn big_effects_go_into_the_plan() {
        let one = synthetic();
        let mut info = Info { rounds: Default::default(), ..one.clone() };
        for n in 1..10 {
            let mut rd = Round { num: n, clutch: 0, ..one.rounds[&1].clone() };
            rd.kills.truncate(2);
            for k in &mut rd.kills { (k.round, k.tick) = (n, k.tick + n * 10000) }
            info.kills.extend(rd.kills.clone());
            info.rounds.insert(n, rd);
        }
        let s = Settings { auto_effects: false, order: "custom".into(), rounds: vec![9, 8, 7, 6, 5, 4, 3, 2, 1], ..Default::default() };
        let p = plan(&info, &s, &HashSet::new(), None, &|_| true, &|_| true, &History::default());
        assert_eq!(p.rounds, s.rounds);
        assert_eq!(p.big, [(Big::Death, 0), (Big::Path, 3), (Big::Death, 5), (Big::Path, 8)]);
        let seen = |list: &[Job]| { let mut r: Vec<i32> = list.iter().map(|j| j.round).collect(); r.dedup(); r };
        assert_eq!(seen(&p.victim), [9, 4]);
        let flown: Vec<&Job> = p.me.iter().filter(|j| j.cine.is_some()).collect();
        assert_eq!(flown.iter().map(|j| j.round).collect::<Vec<_>>(), [6, 1]);
        assert!(flown.iter().all(|j| j.kills[0].tick - j.start == crate::cine::LEAD));
        let p = plan(&info, &Settings { death_screens: 0, camera_paths: 0, freezes: 1, ..s }, &HashSet::new(), None, &|_| true, &|_| true, &History::default());
        assert!(p.victim.is_empty() && p.me[0].freeze.as_deref() == Some("2K"));
    }

    /// `n` rounds of two kills, the second one through a wall.
    fn rounds(n: i32) -> Info {
        let one = synthetic();
        let mut info = Info { rounds: Default::default(), kills: vec![], ..one.clone() };
        for n in 1..=n {
            let mut rd = Round { num: n, clutch: 0, ..one.rounds[&1].clone() };
            rd.kills.truncate(2);
            for k in &mut rd.kills { (k.round, k.tick) = (n, k.tick + n * 10000) }
            info.kills.extend(rd.kills.clone());
            info.rounds.insert(n, rd);
        }
        info
    }

    #[test]
    fn new_cameras_go_into_the_plan() {
        let info = rounds(20);
        let none = Settings { auto_effects: false, order: "match".into(), intro: false, death_screens: 0, camera_paths: 0, shorts: 0, ..Default::default() };
        let s = Settings { dives: 1, travels: 1, dollies: 1, xrays: 1, orbits: 1, bullets: 1, angles: 1, enemy_replays: 1, splits: 1, ..none.clone() };
        let d = tempfile::tempdir().unwrap();
        let roots = [d.path().to_path_buf()];
        let mut p = plan(&info, &s, &HashSet::new(), None, &|_| true, &|_| true, &History::default());
        assert_eq!((p.big.len(), p.replay.len(), p.me.iter().filter(|j| j.split).count()), (9, 4, 1));
        assert!(p.big.windows(2).all(|w| w[1].1 >= w[0].1 + 2));
        // each replay is the round's last kill, from the right eyes, and lasts longer than it took
        for j in &p.replay {
            let (big, k) = (j.cine.unwrap(), &j.kills[0]);
            assert_eq!((j.kills.len(), k.tick, j.slot), (1, info.rounds[&j.round].kills[1].tick, if big == Big::Enemy { 5 } else { 1 }));
            assert_eq!((k.tick - j.start, j.end - k.tick), big.span());
            assert!((j.shown() - (j.end - j.start) as f64 / 64.0 * big.rate() as f64).abs() < 1e-9);
        }
        for j in p.me.iter().filter(|j| j.cine.is_some()) { assert_eq!(j.kills[0].tick - j.start, j.cine.unwrap().span().0) }
        let plain = plan(&info, &none, &HashSet::new(), None, &|_| true, &|_| true, &History::default());
        assert!(duration(&p, &s) > duration(&plain, &none) + 6.0);
        // they come right after their round
        let all = finals(&p).swap_remove(0).1;
        for (i, j) in all.iter().enumerate().filter(|(_, j)| j.kind == Kind::Replay) { assert!(all[i - 1].round == j.round && all[i - 1].kind == Kind::Me && all.get(i + 1).is_none_or(|n| n.round != j.round)) }
        settle(&mut p, &roots);
        let names: HashSet<PathBuf> = p.all().map(|j| clip_path(&roots, j)).collect();
        assert_eq!(names.len(), p.all().count());
        for (big, _) in &p.big {
            assert_eq!(p.all().filter(|j| j.name.ends_with(&format!("_{}", big.tag()))).count(), (*big != Big::Split) as usize, "{big:?}");
        }
        // the two sides of the split screen: the same ticks, another player
        let mine = p.me.iter().find(|j| j.split).unwrap();
        let his = beside(&info, mine);
        assert_eq!((his.start, his.stop, his.end, his.slot, his.kind), (mine.start, mine.stop, mine.end, 5, Kind::Victim));
        assert_ne!(clip_path(&roots, &his), clip_path(&roots, mine));
        // a camera that cannot be made is left out, and said
        let p = plan(&info, &s, &HashSet::new(), None, &|j| j.cine != Some(Big::Orbit), &|_| true, &History::default());
        assert!(p.big.len() == 8 && effects::notice(&effects::wanted(&s), &p.big, p.rounds.len()).is_some());
    }

    #[test]
    fn manual_effects_on_a_single_kill() {
        let mut info = rounds(1);
        info.kills.truncate(1);
        info.rounds.get_mut(&1).unwrap().kills.truncate(1);
        for b in crate::effects::ALL {
            let s = Settings { only_highlights: false, intro: false, shorts: 0, chosen: [(1, Some(b))].into(), ..Default::default() };
            let p = plan(&info, &s, &HashSet::new(), None, &|_| false, &|_| false, &History::default());
            assert_eq!(p.big, vec![(b, 0)]);
            if b == Big::Death { assert_eq!(p.victim.len(), 1) }
            if b.opens() { assert_eq!(p.me[0].cine, Some(b)) }
            if matches!(b, Big::Orbit | Big::Bullet | Big::Angle | Big::Enemy) { assert_eq!(p.replay[0].cine, Some(b)) }
        }
    }

    #[test]
    fn full_round_keeps_selected_rounds_from_freeze_end_to_result() {
        use crate::config::PlayLength;
        let mut info = synthetic();
        let rd = info.rounds.get_mut(&2).unwrap();
        rd.my_death = Some(5100);
        rd.fallback_slot = Some(3);
        let skip = info.rounds[&1].kills.iter().map(|k| k.tick).collect();
        let s = Settings { play_length: PlayLength::FullRound, pre: 1., post: 0.5, music: "x".into(),
            shorts: 0, chosen: [(2, Some(Big::Path))].into(), ..Default::default() };
        let p = plan(&info, &s, &skip, Some(&music::tests::drums()), &|_| true, &|_| true, &History::default());
        assert_eq!(p.rounds, [2]);
        assert_eq!(p.me.len(), 1);
        let j = &p.me[0];
        assert_eq!((j.start, j.stop, j.cut), (4000, 8000, (4000, 8000)));
        assert_eq!(j.switches, [(5100 + 2 * TICKRATE, 3)]);
        assert_eq!(j.cine, Some(Big::Path));
        let clip = whole(&[PathBuf::new()], &s, j, 1.);
        assert_eq!((clip.from, clip.to), (0., 62.5));
        assert!(clip.camera_start > 0.);
        let p = plan::build(&info, &s, &HashSet::new());
        assert_eq!(p.me.len(), 2);
        assert_eq!(p.me[0].cut, (0, 3000));
        assert!(p.me[0].switches.is_empty());
        // with the player's HUD DemoTools2 would go to somebody else first
        assert_eq!(plan::build(&info, &Settings { clean_hud: false, ..s.clone() }, &skip).me[0].switches, [(5122, 3)]);
        // killed after my last kill with nobody left to go to: it ends on me, and nothing is asked of the camera after the end
        let mut alone = info.clone();
        let rd = alone.rounds.get_mut(&2).unwrap();
        let death = rd.kills.iter().map(|k| k.tick).max().unwrap() + 10;
        (rd.my_death, rd.fallback_slot) = (Some(death), None);
        let j = plan::build(&alone, &Settings { clean_hud: false, ..s.clone() }, &skip).me.remove(0);
        assert_eq!((j.end, j.switches.len()), (death + 22, 0));
        let whole_match = Settings { mode: "match".into(), ..s };
        assert!(!whole_match.continuous());
        assert_eq!(plan::build(&info, &whole_match, &skip).whole.len(), 2);
    }

    #[test]
    fn missing_camera_keeps_the_play_and_uses_the_pov_cache() {
        let info = synthetic();
        let root = tempfile::tempdir().unwrap();
        for big in [Big::Path, Big::Orbit, Big::Enemy] {
            let s = Settings { chosen: [(1, Some(big)), (2, None)].into(), shorts: 0, ..Default::default() };
            let mut p = plan(&info, &s, &HashSet::new(), None, &|_| true, &|_| true, &History::default());
            assert!(p.big.contains(&(big, 0)));
            available_cameras(&mut p, |_| false);
            settle(&mut p, &[root.path().to_owned()]);
            assert_eq!(p.me.iter().filter(|j| j.round == 1).map(|j| j.kills.len()).sum::<usize>(), 3);
            assert!(p.me.iter().all(|j| j.cine.is_none() && !j.name.ends_with(&Big::Path.tag())));
            assert_eq!(p.replay.len(), usize::from(big == Big::Enemy));
            assert_eq!(p.big.len(), p.replay.len());
        }
    }

    #[test]
    fn every_effect_preserves_the_selected_kills_in_all_three_modes() {
        use crate::config::PlayLength;
        let mut info = synthetic();
        info.rounds.get_mut(&1).unwrap().alone_at = 360;
        for play_length in [PlayLength::Cuts, PlayLength::Uncut, PlayLength::FullRound] {
            for big in effects::ALL {
                let s = Settings { play_length, chosen: [(1, Some(big))].into(), shorts: 0, intro: false, ..Default::default() };
                let p = plan(&info, &s, &HashSet::new(), None, &|_| true, &|_| true, &History::default());
                assert!(p.big.contains(&(big, 0)), "{play_length:?} {big:?}");
                let ticks: Vec<_> = p.me.iter().filter(|j| j.round == 1).flat_map(|j| j.kills.iter().map(|k| k.tick)).collect();
                assert_eq!(ticks, [640, 704, 1472]);
                for j in p.all() {
                    let c = whole(&[PathBuf::new()], &s, j, 1.);
                    assert!(c.kills.iter().all(|&k| c.from <= k && k < c.to), "{play_length:?} {big:?}");
                    assert!(c.pieces().iter().all(|&(a, b, from, to)| a >= 0. && b > a && from > 0. && to > 0.));
                }
            }
        }
    }

    #[test]
    fn mirage_clutch_finishes_before_switching_to_victims() {
        let mut info = synthetic();
        let mut rd = info.rounds.remove(&1).unwrap();
        rd.num = 11;
        rd.start = 60692;
        rd.end = 67495;
        rd.clutch = 4;
        rd.alone_at = 64489;
        rd.kills = [64873, 64976, 66578, 67495].into_iter().enumerate().map(|(slot, tick)| Kill {
            tick, round: 11, victim: format!("v{slot}"), victim_slot: slot as i32 + 2, ..rd.kills[0].clone()
        }).collect();
        info.kills = rd.kills.clone();
        info.rounds = [(11, rd)].into();
        let s = Settings { play_length: crate::config::PlayLength::FullRound, shorts: 0, slowmo: false,
            chosen: [(11, Some(Big::Death))].into(), ..Default::default() };
        let make = |info: &Info| plan(info, &s, &HashSet::new(), None, &|_| false, &|_| false, &History::default());
        let mut p = make(&info);
        let root = tempfile::tempdir().unwrap();
        for (job, old) in [(&p.me[0], "60692-67495"), (p.victim.last().unwrap(), "67431-67520")] {
            let folder = root.path().join(names(job.kind).1);
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join(format!("{}_{old}.mp4", job.name)), "old").unwrap();
        }
        settle(&mut p, &[root.path().to_owned()]);
        assert_eq!((p.me[0].start, p.me[0].stop, p.me[0].cut), (60692, 67591, (60692, 67591)));
        assert_eq!(p.victim.len(), 4);
        for v in &p.victim {
            assert_eq!((v.kills[0].tick - v.start, v.stop - v.kills[0].tick), (128, 22));
            let mut cached = v.clone();
            cached.end += 23;
            let song = Settings { music: "x".into(), ..Default::default() };
            let c = whole(&[PathBuf::new()], &song, &cached, 1.);
            assert_eq!(c.to - c.kills[0], plan::VICTIM_TAIL);
        }
        info.over = vec![67495];
        let last = make(&info);
        assert_eq!((last.me[0].stop, last.me[0].end), (67523, 67571));
    }

    #[test]
    fn uncut_keeps_the_gap() {
        let mut info = rounds(1);
        let rd = info.rounds.get_mut(&1).unwrap();
        rd.kills[1].tick = rd.kills[0].tick + 20 * TICKRATE;
        info.kills = rd.kills.clone();
        for uncut in [false, true] {
            let s = Settings { play_length: if uncut { crate::config::PlayLength::Uncut } else { crate::config::PlayLength::Cuts }, only_highlights: false, intro: false, shorts: 0, chosen: [(1, None)].into(), ..Default::default() };
            let p = plan(&info, &s, &HashSet::new(), None, &|_| false, &|_| false, &History::default());
            assert_eq!(p.me.len(), if uncut { 1 } else { 2 });
            if uncut {
                assert!(p.me[0].cut.0 < info.kills[0].tick && p.me[0].cut.1 > info.kills[1].tick);
                let music = Settings { music: "x".into(), ..s };
                let with_song = plan(&info, &music, &HashSet::new(), Some(&music::tests::drums()), &|_| false, &|_| false, &History::default());
                assert_eq!(with_song.me[0].cut, p.me[0].cut);
            }
        }
    }

    #[test]
    fn the_effect_chosen_for_a_round_stays_in_it() {
        let info = rounds(9);
        for auto_effects in [true, false] {
            let s = Settings { auto_effects, order: "match".into(), intro: false, include_victims: false, chosen: [(3, Some(Big::Death)), (4, Some(Big::Orbit)), (5, None), (6, Some(Big::Dive))].into(), ..Default::default() };
            let p = plan(&info, &s, &HashSet::new(), None, &|j| j.cine != Some(Big::Dive), &|_| true, &History::default());
            let of = |r: i32| p.big.iter().find(|b| p.rounds[b.1] == r).map(|b| b.0);
            assert_eq!((of(3), of(4), of(5)), (Some(Big::Death), Some(Big::Orbit), None));
            assert_eq!(of(6), Some(Big::Dive), "manual choices override the automatic filters");
            assert!(p.big.iter().map(|b| b.1).collect::<HashSet<_>>().len() == p.big.len() && p.big.windows(2).all(|w| w[0].1 < w[1].1));
            assert!(p.can.len() == 9 && p.can[0].contains(&Big::Orbit) && !p.can[0].contains(&Big::Dive));
            assert!(p.victim.iter().any(|j| j.round == 3) && p.replay.iter().any(|j| j.round == 4 && j.cine == Some(Big::Orbit)));
        }
    }

    /// With a song: a kill shown again falls on a hit too, and is recorded whole.
    #[test]
    fn the_dive_prefers_the_open_sky() {
        let info = synthetic();
        let of = |dives: usize, sky: &dyn Fn(&Job) -> bool| {
            let s = Settings { auto_effects: false, order: "match".into(), death_screens: 0, camera_paths: 0, dives, shorts: 0, ..Default::default() };
            let p = plan(&info, &s, &HashSet::new(), None, &|_| true, sky, &History::default());
            p.big.iter().map(|b| p.rounds[b.1]).collect::<Vec<_>>()
        };
        for r in of(1, &|_| true).into_iter().chain(info.rounds.keys().copied()) {
            let got = of(1, &|j| j.round == r);
            assert!(got.len() == 1 && (got[0] == r || !of(9, &|_| true).contains(&r)), "{r}: {got:?}");
        }
        assert_eq!(of(1, &|_| false).len(), 1); // none: under a roof then
    }

    #[test]
    fn replays_follow_the_song() {
        let info = rounds(8);
        let s = Settings { auto_effects: false, music: "x".into(), order: "match".into(), intro: false, death_screens: 0, camera_paths: 1, orbits: 1, enemy_replays: 1, splits: 1, shorts: 0, ..Default::default() };
        let m = music::tests::drums();
        let p = plan(&info, &s, &HashSet::new(), Some(&m), &|_| true, &|_| true, &History::default());
        assert_eq!((p.big.len(), p.replay.len()), (4, 2));
        for j in &p.replay {
            assert_eq!((j.kills[0].tick - j.start, j.end - j.kills[0].tick), j.cine.unwrap().span());
            assert!(j.cut.0 < j.kills[0].tick && j.cut.1 > j.kills[0].tick && j.cut.0 >= j.start);
        }
        let jobs = finals(&p).swap_remove(0).1;
        let mut clips: Vec<Clip> = jobs.iter().map(|j| whole(&[PathBuf::new()], &s, j, 1.0)).collect();
        let fades = post::fades(&clips, s.crossfade);
        let cues = music::arrange(&mut clips, &m, &fades, true);
        let mut at = cues[0].1;
        for (c, fade) in clips.iter().zip(&fades) {
            at -= fade;
            for k in &c.kills { assert!(m.near(at + c.shown(*k)) < 0.05, "{} at {:.2}: {:.3}", c.rate, at + c.shown(*k), m.near(at + c.shown(*k))) }
            at += c.length();
        }
    }

    /// With every effect on, a song too short for all the rounds leaves some of them out: what stays follows it.
    #[test]
    fn a_short_song_is_still_followed() {
        let info = rounds(14);
        let s = Settings { music: "x".into(), shorts: 0, ..Default::default() };
        let m = music::tests::short();
        let p = plan(&info, &s, &HashSet::new(), Some(&m), &|_| true, &|_| true, &History::default());
        assert!(p.rounds.len() >= 3 && p.rounds.len() < 14, "{:?}", p.rounds);
        let mut clips: Vec<Clip> = finals(&p).swap_remove(0).1.iter().map(|j| whole(&[PathBuf::new()], &s, j, 1.0)).collect();
        let fades = post::fades(&clips, s.crossfade);
        assert!(!music::arrange(&mut clips, &m, &fades, true).is_empty());
        // one that cannot be followed at all takes no round away
        for n in [6, 12] {
            let p = plan(&rounds(n), &s, &HashSet::new(), Some(&music::tests::silent()), &|_| true, &|_| true, &History::default());
            assert_eq!(p.rounds.len(), n as usize);
        }
    }

    #[test]
    fn cameras_of_the_shorts_take_turns() {
        use Big::*;
        let run = |on: &[Big], n: usize| { let mut last = None; (0..n).map(|_| { last = next_big(|b| on.contains(&b), last, true).or(last); last.unwrap() }).collect::<Vec<_>>() };
        assert_eq!(run(&[Path], 4), [Path, Freeze, Path, Freeze]);
        assert_eq!(run(&[Path, Dive, Xray], 5), [Path, Dive, Xray, Path, Dive]);
        assert_eq!((next_big(|_| false, Some(Freeze), true), next_big(|_| false, None, false)), (None, None));
        // what is planned for them is what they are made with
        let mut info = rounds(3);
        for rd in info.rounds.values_mut() { (rd.clutch, rd.kills) = (2, { let mut k = rd.kills.clone(); k.push(Kill { tick: k[1].tick + 64, ..k[1].clone() }); k }) }
        let s = Settings { auto_effects: false, death_screens: 0, camera_paths: 0, dives: 1, ..Default::default() };
        let p = plan(&info, &s, &HashSet::new(), None, &|_| true, &|_| true, &History::default());
        let (me, flown): (Vec<&Job>, Vec<&Job>) = (p.me.iter().collect(), p.me.iter().chain(&p.short).filter(|j| j.cine.is_some()).collect());
        let list = shorts(&me, &s).remove(0);
        let (clips, used) = short(&[PathBuf::from("x")], &s, &me, &flown, &list, &info, &mut None);
        assert_eq!(used, [(Path, 0), (Dive, 1), (Path, 2)]);
        assert_eq!(clips.iter().filter(|c| c.cine.is_some()).count(), 3);
    }

    #[test]
    fn clips_already_recorded() {
        let (d, s) = (tempfile::tempdir().unwrap(), Settings::default());
        let roots = [d.path().to_path_buf()];
        let mut p = plan(&synthetic(), &s, &HashSet::new(), None, &|_| false, &|_| true, &History::default());
        settle(&mut p, &roots);
        assert!(p.me[0].name.ends_with("_a+b_limpo4_1440x1080b_384-832"), "{}", p.me[0].name);
        // One that has more than what is asked is used; one that misses a part is not.
        std::fs::create_dir_all(d.path().join("meu_pov")).unwrap();
        for (name, used) in [("R01_ak47_a+b_limpo4_1440x1080b_400-900.mp4", false), ("R01_ak47_a+b_limpo4_1440x1080b_300-900.mp4", true)] {
            std::fs::write(d.path().join("meu_pov").join(name), "x").unwrap();
            let mut p = plan(&synthetic(), &s, &HashSet::new(), None, &|_| false, &|_| true, &History::default());
            settle(&mut p, &roots);
            let j = &p.me[0];
            assert_eq!((j.start, j.end, j.cut), if used { (300, 900, (384, 832)) } else { (384, 832, (384, 832)) });
            let c = whole(&roots, &s, j, 1.0);
            assert_eq!((c.kills[0] - c.from, c.to - c.kills[1]), (4.0, 2.0));
        }
    }

    #[test]
    fn shorts_of_recorded_clips() {
        let (d, s) = (tempfile::tempdir().unwrap(), Settings::default());
        let roots = [d.path().to_path_buf()];
        std::fs::create_dir_all(d.path().join("meu_pov")).unwrap();
        let found = |seconds: f64| recorded(plan::build(&synthetic(), &s, &HashSet::new()).me, &roots, &plan::take(&s), None, &|_| Some(seconds));
        let add = |name: &str| std::fs::write(d.path().join("meu_pov").join(name), "x").unwrap();
        add("R01_ak47_a+b_extra_hud2_300-900.mp4"); // another clip
        add("R01_ak47_a+b_hud2_s00ff_300-600.mp4"); // misses a kill
        assert!(found(7.0).is_empty());
        add("R01_ak47_a+b_hud2_s00ff_500-800.mp4"); // other skins and HUD
        let j = found(7.0).remove(0);
        assert_eq!((j.name.as_str(), j.start, j.end, j.cut), ("R01_ak47_a+b_hud2_s00ff_500-800", 500, 800, (500, 800)));
        let second = crate::demo::join(vec![synthetic(), synthetic()]); // the second match of a compilation, with its clips in its own folder
        let j = recorded(plan::build(&second, &s, &HashSet::new()).me, &[d.path().join("none"), d.path().into()], &plan::take(&s), None, &|_| None).remove(0);
        assert_eq!((j.round, j.local().start, j.local().end), (ROUNDS + 1, 500, 800));
        let older = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(older.path().join("meu_pov")).unwrap();
        std::fs::write(older.path().join("meu_pov").join("R01_ak47_a+b_hud.mp4"), "x").unwrap();
        std::fs::write(older.path().join("meu_pov").join("R01_ak47_a+b_hud2.mp4"), "x").unwrap();
        let old = |seconds: f64| recorded(plan::build(&synthetic(), &s, &HashSet::new()).me, &[older.path().into()], &plan::take(&s), None, &|_| Some(seconds)).len();
        assert_eq!((old(7.0), old(3.0)), (1, 0)); // without ticks in the name, only with the planned length
        // Recorded with the switch to a teammate, and without the kills kept in the feed.
        let mate = Job { name: format!("R09_a{}{}{}", plan::FED, plan::MATE, plan::take(&s)), ..plan::build(&synthetic(), &s, &HashSet::new()).me.remove(0) };
        add(&format!("R09_a{}{}_500-800.mp4", plan::MATE, plan::take(&s)));
        assert_eq!(recorded(vec![mate], &roots, &plan::take(&s), None, &|_| None).len(), 1);
    }

    /// Shorts of a video already made: VIDEO=<copy of its folder, with the same name>\meus_highlights.mp4 [ROUNDS="3 5+1002"]
    #[test]
    #[ignore]
    fn real_shorts() {
        let (s, video, t) = (Settings::load(), PathBuf::from(std::env::var("VIDEO").unwrap()), std::time::Instant::now());
        let replays = crate::steam::list_demos(&crate::steam::replays_dir(&crate::steam::find_cs2("").unwrap()));
        let reel = reel(&s, &video, &replays).unwrap();
        println!("read in {:.1} s", t.elapsed().as_secs_f64());
        for c in reel.choices() { println!("{c:?}") }
        // "3 5+1002": one Short of round 3, and one of rounds 5 and 1002
        let Ok(rounds) = std::env::var("ROUNDS") else { return };
        let rounds = rounds.split(' ').map(|g| g.split('+').map(|r| r.parse().unwrap()).collect()).collect();
        let made = reel.shorts(&video, rounds, &|t| println!("{t}"), &|_, _| {}, &AtomicBool::new(false)).unwrap();
        for v in made {
            println!("{} {:.1} s  {}", v.display(), post::probe(&s.ffmpeg_path().unwrap(), &v).unwrap().0, library::texts_for(&v).titles[0]);
        }
    }

    #[test]
    fn each_match_of_a_compilation_brings_its_pictures() {
        let d = tempfile::tempdir().unwrap();
        let s = Settings { auto_effects: false, output_dir: d.path().to_string_lossy().into(), ..Default::default() };
        let demos: Vec<PathBuf> = [("a.dem", 0), ("b.dem", 3600), ("c.dem", 7200)].iter().map(|(n, ago)| {
            let f = std::fs::File::create(d.path().join(n)).unwrap();
            f.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(*ago)).unwrap();
            d.path().join(n)
        }).collect();
        for (demo, map) in [(0, "de_mirage"), (0, "de_mirage_copia"), (1, "de_ancient")] { // c has none
            for f in scene_files(&output_folder(&s, &demos[demo], map).unwrap(), 4) {
                std::fs::create_dir_all(f.parent().unwrap()).unwrap();
                std::fs::write(f, "x").unwrap();
            }
        }
        assert_eq!(places(&s, &demos).iter().map(|p| p.map.as_str()).collect::<Vec<_>>(), ["Mirage", "Ancient"]);
        assert!(places(&s, &demos[..1]).is_empty());
    }

    #[test]
    fn names_reuse_and_thumbnail_frame() {
        let d = tempfile::tempdir().unwrap();
        let s = Settings::default();
        let ff = s.ffmpeg_path().unwrap();
        let first = new_name(d.path().join("meus_highlights.mp4"));
        std::fs::write(&first, "x").unwrap();
        assert!(first.ends_with("meus_highlights.mp4") && new_name(first.clone()).ends_with("meus_highlights_2.mp4"));
        assert!(!reusable(&ff, &first, 2.0)); // unreadable

        let info = synthetic();
        let plan = plan::build(&info, &s, &HashSet::new());
        let o = Outcome { folder: d.path().into(), roots: vec![d.path().into()], maps: vec![], videos: vec![], script: None, failed: vec![], plan, settings: s };
        std::fs::create_dir_all(d.path().join("meu_pov")).unwrap();
        for j in &o.plan.me {
            post::tests::make(&ff, &clip_path(&[d.path().into()], j), "320x240", j.seconds(), false);
        }
        let j = &o.plan.me[0];
        assert!(reusable(&ff, &clip_path(&[d.path().into()], j), j.seconds()) && !reusable(&ff, &clip_path(&[d.path().into()], j), j.seconds() + 0.4));
        assert_eq!(thumb_rounds(&o), [(1, "round 1".into()), (2, "round 2".into())]);
        let f = thumb_frames(&o, 0).unwrap();
        assert!(f.frame.is_some());
        assert!(thumb_frames(&o, 2).unwrap().frame.is_some() && thumb_frames(&o, 9).is_err());
    }
}

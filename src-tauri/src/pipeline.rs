//! End-to-end run: plan -> record (one hidden CS2 session) -> join the clips. UI-agnostic.
use crate::config::{err, Res, Settings};
use crate::cs2::{Say, Session};
use crate::demo::{Info, ROUNDS, TICKRATE};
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
        Kind::Short => ("short.mp4", "", ["", ""]), // made of the Me clips
    }
}

/// `roots`: the folder of each match. A clip stays in the one of its match, for any video to use.
fn clip_path(roots: &[PathBuf], j: &Job) -> PathBuf {
    roots[j.of()].join(names(j.kind).1).join(format!("{}.mp4", j.name))
}

/// meus_highlights.mp4, then meus_highlights_2.mp4…: another run of the same demo never overwrites the earlier video.
fn new_name(path: PathBuf) -> PathBuf {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let numbered = (2..).map(|n| path.with_file_name(format!("{stem}_{n}.mp4")));
    std::iter::once(path.clone()).chain(numbered).find(|p| !p.exists()).unwrap()
}

fn output_folder(s: &Settings, demo: &Path, map: &str) -> Res<PathBuf> {
    let time: DateTime<Local> = demo.metadata().and_then(|m| m.modified()).map_err(err)?.into();
    Ok(Path::new(&s.output_dir).join(plan::safe(&format!("{}_{}", time.format("%Y-%m-%d_%H%M"), map))))
}

/// A clip from a previous run is reused only if it is readable and has the planned length.
fn reusable(ffmpeg: &Path, path: &Path, seconds: f64) -> bool {
    path.is_file() && post::probe(ffmpeg, path).is_ok_and(|(d, _)| (d - seconds).abs() < 1.0)
}

/// Final videos: my kills and the POV of my victims become one video, round by round, in the planned order.
fn finals(plan: &Plan) -> Vec<(Kind, Vec<&Job>)> {
    let mut mine: Vec<&Job> = vec![];
    let mut seen = HashSet::new();
    for r in plan.me.iter().map(|j| j.round).filter(|r| seen.insert(*r)) {
        mine.extend(plan.me.iter().chain(&plan.victim).filter(|j| j.round == r));
    }
    [(Kind::Me, mine), (Kind::Match, plan.whole.iter().collect())].into_iter().filter(|f| !f.1.is_empty()).collect()
}

/// Second of the clip's file where the kill at `tick` happens.
fn at(j: &Job, tick: i32) -> f64 {
    (tick - j.start) as f64 / TICKRATE as f64
}

/// What the video may show of the clip: with a song all that was recorded, as `music::arrange` chooses.
fn whole(roots: &[PathBuf], s: &Settings, j: &Job, title: &str, top: f64) -> Clip {
    let kills: Vec<f64> = j.kills.iter().map(|k| at(j, k.tick)).collect();
    let (from, to) = if s.music.is_empty() { (at(j, j.cut.0), at(j, j.cut.1)) } else { (0.0, j.seconds()) };
    let slow = kills.last().copied().filter(|_| s.slowmo && j.slow);
    let least = match j.kind {
        Kind::Victim => (0.5, 0.2),
        Kind::Match => (kills.first().map_or(0.2, |k| k - from - 0.8), to - kills.last().unwrap_or(&(from + 1.0)) - 0.8),
        _ => (1.0, if slow.is_some() { 0.6 } else { 0.45 }),
    };
    let card = j.card.map(|(t, n)| (at(j, t), n));
    // the clutch's text is never cut; one from before the clip comes in with it (`Clip::card_at`), over the camera, which needs this long
    let least = (card.map_or(least.0, |c| if j.cine { 2.75 } else if c.0 < from { post::CARD_ROOM } else { least.0.max(kills[0] - c.0 + 0.3) }), least.1);
    Clip { path: clip_path(roots, j), title: title.into(), enemy: j.kind == Kind::Victim, from, to, kills, bends: vec![], card, slow, least, round: j.round, weight: j.impact / top.max(0.1) }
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
/// order, in which of its parts each round comes; only that is recorded.
pub fn plan(info: &Info, s: &Settings, skip: &HashSet<i32>, song: Option<&Music>) -> Plan {
    const LONG: f64 = 6.0; // before the first kill of the video, for the title and the song to build up
    const SPARE: i32 = 16; // recorded around each cut: a quarter of a second
    let mut plan = plan::build(info, s, skip);
    if plan.me.is_empty() {
        return plan;
    }
    let auto = s.order == "auto";
    let mut best: Vec<(f64, i32)> = plan.me.iter().map(|j| (j.impact, j.round)).collect();
    best.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    best.dedup();
    let mut rounds: Vec<i32> = vec![];
    for j in &plan.me { if !rounds.contains(&j.round) { rounds.push(j.round) } }
    let many = best.len() > 2;
    if auto || s.intro {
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
    let Some(m) = song else { return plan };

    let opens = &mut plan.me[0];
    let first = &opens.kills[0];
    opens.cine = !(first.thrusmoke || first.wallbang); // the camera would cross them
    opens.start = if opens.cine { first.tick - crate::cine::LEAD } else { opens.start.min(first.tick - (LONG * TICKRATE as f64) as i32) };
    let clips = |plan: &Plan| -> Vec<(Job, Clip)> {
        let top = top(plan.me.iter());
        let all = finals(plan).swap_remove(0).1;
        all.into_iter().enumerate().map(|(i, j)| {
            let mut c = whole(&vec![PathBuf::new(); info.maps.len().max(1)], s, j, "", top);
            if i == 0 && s.intro { c.least.0 = c.least.0.max(opening(&c)) }
            (j.clone(), c)
        }).collect()
    };
    // The video has the song from its start: what does not fit in it leaves, the weakest rounds first.
    let fit = |plan: &Plan| clips(plan).iter().map(|(_, c)| music::least(c) + 0.3).sum::<f64>() <= m.length - 2.0;
    while auto && rounds.len() > 3 && !fit(&plan) {
        let weak = rounds[1..rounds.len() - 1].iter().copied().min_by(|a, b| {
            let of = |r: i32| plan.me.iter().filter(|j| j.round == r).map(|j| j.impact).fold(0.0, f64::max);
            of(*a).total_cmp(&of(*b))
        }).unwrap();
        rounds.retain(|r| *r != weak);
        for list in [&mut plan.me, &mut plan.victim, &mut plan.whole] { list.retain(|j| j.round != weak) }
    }
    if auto && rounds.len() > 3 {
        let mut groups: Vec<Vec<Clip>> = vec![];
        for (j, c) in clips(&plan) {
            match groups.last_mut() { Some(g) if g[0].round == j.round => g.push(c), _ => groups.push(vec![c]) }
        }
        rounds = music::order(&groups, m, s.crossfade.max(CUT), CUT).into_iter().map(|i| rounds[i]).collect();
        sort(&mut plan, &rounds);
    }
    let (jobs, mut cuts): (Vec<Job>, Vec<Clip>) = clips(&plan).into_iter().unzip();
    let fades = post::fades(&cuts, s.crossfade);
    music::arrange(&mut cuts, m, &fades, true);
    for j in plan.me.iter_mut().chain(&mut plan.victim) {
        let Some(c) = jobs.iter().position(|o| o.name == j.name && o.round == j.round && o.kind == j.kind).map(|i| &cuts[i]) else { continue };
        let tick = |t: f64| j.start + (t * TICKRATE as f64).round() as i32;
        j.cut = (tick(c.from), tick(c.to));
        (j.start, j.end) = (j.cut.0 - SPARE, (j.cut.1 + SPARE).min(j.end.max(j.cut.1)));
        plan::finish(info, j);
    }
    plan
}

/// Names each clip after the ticks it has, or takes a recorded one that has them all: another song shows other parts.
fn settle(plan: &mut Plan, roots: &[PathBuf]) {
    for j in plan.me.iter_mut().chain(&mut plan.victim) {
        let l = j.local();
        let start = format!("{}_", j.name);
        if j.cine {
            j.name = format!("{start}{}-{}_cena", l.start, l.end); // never one recorded without the camera (_cine: those of a version that left it out)
            continue;
        }
        let folder = clip_path(roots, j);
        let old = std::fs::read_dir(folder.parent().unwrap()).into_iter().flatten().flatten().filter_map(|f| {
            let name = f.file_name().to_string_lossy().into_owned();
            let (a, b) = name.strip_prefix(&start)?.strip_suffix(".mp4")?.split_once('-')?;
            let (a, b) = (a.parse::<i32>().ok()?, b.parse::<i32>().ok()?);
            (a <= l.cut.0 && b >= l.cut.1.min(l.end)).then_some((b - a, a, b))
        }).min();
        let (a, b) = old.map_or((l.start, l.end), |o| (o.1, o.2));
        let moved = j.start - l.start;
        if old.is_some() { (j.start, j.end, j.stop) = (a + moved, b + moved, j.stop.min(b + moved)) }
        j.name = format!("{start}{a}-{b}");
    }
}

/// Which rounds go to each Short, best first. They never repeat a round, and have two or more each: a match with few
/// rounds gives fewer Shorts than asked.
pub fn shorts(me: &[&Job], wanted: usize) -> Vec<Vec<i32>> {
    let mut jobs = me.to_vec();
    jobs.sort_by(|a, b| better(a, b));
    let mut rounds: Vec<i32> = vec![];
    for j in jobs {
        if !rounds.contains(&j.round) { rounds.push(j.round) }
    }
    let n = wanted.min(5).min((rounds.len() / 2).max(1)).min(rounds.len());
    (0..n).map(|i| rounds.iter().skip(i).step_by(n).copied().collect()).collect()
}

/// The clips of a Short: the best of `rounds` opens it, the others follow, the second best last. Each is tighter than in
/// the long video. Rounds are added until it has a minute, and never more than 90 s.
fn short(roots: &[PathBuf], s: &Settings, me: &[&Job], rounds: &[i32], info: &Info) -> (Vec<i32>, Vec<Clip>) {
    let top = top(me.iter().copied());
    const MAX: f64 = 89.0; // YouTube and friends count a little differently
    const ROUND: f64 = 29.0; // what comes first in a long round is what gets cut
    const AROUND: (f64, f64) = (2.5, 1.5); // seconds before the first kill and after the last one
    let mut picked: Vec<(i32, Vec<Clip>)> = vec![];
    let mut total = 0.0;
    for &round in rounds {
        let what = info.rounds[&round].label();
        let mut jobs: Vec<&&Job> = me.iter().filter(|j| j.round == round).collect();
        jobs.sort_by_key(|j| -j.start);
        let (mut left, mut clips) = (ROUND, vec![]);
        for j in jobs {
            let mut c = whole(roots, s, j, if what.is_empty() { "1 KILL" } else { &what }, top);
            let before = if j.cine && j.card.is_none() { crate::cine::ARRIVE as f64 / TICKRATE as f64 } else { AROUND.0 }; // the Short starts in my eyes
            (c.from, c.to) = ((c.kills[0] - before).max(c.from), (c.kills[c.kills.len() - 1] + AROUND.1).min(c.to));
            let seconds = c.to - c.from + if c.slow.is_some() { SLOW } else { 0.0 };
            if seconds > left && !clips.is_empty() {
                break;
            }
            c.from += (seconds - left).max(0.0);
            c.kills.retain(|k| *k > c.from + 0.5);
            c.card = c.card.filter(|_| c.kills.first().is_some_and(|k| k - c.from >= post::CARD_ROOM));
            c.least.0 = c.least.0.min(post::CARD_ROOM);
            left -= seconds.min(left);
            clips.insert(0, c);
        }
        if total + ROUND - left <= MAX {
            total += ROUND - left;
            picked.push((round, clips));
        }
        if picked.len() > 1 && total >= 60.0 {
            break;
        }
    }
    if let Some(rest) = picked.get_mut(1..) { rest.reverse() }
    let (rounds, clips): (Vec<i32>, Vec<Vec<Clip>>) = picked.into_iter().unzip();
    (rounds, clips.concat())
}

/// Length of the final video, slow motion and crossfades included.
pub fn duration(plan: &Plan, s: &Settings) -> f64 {
    let slow = plan.all().filter(|j| s.slowmo && j.slow).count() as f64 * SLOW + plan.all().filter(|j| j.card.is_some()).count() as f64 * post::CARD;
    let rounds: HashSet<i32> = plan.all().map(|j| j.round).collect();
    plan.all().map(Job::shown).sum::<f64>() + slow - s.crossfade * rounds.len().saturating_sub(1) as f64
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
    s: &Settings, demos: &[PathBuf], info: &Info, skip: &HashSet<i32>, say: Say, progress: &dyn Fn(usize, usize), cancel: &Arc<AtomicBool>,
) -> Res<Outcome> {
    let ffmpeg = s.ffmpeg_path()?;
    let script = s.recorder == "script";
    if !s.music.is_empty() && !script { say(tr!("Listening to the song…", "Ouvindo a música…")) }
    let music = if script { None } else { Music::cached(&ffmpeg, &s.music)? };
    let mut plan = self::plan(info, s, skip, music.as_deref());
    let roots = demos.iter().zip(&info.maps).map(|(d, m)| output_folder(s, d, m)).collect::<Res<Vec<_>>>()?;
    if !script { settle(&mut plan, &roots) }
    let jobs: Vec<&Job> = plan.all().collect();
    if jobs.is_empty() {
        return Err(tr!("No plays selected.", "Nenhum momento selecionado.").into());
    }
    if script && demos.len() > 1 {
        return Err(tr!("The script for OBS is made for one match at a time. For a compilation, change the recording method in Settings.", "O roteiro para o OBS é de uma partida por vez. Para o compilado, troque o método de gravação em Ajustes.").into());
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
    let total = jobs.len() + finals.len() + shorts(&plan.me.iter().collect::<Vec<_>>(), s.shorts).len();
    let mut todo: Vec<&&Job> = jobs.iter().filter(|j| !reusable(&ffmpeg, &clip_path(&roots, j), j.seconds())).collect();
    todo.sort_by_key(|j| j.end); // match by match, the last round last: if the end of the match shows up, no clip comes after it
    let missing = todo.len();
    let mut done = jobs.len() - missing;
    if done > 0 {
        say(&t!("{done} clips were already done.", "{done} clipes já estavam prontos."));
    }
    progress(done, total);

    let (mut failed, mut tried) = (vec![], 0);
    let look = format!("{}{}{}", crate::skins::tag(s), s.sky, s.filter);
    for old in roots.iter().map(|r| r.join(SCENES)) {
        if std::fs::read_to_string(old.join("skins.txt")).ok().as_ref() != Some(&look) {
            let _ = std::fs::remove_dir_all(old); // taken with other skins, sky or colors
        }
    }
    let scenes = scenes(&roots, &plan, info);
    for (m, (demo, home)) in demos.iter().zip(&roots).enumerate() {
        // Each match has its own demo, so its own CS2.
        let todo: Vec<Job> = todo.iter().filter(|j| j.of() == m).map(|j| j.local()).collect();
        let scenes: Vec<&Scene> = scenes.iter().filter(|s| s.of == m && !portrait_files(&s.files[0])[1].is_file()).collect();
        if todo.is_empty() && scenes.is_empty() {
            continue;
        }
        let map = if demos.len() > 1 { format!("{}: ", plan::map_name(&info.maps[m])) } else { String::new() };
        let of_match = |e: String| if e == cancelled() { e } else { format!("{map}{e}") };
        make(home)?;
        crate::skins::write(s, &info.me_id, &info.me_name)?;
        let mut session: Option<Session> = None;
        if !scenes.is_empty() {
            // before the clips: the last one may end the match
            match Session::open(s, &encoder, demo, &home.join("console.log"), cancel, say) {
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
                drop(session.take()); // once the match is over the camera never leaves the winners: start again
            }
            let session = match &mut session {
                Some(open) => open,
                none => none.insert(Session::open(s, &encoder, demo, &home.join("console.log"), cancel, say).map_err(of_match)?),
            };
            let path = clip_path(&roots, j);
            std::fs::create_dir_all(path.parent().unwrap()).map_err(err)?;
            tried += 1;
            say(&t!("{map}Recording clip {tried} of {missing}", "{map}Gravando clipe {tried} de {missing}"));
            let camera = if j.cine { crate::cine::path(demo, j) } else { None };
            if j.cine && camera.is_none() {
                say(tr!("Warning: the opening camera was left out of this play.", "Aviso: a câmera da abertura ficou de fora nesta jogada."));
            }
            if !session.record(j, &path, camera.as_deref())? {
                let _ = std::fs::remove_file(&path);
                say(&t!("Warning: clip {} failed.", "Aviso: o clipe {} falhou.", j.name));
                failed.push(j.name.clone());
                if failed.len() == 2 && tried == 2 {
                    // nothing works: stop instead of failing every clip at its timeout
                    return Err(tr!("The first two clips failed. If CS2 was updated recently, HLAE needs a new version.", "Os dois primeiros clipes falharam. Se o CS2 atualizou há pouco, o HLAE precisa de uma versão nova.").into());
                }
            }
            done += 1;
            progress(done, total);
        }
        say(tr!("Closing CS2…", "Fechando o CS2…"));
        drop(session);
    }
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
    let studio = Studio { s, ffmpeg: &ffmpeg, encoder: &encoder, roots: &roots, root: &root, demos, info, music: music.as_deref(), say, cancel, step: &|| {
        count.set(count.get() + 1);
        progress(count.get(), total)
    } };
    let mut videos = vec![];
    for (kind, jobs) in finals {
        let jobs: Vec<&Job> = jobs.into_iter().filter(|j| clip_path(&roots, j).is_file()).collect();
        if jobs.is_empty() {
            continue;
        }
        let mut clips: Vec<Clip> = jobs.iter().map(|j| whole(&roots, s, j, &j.title, top(jobs.iter().copied()))).collect();
        say(&t!("Putting the video together with {} clips…", "Montando o vídeo com {} clipes…", clips.len()));
        if s.intro && kind == Kind::Me {
            clips[0].least.0 = clips[0].least.0.max(opening(&clips[0]));
        }
        let [best, plays] = names(kind).2;
        let map = if info.maps.len() > 1 { "CS2".into() } else { plan::place(info) };
        // The numbers are of the whole match, also when the video has only a part of it.
        let lines = s.intro.then(|| [format!("{} - {best} {map} {plays}", info.me_name), plan::stats(info)]);
        videos.push(studio.save(kind, clips, lines, library::meta(info))?);
        let mine: Vec<&Job> = jobs.into_iter().filter(|j| j.kind == Kind::Me).collect();
        videos.extend(studio.shorts(&mine)?);
    }
    if videos.is_empty() {
        return Err(tr!("No clip was recorded.", "Nenhum clipe foi gravado.").into());
    }
    Ok(outcome(videos, None, failed))
}

/// Makes videos of the clips already recorded.
struct Studio<'a> {
    s: &'a Settings, ffmpeg: &'a Path, encoder: &'a str, roots: &'a [PathBuf], root: &'a Path, demos: &'a [PathBuf], info: &'a Info, music: Option<&'a Music>,
    say: Say<'a>, cancel: &'a AtomicBool, step: &'a dyn Fn(),
}

impl Studio<'_> {
    fn save(&self, kind: Kind, clips: Vec<Clip>, lines: Option<[String; 2]>, meta: library::Meta) -> Res<PathBuf> {
        if self.cancel.load(Relaxed) {
            return Err(cancelled().into());
        }
        let out = new_name(self.root.join(names(kind).0));
        post::compile_video(self.s, self.ffmpeg, self.encoder, Edit { clips, lines, vertical: kind == Kind::Short, music: self.music }, &out, self.cancel)?;
        // lets "Videos" suggest the texts of this video, and make Shorts of it later
        let meta = library::Meta { credit: crate::songs::credit(&self.s.music), music: self.s.music.clone(), demos: self.demos.to_vec(), ..meta };
        std::fs::write(out.with_extension("json"), serde_json::to_string(&meta).map_err(err)?).map_err(err)?;
        (self.step)();
        Ok(out)
    }

    fn shorts(&self, mine: &[&Job]) -> Res<Vec<PathBuf>> {
        let all = shorts(mine, self.s.shorts);
        all.iter().enumerate().map(|(n, rounds)| {
            (self.say)(&if all.len() == 1 { tr!("Putting the Short together…", "Montando o Short…").into() } else { t!("Putting Short {} of {} together…", "Montando o Short {} de {}…", n + 1, all.len()) });
            let (rounds, clips) = short(self.roots, self.s, mine, rounds, self.info);
            let only = plan::shown(self.info, &mine.iter().filter(|j| rounds.contains(&j.round)).copied().collect::<Vec<_>>());
            let lines = Some([String::new(), format!("{}  /  {}", self.info.me_name, plan::place(&only)).to_uppercase()]);
            // One round is named after its play; more of them, after the kills of the whole match.
            let of = if rounds.len() > 1 { self.info } else { &only };
            let meta = library::Meta { kills: of.kills.len(), hs: plan::hs_percent(of), ..library::meta(&only) };
            self.save(Kind::Short, clips, lines, meta)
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

/// Points each job to the newest clip recorded of it, with any skins, and drops the others. `probe`: seconds of a clip.
fn recorded(jobs: Vec<Job>, roots: &[PathBuf], look: &str, probe: &dyn Fn(&Path) -> Option<f64>) -> Vec<Job> {
    let kind = format!(r"^({})(_s[0-9a-f]{{4}})?(_(\d+)-(\d+))?\.mp4$", plan::TAKES);
    let kind = regex::Regex::new(&kind).unwrap();
    jobs.into_iter().filter_map(|mut j| {
        let l = j.local();
        let base = j.name.strip_suffix(look)?.to_string();
        let files = std::fs::read_dir(clip_path(roots, &j).parent()?).ok()?.flatten();
        let (_, file, (a, b)) = files.filter_map(|f| {
            let name = f.file_name().to_string_lossy().into_owned();
            let c = kind.captures(name.strip_prefix(&base)?)?;
            let ticks = match c.get(3) {
                Some(_) => (c[4].parse().ok()?, c[5].parse().ok()?),
                None => probe(&f.path()).filter(|d| (d - l.seconds()).abs() < 1.0).map(|_| (l.start, l.end))?, // older: always the planned length
            };
            let all = l.kills.iter().all(|k| (ticks.0..ticks.1).contains(&(k.tick - (j.start - l.start))));
            all.then(|| (f.metadata().and_then(|m| m.modified()).ok(), f.path(), ticks))
        }).max()?;
        let moved = j.start - l.start;
        (j.start, j.end) = (a + moved, b + moved);
        j.cut = (j.cut.0.max(j.start), j.cut.1.min(j.end));
        j.name = file.file_stem()?.to_string_lossy().into();
        Some(j)
    }).collect()
}

/// More Shorts of a video already made, with its song and the clips in its folder: CS2 does not open.
pub fn more_shorts(s: &Settings, video: &Path, replays: &[PathBuf], say: Say, progress: &dyn Fn(usize, usize), cancel: &AtomicBool) -> Res<Vec<PathBuf>> {
    let root = video.parent().ok_or(tr!("Invalid video.", "Vídeo inválido."))?;
    let meta = library::read_meta(video);
    say(tr!("Reading the match…", "Lendo a partida…"));
    let (demos, info) = source(s, root, &meta, replays)?;
    let music = if !meta.music.is_empty() { meta.music } else if !meta.credit.is_empty() {
        crate::songs::by_credit(&meta.credit).map_or(s.music.clone(), |p| p.to_string_lossy().into())
    } else if meta.demos.is_empty() { s.music.clone() } else { String::new() };
    let s = &Settings { music: if Path::new(&music).is_file() { music } else { String::new() }, mode: "kills".into(), only_highlights: false, ..s.clone() };
    // The clips of one match are in the folder of the video; those of a compilation, in the one of each match.
    let roots = if demos.len() == 1 { vec![root.to_path_buf()] } else {
        demos.iter().zip(&info.maps).map(|(d, m)| output_folder(s, d, m)).collect::<Res<Vec<_>>>()?
    };
    let ffmpeg = s.ffmpeg_path()?;
    let look = plan::take(s);
    // A song changes which kills share a clip, and the run may have had none: whichever finds more.
    let silent = Settings { music: String::new(), ..s.clone() };
    let seconds = |p: &Path| post::probe(&ffmpeg, p).ok().map(|d| d.0);
    let jobs = [s, &silent].map(|s| recorded(plan::build(&info, s, &HashSet::new()).me, &roots, &look, &seconds)).into_iter()
        .max_by_key(|j| j.iter().map(|j| j.kills.len()).sum::<usize>()).unwrap();
    if jobs.is_empty() {
        return Err(tr!("The separate clips of this match are no longer in the folder. Make the video again, now with the Shorts.", "Os clipes separados desta partida não estão mais na pasta. Gere o vídeo de novo, já com os Shorts.").into());
    }
    let mine: Vec<&Job> = jobs.iter().collect();
    if !s.music.is_empty() { say(tr!("Listening to the song…", "Ouvindo a música…")) }
    let music = Music::cached(&ffmpeg, &s.music)?;
    let encoder = post::pick_encoder(&ffmpeg, &s.encoder);
    let (total, done) = (shorts(&mine, s.shorts).len(), std::cell::Cell::new(0));
    progress(0, total);
    Studio { s, ffmpeg: &ffmpeg, encoder: &encoder, roots: &roots, root, demos: &demos, info: &info, music: music.as_deref(), say, cancel, step: &|| {
        done.set(done.get() + 1);
        progress(done.get(), total)
    } }.shorts(&mine)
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
    let mut clips: Vec<Clip> = jobs.iter().map(|j| whole(&vec![PathBuf::new(); 9], s, j, "", top)).collect();
    clips[0].least.0 = 2.5;
    let fades = post::fades(&clips, s.crossfade);
    m.report(&mut clips, &fades);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::tests::synthetic;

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
        let best = order(&Settings { order: "best_last".into(), ..Default::default() });
        assert_eq!(best[0][..2], [(Me, 2), (Me, 1)]); // rounds follow the plan; each ends with its victims
        assert_eq!(order(&Settings { include_victims: false, ..Default::default() })[0].len(), 3);
    }

    #[test]
    fn opening_and_short() {
        let (info, s, root) = (synthetic(), Settings::default(), &[PathBuf::from("x")]);
        let p = plan::build(&info, &s, &HashSet::new());
        let (all, me): (Vec<&Job>, Vec<&Job>) = (p.all().collect(), p.me.iter().collect());
        assert_eq!(all.len(), 6);
        let (rounds, clips) = short(root, &s, &me, &[1], &info);
        assert_eq!((rounds, clips.len(), clips[0].slow, clips[1].slow), (vec![1], 2, None, Some(4.0)));
        assert_eq!((clips[0].from, clips[0].to), (1.5, 6.5)); // kills at 4 and 5 s
        let mut long = Job { end: me[0].start + 40 * TICKRATE, cut: (me[0].start, me[0].start + 40 * TICKRATE), ..me[0].clone() };
        long.kills[1].tick = long.start + 38 * TICKRATE;
        assert_eq!(short(root, &s, &[&long], &[1], &info).1[0].from, 10.5); // 29 s up to 1.5 s after the last kill
        assert_eq!(short(root, &s, &[&long, me[1]], &[1], &info).1.len(), 1); // no room for it
        assert_eq!(short(root, &s, &me, &[1, 2], &info).0, [1, 2]);
        // Seven rounds, the first one the best: dealt without repeating, two or more to each Short.
        let many: Vec<Job> = (1..8).map(|n| Job { round: n, impact: 9.0 - n as f64, ..me[0].clone() }).collect();
        let many: Vec<&Job> = many.iter().collect();
        assert_eq!(shorts(&many, 1), [[1, 2, 3, 4, 5, 6, 7]]);
        assert_eq!(shorts(&many, 5), [vec![1, 4, 7], vec![2, 5], vec![3, 6]]);
        assert_eq!((shorts(&many, 0).len(), shorts(&[], 5).len(), shorts(&many[..1], 5).len()), (0, 0, 1));
        assert!((duration(&p, &s) - (7.0 + 6.0 + 4.0 + 3.0 * 1.4 + 0.8 - 0.3)).abs() < 0.1);
    }

    #[test]
    fn opens_with_a_whole_round() {
        let (one, none) = (synthetic(), HashSet::new());
        let rounds = |info: &Info, s: &Settings| { let mut r: Vec<i32> = plan(info, s, &none, None).me.iter().map(|j| j.round).collect(); r.dedup(); r };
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
        assert_eq!(rounds(&info, &Settings { order: "match".into(), ..Default::default() }), [2, 1, 3]);
        assert_eq!(rounds(&info, &Settings { order: "match".into(), intro: false, ..Default::default() }), [1, 2, 3]);
        assert_eq!(rounds(&info, &Settings { order: "best_last".into(), ..Default::default() }), [3, 1, 2]);
    }

    #[test]
    fn clips_already_recorded() {
        let (d, s) = (tempfile::tempdir().unwrap(), Settings::default());
        let roots = [d.path().to_path_buf()];
        let mut p = plan(&synthetic(), &s, &HashSet::new(), None);
        settle(&mut p, &roots);
        assert!(p.me[0].name.ends_with("_a+b_limpo3_1440x1080b_384-832"), "{}", p.me[0].name);
        // One that has more than what is asked is used; one that misses a part is not.
        std::fs::create_dir_all(d.path().join("meu_pov")).unwrap();
        for (name, used) in [("R01_ak47_a+b_limpo3_1440x1080b_400-900.mp4", false), ("R01_ak47_a+b_limpo3_1440x1080b_300-900.mp4", true)] {
            std::fs::write(d.path().join("meu_pov").join(name), "x").unwrap();
            let mut p = plan(&synthetic(), &s, &HashSet::new(), None);
            settle(&mut p, &roots);
            let j = &p.me[0];
            assert_eq!((j.start, j.end, j.cut), if used { (300, 900, (384, 832)) } else { (384, 832, (384, 832)) });
            let c = whole(&roots, &s, j, "", 1.0);
            assert_eq!((c.kills[0] - c.from, c.to - c.kills[1]), (4.0, 2.0));
        }
    }

    #[test]
    fn shorts_of_recorded_clips() {
        let (d, s) = (tempfile::tempdir().unwrap(), Settings::default());
        let roots = [d.path().to_path_buf()];
        std::fs::create_dir_all(d.path().join("meu_pov")).unwrap();
        let found = |seconds: f64| recorded(plan::build(&synthetic(), &s, &HashSet::new()).me, &roots, &plan::take(&s), &|_| Some(seconds));
        let add = |name: &str| std::fs::write(d.path().join("meu_pov").join(name), "x").unwrap();
        add("R01_ak47_a+b_extra_hud2_300-900.mp4"); // another clip
        add("R01_ak47_a+b_hud2_s00ff_300-600.mp4"); // misses a kill
        assert!(found(7.0).is_empty());
        add("R01_ak47_a+b_hud2_s00ff_500-800.mp4"); // other skins and HUD
        let j = found(7.0).remove(0);
        assert_eq!((j.name.as_str(), j.start, j.end, j.cut), ("R01_ak47_a+b_hud2_s00ff_500-800", 500, 800, (500, 800)));
        let older = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(older.path().join("meu_pov")).unwrap();
        std::fs::write(older.path().join("meu_pov").join("R01_ak47_a+b_hud.mp4"), "x").unwrap();
        std::fs::write(older.path().join("meu_pov").join("R01_ak47_a+b_hud2.mp4"), "x").unwrap();
        let old = |seconds: f64| recorded(plan::build(&synthetic(), &s, &HashSet::new()).me, &[older.path().into()], &plan::take(&s), &|_| Some(seconds)).len();
        assert_eq!((old(7.0), old(3.0)), (1, 0)); // without ticks in the name, only with the planned length
    }

    /// Shorts of a video already made: VIDEO=<copy of its folder, with the same name>\meus_highlights.mp4
    #[test]
    #[ignore]
    fn real_shorts() {
        let s = Settings { shorts: 2, ..Settings::load() };
        let replays = crate::steam::list_demos(&crate::steam::replays_dir(&crate::steam::find_cs2("").unwrap()));
        let made = more_shorts(&s, Path::new(&std::env::var("VIDEO").unwrap()), &replays, &|t| println!("{t}"), &|_, _| {}, &AtomicBool::new(false)).unwrap();
        for v in made {
            println!("{} {:.1} s  {}", v.display(), post::probe(&s.ffmpeg_path().unwrap(), &v).unwrap().0, library::texts_for(&v).titles[0]);
        }
    }

    #[test]
    fn each_match_of_a_compilation_brings_its_pictures() {
        let d = tempfile::tempdir().unwrap();
        let s = Settings { output_dir: d.path().to_string_lossy().into(), ..Default::default() };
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
        assert!(reusable(&ff, &clip_path(&[d.path().into()], j), j.seconds()) && !reusable(&ff, &clip_path(&[d.path().into()], j), j.seconds() + 4.0));
        assert_eq!(thumb_rounds(&o), [(1, "round 1".into()), (2, "round 2".into())]);
        let f = thumb_frames(&o, 0).unwrap();
        assert!(f.frame.is_some());
        assert!(thumb_frames(&o, 2).unwrap().frame.is_some() && thumb_frames(&o, 9).is_err());
    }
}

//! Turns the demo analysis + settings into recording jobs (and the manual OBS script).
use crate::config::{err, Res, Settings};
use crate::effects::Big;
use crate::demo::{Info, Kill, Round, ROUNDS, TICKRATE, TICKS};
use serde::Serialize;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// In the name of a clip that starts with my earlier kills of the round in the kill feed.
pub const FED: &str = "_feed";
/// In the name of a clip with the player's HUD that goes to a teammate after my death: the older ones went twice.
pub const MATE: &str = "_mate";
/// Any end `take` gave to the name of a clip, before the skins. 2 = recorded at 1280x960 with the player's graphics; 3 = the kill feed fades. "rain" = it fell indoors too.
pub const TAKES: &str = r"_(?:hud|limpo)(?:2|[34]_\d+x\d+[a-z]*)";
/// End of the name of every clip: how it is recorded, so that the ones made in another way are not reused.
pub fn take(s: &Settings) -> String {
    let (w, h) = s.record_size();
    format!("_{}4_{w}x{h}{}{}{}{}{}{}", if s.clean_hud { "limpo" } else { "hud" }, if s.blurred() { "b" } else { "" }, if s.focus { "f" } else { "" }, if s.feed { "" } else { "x" }, s.sky, if s.weather == "rain" { "shower3slope" } else { "" }, crate::skins::tag(s))
}

/// Longest a clip runs (seconds before, after the kill), whatever the settings: a lone kill and the victim's view.
const LONE: (f64, f64) = (2.5, 1.5);
/// With the player's HUD, DemoTools2 leaves who died 2 s of the clock later. A recording is slow, so that is only 23 to 41
/// ticks of the match. shortcut: a constant for up to 480 pictures a second, measure again with motion blur at 120 fps.
const LEAVES: i32 = 22;
/// After my death the camera goes to a teammate: with the player's HUD before DemoTools2 picks one of its own, or it would jump twice.
fn goes_on(s: &Settings, death: i32) -> i32 { death + if s.clean_hud { 2 * TICKRATE } else { LEAVES } }
pub const VICTIM_TAIL: f64 = LEAVES as f64 / TICKRATE as f64;
const VICTIM: (f64, f64) = (2.0, VICTIM_TAIL);
/// With a song: what it may choose from in the victim's view, and how far apart the kills of one clip may be.
const VICTIM_SONG: (f64, f64) = (2.5, VICTIM.1);
const APART: f64 = 4.5;
const CALM: f64 = 7.0; // longest wait between two kills of a clutch kept in one take
const CARD_WAIT: f64 = 6.0; // the clutch's text: at most this long before its first kill
const CARD_ROOM: f64 = crate::post::CARD_ROOM; // and at least this long

pub const WEAPONS: &[(&str, &str)] = &[
    ("ak47", "AK-47"), ("m4a1_silencer", "M4A1-S"), ("m4a1", "M4A4"), ("awp", "AWP"), ("deagle", "Desert Eagle"),
    ("usp_silencer", "USP-S"), ("glock", "Glock-18"), ("hkp2000", "P2000"), ("p250", "P250"),
    ("fiveseven", "Five-SeveN"), ("tec9", "Tec-9"), ("cz75a", "CZ75-Auto"), ("elite", "Dual Berettas"),
    ("revolver", "R8 Revolver"), ("galilar", "Galil AR"), ("famas", "FAMAS"), ("sg556", "SG 553"), ("aug", "AUG"),
    ("ssg08", "SSG 08"), ("scar20", "SCAR-20"), ("g3sg1", "G3SG1"), ("mac10", "MAC-10"), ("mp9", "MP9"),
    ("mp7", "MP7"), ("mp5sd", "MP5-SD"), ("ump45", "UMP-45"), ("p90", "P90"), ("bizon", "PP-Bizon"),
    ("nova", "Nova"), ("xm1014", "XM1014"), ("mag7", "MAG-7"), ("sawedoff", "Sawed-Off"), ("m249", "M249"),
    ("negev", "Negev"), ("hegrenade", "HE"), ("inferno", "Molotov"), ("molotov", "Molotov"),
    ("flashbang", "Flashbang"), ("smokegrenade", "Smoke"), ("decoy", "Decoy"),
    ("taser", "Zeus"), ("planted_c4", "C4"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind { Me, Victim, Match, Short, Replay }

#[derive(Clone, Debug, Serialize)]
pub struct Job {
    pub name: String, // file stem
    pub kind: Kind,
    pub round: i32,
    pub lead: i32, // demo ticks: playback starts here, the recording at `start`
    pub start: i32, // what is recorded
    pub end: i32,
    pub cut: (i32, i32), // what is shown of it
    pub stop: i32, // the recording ends here; its last picture stays until `end`
    pub reset: i32, // start of the round, which cleans the screen
    pub round_end: i32,
    pub slot: i32,                  // spectate with `spec_player slot+1`
    pub switches: Vec<(i32, i32)>,  // (tick, slot) camera changes mid-clip
    pub title: String,              // subtle white text in the corner ("ROUND 3  ·  4K"); the POV of a victim has none
    pub badge: String,              // "4K · CLUTCH 1v2"
    pub kills: Vec<Kill>,
    pub score: f64, // how good the moment is (multikill, clutch, style)
    pub impact: f64, // of its whole round
    pub slow: bool, // ends in the last kill of a 4K, ACE or clutch: shown in slow motion
    pub cine: Option<Big>, // its camera: until just before its first kill it flies into my eyes; in a replay, all the time
    pub split: bool, // its last kill shares the screen with the victim's view
    pub freeze: Option<String>, // the picture stops at its last kill, under this text
    pub before: Vec<(i32, i32)>, // (tick, victim's slot) of my kills of the round before this clip
    pub card: Option<(i32, i32)>, // (tick, enemies): a clutch begins, "1x3" comes in over a slow moment
}

impl Job {
    pub fn seconds(&self) -> f64 {
        (self.end - self.start) as f64 / TICKRATE as f64
    }
    /// Seconds it takes in the video.
    pub fn shown(&self) -> f64 {
        (self.cut.1.min(self.end) - self.cut.0) as f64 / TICKRATE as f64 * self.rate() as f64
    }
    /// How many times slower a replay is shown.
    pub fn rate(&self) -> u32 {
        self.cine.filter(|_| self.kind == Kind::Replay).map_or(1, Big::rate)
    }
    /// Which of the joined matches it is of.
    pub fn of(&self) -> usize {
        (self.round / ROUNDS) as usize
    }
    /// With the ticks of its own demo, to record it.
    pub fn local(&self) -> Job {
        let t = self.of() as i32 * TICKS;
        Job {
            lead: self.lead - t, start: self.start - t, end: self.end - t, cut: (self.cut.0 - t, self.cut.1 - t), stop: self.stop - t, reset: self.reset - t, round_end: self.round_end - t,
            switches: self.switches.iter().map(|s| (s.0 - t, s.1)).collect(),
            kills: self.kills.iter().map(|k| Kill { tick: k.tick - t, ..k.clone() }).collect(), card: self.card.map(|c| (c.0 - t, c.1)), before: self.before.iter().map(|k| (k.0 - t, k.1)).collect(), ..self.clone()
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Plan {
    pub me: Vec<Job>, pub victim: Vec<Job>, pub whole: Vec<Job>,
    pub replay: Vec<Job>, // a kill again, after its round, from another camera
    pub beside: Vec<Job>, // the victims' side of the split screens: never shown alone
    pub short: Vec<Job>, // clips only the Shorts use: a clutch again, now with a camera before it
    pub rounds: Vec<i32>, // in the order of the video
    pub big: crate::effects::Used, // the places are of `rounds`
    pub can: Vec<Vec<Big>>, // candidates for automatic editing
}

impl Plan {
    pub fn notice(&self, s: &Settings) -> Option<String> {
        if self.rounds.iter().all(|r| s.chosen.contains_key(r)) { return None }
        crate::effects::notice(&crate::effects::wanted(s), &self.big, self.rounds.len())
    }

    pub fn all(&self) -> impl Iterator<Item = &Job> {
        self.me.iter().chain(&self.victim).chain(&self.replay).chain(&self.whole)
    }
}

pub fn safe(name: &str) -> String {
    static UNSAFE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"[^\w\-+.]+").unwrap());
    UNSAFE.replace_all(name, "_").trim_matches('_').chars().take(120).collect()
}

pub fn weapon_name(w: &str) -> String {
    if w.starts_with("knife") || w.starts_with("bayonet") {
        return tr!("Knife", "Faca").into();
    }
    match w {
        "incgrenade" => return tr!("Incendiary", "Incendiária").into(),
        "world" => return tr!("World", "Mundo").into(),
        _ => {}
    }
    WEAPONS.iter().find(|x| x.0 == w).map_or_else(|| w.replace('_', " ").to_uppercase(), |x| x.1.into())
}

pub fn map_name(m: &str) -> String {
    let m = m.strip_prefix("de_").or(m.strip_prefix("cs_")).unwrap_or(m);
    m.split('_').map(|w| {
        let mut c = w.chars();
        c.next().map(|f| f.to_uppercase().collect::<String>() + &c.as_str().to_lowercase()).unwrap_or_default()
    }).collect::<Vec<_>>().join(" ")
}

/// What the texts call the place: the map, or how many matches (those with a kill of mine) when they are of several maps.
pub fn place(info: &Info) -> String {
    let mut with: Vec<usize> = info.rounds.iter().filter(|r| !r.1.kills.is_empty()).map(|r| (r.0 / ROUNDS) as usize).collect();
    with.dedup();
    let first = info.maps.get(with.first().copied().unwrap_or(0)).map_or("", String::as_str);
    if with.iter().all(|m| info.maps[*m] == first) { map_name(first) } else { format!("{} Matches", with.len()) }
}

/// Merges [start, end] windows (sorted) that overlap or are at most `gap` apart; returns index ranges.
fn merge(windows: &[(i32, i32)], gap: i32) -> Vec<std::ops::Range<usize>> {
    let mut groups: Vec<std::ops::Range<usize>> = vec![];
    let mut end = 0;
    for (i, &(s, e)) in windows.iter().enumerate() {
        match groups.last_mut() {
            Some(g) if s <= end + gap => { g.end = i + 1; end = end.max(e) }
            _ => { groups.push(i..i + 1); end = e }
        }
    }
    groups
}

/// Kill style: (overlay tag, score bonus).
fn style(k: &Kill) -> Vec<(&'static str, f64)> {
    [(k.headshot, "HS", 0.3), (k.wallbang, "WALLBANG", 0.6), (k.thrusmoke, "SMOKE", 0.5), (k.noscope, "NOSCOPE", 0.8),
     (k.attackerblind, tr!("BLIND", "CEGO"), 0.6), (k.inair, tr!("MIDAIR", "NO AR"), 0.6)]
        .into_iter().filter(|x| x.0).map(|x| (x.1, x.2)).collect()
}

pub fn tags(k: &Kill) -> Vec<&'static str> {
    style(k).into_iter().map(|s| s.0).collect()
}

/// Multikills weigh more than the sum of their kills; a won clutch adds per enemy.
fn score(kills: &[Kill], clutch: i32) -> f64 {
    let sum: f64 = kills.iter().map(|k| 1.0 + style(k).iter().map(|s| s.1).sum::<f64>()).sum();
    sum * (1.0 + 0.5 * (kills.len() as f64 - 1.0)) + 1.5 * clutch as f64
}

/// How much a round deserves to be shown: the kills together, how fast they came, what they changed in the round, the
/// clutch, the style of each kill and what was at stake.
pub fn impact(rd: &Round) -> f64 {
    let ks = &rd.kills;
    if ks.is_empty() {
        return 0.0;
    }
    let fast = ks.windows(2).filter(|w| w[1].tick - w[0].tick <= 6 * TICKRATE).count() as f64 / (ks.len() - 1).max(1) as f64;
    let multi = [0.0, 1.0, 2.2, 4.5, 8.0, 13.0][ks.len().min(5)] * (1.0 + 0.35 * fast);
    let swing = 4.0 * ks.iter().map(|k| k.swing).sum::<f64>();
    let clutch = 1.2 * (rd.clutch as f64).powf(1.3);
    let each: f64 = ks.iter().map(|k| {
        let gear = match k.gear {
            (me, them) if them < 1500 && me > 3000 => -0.5, // against pistols
            (me, them) if me * 2 < them => 0.5,
            _ => 0.0,
        };
        let rare = if k.weapon.starts_with("knife") || k.weapon == "bayonet" || k.weapon == "taser" { 1.5 } else { 0.0 };
        style(k).iter().map(|s| s.1).sum::<f64>() + gear + rare + if k.opening { 0.5 } else { 0.0 } + if (1..=20).contains(&k.hp) { 0.5 } else { 0.0 }
    }).sum();
    (multi + swing + clutch + each).max(0.1) * if rd.won { 1.0 } else { 0.75 } * if rd.tight { 1.15 } else { 1.0 }
}

/// Rounds below this stay out of "only impact rounds": far from the best one, unless the video would get too short.
pub fn cut(info: &Info) -> f64 {
    let best = info.rounds.values().map(impact).fold(0.0, f64::max);
    let mut multi: Vec<f64> = info.rounds.values().filter(|r| r.kills.len() > 1).map(impact).collect();
    multi.sort_by(|a, b| b.total_cmp(a));
    multi.truncate(5);
    multi.last().map_or(best, |n| n.min(best * 0.35))
}

fn title(info: &Info, rd: &Round, badge: &str) -> String {
    let map = if info.maps.len() > 1 { map_name(&info.maps[(rd.num / ROUNDS) as usize]).to_uppercase() } else { String::new() };
    [map, format!("ROUND {}", rd.num % ROUNDS), badge.into()].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join("  ·  ")
}

/// A clip that starts with the player flashed is played from before the flash: CS2 draws it from the picture of that
/// moment, and shows a pink checkerboard without it.
pub fn lead(info: &Info, start: i32, slot: i32) -> i32 {
    info.blinds.iter().filter(|b| b.2 == slot && b.0 < start && b.1 >= start).map(|b| b.0 - TICKRATE / 2).min().unwrap_or(start)
}

/// Where the recording stops, after `start` and `end` are set: less than half a second after the last round ends the
/// camera leaves the player. Then a still picture.
pub fn finish(info: &Info, j: &mut Job) {
    j.stop = j.end.min(info.over.iter().find(|t| **t / TICKS == j.end / TICKS).map_or(i32::MAX, |t| t + 28));
    if j.stop < j.end {
        j.end = j.end.min(j.stop + 48);
    }
    j.switches.retain(|s| s.0 < j.stop);
    // a free camera takes some frames to get hold of the picture, and the HUD to fade
    let settle = if j.cine.is_some_and(|b| b == Big::Path || b.shot().is_some()) { 8 } else { 0 };
    j.lead = lead(info, j.start, j.slot) - settle;
}

/// Plans the clips. With a song each has the most it may show: `pipeline::plan` cuts them to it. `skip`: kill ticks the user unchecked (their moments and victim POVs are left out).
pub fn build(info: &Info, s: &Settings, skip: &HashSet<i32>) -> Plan {
    let tr = TICKRATE as f64;
    let song = !s.music.is_empty() && !s.continuous();
    let (pre, post, gap) = ((s.pre * tr) as i32, (s.post * tr) as i32, (s.join_gap * tr) as i32);
    let gap = if song { gap.min((APART * tr) as i32 - pre - post) } else { gap };
    // Clips recorded without the HUD are never reused with it. ("" = older clips, with players visible through walls.)
    let hud = take(s);
    let around = |max: (f64, f64)| ((s.pre.min(max.0) * tr) as i32, (s.post.min(max.1) * tr) as i32);
    let mut out = Plan::default();
    if s.mode == "match" {
        for rd in info.rounds.values() {
            let Some(slot) = rd.my_slot else { continue };
            let mut job = Job {
                name: format!("R{:02}_partida{hud}", rd.num % ROUNDS), kind: Kind::Match, round: rd.num, lead: 0, stop: 0, cut: (0, 0), reset: rd.reset, round_end: rd.end, start: rd.start,
                end: rd.end + 2 * TICKRATE, slot, switches: vec![], title: title(info, rd, &rd.label()), badge: rd.label(),
                kills: rd.kills.clone(), score: score(&rd.kills, rd.clutch), impact: impact(rd), slow: false, cine: None, split: false, freeze: None, before: vec![], card: None,
            };
            if let Some(death) = rd.my_death {
                match rd.fallback_slot.filter(|_| s.match_spectate_when_dead) {
                    Some(mate) => job.switches.push((goes_on(s, death), mate)),
                    None => job.end = job.end.min(goes_on(s, death)),
                }
            }
            finish(info, &mut job);
            if !job.switches.is_empty() && !s.clean_hud { job.name = job.name.replace(&hud, &format!("{MATE}{hud}")) }
            job.cut = (job.start, job.end);
            job.kills.retain(|k| k.tick <= job.end);
            out.whole.push(job);
        }
        return out;
    }

    let cut = if s.only_highlights { cut(info) } else { 0.0 };
    for rd in info.rounds.values() {
        if rd.kills.is_empty() || impact(rd) < cut {
            continue;
        }
        let mut ks: Vec<Kill> = rd.kills.iter().filter(|k| !skip.contains(&k.tick)).cloned().collect();
        ks.sort_by_key(|k| k.tick);
        let last = rd.kills.iter().map(|k| k.tick).max();
        let windows: Vec<_> = ks.iter().map(|k| (k.tick - pre, k.tick + post)).collect();
        // A won clutch is shown calmly: from 1 against N, one take without the victims' views, unless a long wait splits it.
        let mut alone = if rd.clutch > 0 && rd.alone_at > 0 { ks.partition_point(|k| k.tick < rd.alone_at) } else { ks.len() };
        // a kill just before it leaves no room for the text: it goes in the take, after the text
        while alone > 0 && alone < ks.len() && ks[alone].tick - ks[alone - 1].tick < 3 * TICKRATE { alone -= 1 }
        let calm: Vec<_> = merge(&windows[alone..], (CALM * tr) as i32).into_iter().map(|g| g.start + alone..g.end + alone).collect();
        let mut before = i32::MIN; // the end of the clip before it
        let groups = if s.continuous() {
            (!ks.is_empty()).then_some(0..ks.len()).into_iter().collect()
        } else {
            merge(&windows[..alone], gap).into_iter().chain(calm).collect::<Vec<_>>()
        };
        for g in groups {
            let opens = g.contains(&alone);
            let group = ks[g].to_vec();
            let (first, end) = (&group[0], &group[group.len() - 1]);
            let climax = Some(end.tick) == last; // this clip ends the round's multikill/clutch
            let badge = if climax { rd.label() } else { String::new() };
            let (pre, post) = if !s.continuous() && ks.len() == 1 && badge.is_empty() { around(LONE) } else { (pre, post) };
            let mut start = (first.tick - pre).max(before);
            // the text comes in when it became 1 against N, or a while before the first kill of a long wait; never on it
            let card = opens.then(|| rd.alone_at.max(ks[alone].tick - (CARD_WAIT * tr) as i32).min(ks[alone].tick - (CARD_ROOM * tr) as i32));
            if let Some(c) = card.filter(|_| !s.continuous()) {
                start = start.min(c - tr as i32).max(before).min(first.tick - (CARD_ROOM * tr) as i32 - 10);
                if let Some(j) = out.me.last_mut().filter(|j| j.round == rd.num) { j.end = j.end.min(start) } // the clip before it makes room
            }
            before = end.tick + post;
            // killed right after it: the clip ends on me, not on whoever the camera goes to next
            if let Some(d) = rd.my_death.filter(|d| !s.clean_hud && *d >= end.tick) { before = before.min(d + LEAVES) }
            let mut switches = vec![];
            if s.play_length == crate::config::PlayLength::FullRound {
                // round_end often lands on the winning shot itself. Keep the hit, kill
                // feed and reaction before changing POV. finish() caps the last demo.
                (start, before) = (rd.start, rd.end.max(end.tick + 3 * TICKRATE / 2));
                if let Some(death) = rd.my_death {
                    let switch = goes_on(s, death);
                    match rd.fallback_slot.filter(|_| switch < rd.end) {
                        Some(mate) => switches.push((switch, mate)),
                        None if !s.clean_hud && death >= end.tick => before = switch, // nobody to go to: it ends on me
                        None => {}
                    }
                }
            }
            let mut weapons: Vec<&str> = vec![];
            for k in &group {
                if !weapons.contains(&k.weapon.as_str()) { weapons.push(&k.weapon) }
            }
            let victims = group.iter().map(|k| k.victim.as_str()).collect::<Vec<_>>().join("+");
            let earlier: Vec<_> = rd.kills.iter().filter(|k| k.tick < first.tick).map(|k| (k.tick, k.victim_slot)).collect();
            let fed = if s.feed && !earlier.is_empty() { FED } else { "" };
            let went = if switches.is_empty() || s.clean_hud { "" } else { MATE };
            out.me.push(Job {
                before: earlier, name: safe(&format!("R{:02}_{}_{victims}", rd.num % ROUNDS, weapons.join("-"))) + fed + went + &hud,
                kind: Kind::Me, round: rd.num, lead: 0, stop: 0, cut: (0, 0), reset: rd.reset, round_end: rd.end, start, end: before, slot: first.my_slot,
                switches, title: title(info, rd, &badge), badge,
                slow: climax && (rd.kills.len() > 3 || rd.clutch > 0), cine: None, split: false, freeze: None, card: card.map(|c| (c, rd.clutch)),
                score: score(&group, if climax { rd.clutch } else { 0 }), impact: impact(rd), kills: group.clone(),
            });
        }
        let requested = s.chosen.get(&rd.num) == Some(&Some(Big::Death));
        if requested || (s.include_victims && !rd.label().is_empty() && !(rd.clutch > 0 && rd.alone_at > 0)) {
            let (pre, post) = around(if song { VICTIM_SONG } else { VICTIM });
            for k in ks {
                out.victim.push(Job {
                    name: safe(&format!("R{:02}_{}_{}", rd.num % ROUNDS, k.weapon, k.victim)) + &hud,
                    kind: Kind::Victim, round: rd.num, lead: 0, stop: 0, cut: (0, 0), reset: rd.reset, round_end: rd.end, start: (k.tick - pre).max(rd.reset), end: k.tick + post, slot: k.victim_slot,
                    switches: vec![], title: String::new(), badge: String::new(),
                    score: score(std::slice::from_ref(&k), 0), impact: impact(rd), slow: false, cine: None, split: false, freeze: None, before: vec![], card: None, kills: vec![k],
                });
            }
        }
    }
    if s.order == "best_last" {
        out.me.sort_by(|a, b| a.impact.total_cmp(&b.impact)); // stable: the clips of a round stay in order
    }
    for j in out.me.iter_mut().chain(&mut out.victim) {
        finish(info, j);
        j.cut = (j.start, j.end);
    }
    out
}

/// The match with only the kills shown in `jobs`.
pub fn shown(info: &Info, jobs: &[&Job]) -> Info {
    let ticks: HashSet<i32> = jobs.iter().filter(|j| j.kind != Kind::Victim).flat_map(|j| &j.kills).map(|k| k.tick).collect();
    let mut out = info.clone();
    out.kills.retain(|k| ticks.contains(&k.tick));
    for r in out.rounds.values_mut() {
        if r.kills.iter().max_by_key(|k| k.tick).is_none_or(|k| !ticks.contains(&k.tick)) {
            r.clutch = 0; // the kill that won it is not in the video
        }
        r.kills.retain(|k| ticks.contains(&k.tick));
    }
    out
}

/// [("ACE", 1), ("3K", 2)], clutches won.
pub fn multis(info: &Info) -> (Vec<(&'static str, usize)>, usize) {
    let m = ["ACE", "4K", "3K"].into_iter()
        .map(|t| (t, info.rounds.values().filter(|r| r.multi() == t).count())).filter(|x| x.1 > 0).collect();
    (m, info.rounds.values().filter(|r| r.clutch > 0).count())
}

pub fn hs_percent(info: &Info) -> usize {
    let hs = info.kills.iter().filter(|k| k.headshot).count() as f64;
    (100.0 * hs / info.kills.len().max(1) as f64).round_ties_even() as usize
}

/// One-line match summary for the intro card.
pub fn stats(info: &Info) -> String {
    if info.kills.is_empty() {
        return String::new();
    }
    let (multi, clutches) = multis(info);
    let mut parts = vec![format!("{} KILLS", info.kills.len()), format!("{}% HS", hs_percent(info))];
    parts.extend(multi.iter().map(|(t, n)| format!("{n}× {t}")));
    if clutches > 0 {
        parts.push(format!("{clutches} CLUTCH{}", if clutches > 1 { "ES" } else { "" }));
    }
    parts.join("  ·  ")
}

/// Step-by-step script for manual recording with OBS + a .bat that joins the clips.
pub fn export_script(jobs: &[Job], demo: &Path, folder: &Path, ffmpeg: &Path) -> Res<PathBuf> {
    std::fs::create_dir_all(folder).map_err(err)?;
    let mut txt = t!(
        "SCRIPT FOR MANUAL RECORDING (OBS)\n\n\
         1. Open CS2 with the launch option -insecure and run in the console: playdemo \"{}\"\n\
         2. For each clip below: paste the commands in the console (~), start recording in OBS,\n   \
         run 'demo_resume', stop OBS after the length given and save it as <name>.mp4 in this folder.\n\
         3. Run juntar.bat to make highlights.mp4.\n\n",
        "ROTEIRO DE GRAVAÇÃO MANUAL (OBS)\n\n\
         1. Abra o CS2 com a opção de inicialização -insecure e rode no console: playdemo \"{}\"\n\
         2. Para cada clipe abaixo: cole os comandos no console (~), comece a gravar no OBS,\n   \
         rode 'demo_resume', pare o OBS após a duração indicada e salve como <nome>.mp4 nesta pasta.\n\
         3. Rode juntar.bat para gerar highlights.mp4.\n\n", demo.display());
    for j in jobs {
        txt += &t!("[{}]  length {:.1}s\n    demo_pause; demo_gototick {}; spec_player {}\n", "[{}]  duração {:.1}s\n    demo_pause; demo_gototick {}; spec_player {}\n", j.name, j.seconds(), j.start, j.slot + 1);
        for (t, sl) in &j.switches {
            txt += &t!("    at +{:.1}s: spec_player {}\n", "    em +{:.1}s: spec_player {}\n", (t - j.start) as f64 / TICKRATE as f64, sl + 1);
        }
        txt.push('\n');
    }
    let list: String = jobs.iter().map(|j| format!("file '{}.mp4'\n", j.name)).collect();
    let bat = format!("@echo off\r\nchcp 65001 >nul\r\ncd /d \"%~dp0\"\r\n\"{}\" -f concat -safe 0 -i lista.txt -c copy highlights.mp4\r\npause\r\n", ffmpeg.display());
    for (name, body) in [("roteiro.txt", txt), ("lista.txt", list), ("juntar.bat", bat)] {
        std::fs::write(folder.join(name), body).map_err(err)?;
    }
    Ok(folder.join("roteiro.txt"))
}

#[cfg(test)]
pub mod tests {
    use super::*;

    fn kill(tick: i32, round: i32, victim: &str) -> Kill {
        Kill { tick, round, victim: victim.into(), victim_slot: 5, my_slot: 1, weapon: "ak47".into(), ..Default::default() }
    }

    /// Round 1: 3K (two kills 1 s apart, a third 12 s later) won as a 1v2 clutch. Round 2: one kill.
    pub fn synthetic() -> Info {
        let r1 = vec![Kill { headshot: true, ..kill(640, 1, "a") }, kill(704, 1, "b"), Kill { wallbang: true, ..kill(704 + 12 * 64, 1, "c") }];
        let r2 = vec![Kill { weapon: "m4a1_silencer".into(), ..kill(5000, 2, "d") }];
        let kills = [r1.clone(), r2.clone()].concat();
        let rd = |num, start, end, clutch, kills| (num, Round { num, start, end, clutch, kills, my_slot: Some(1), ..Default::default() });
        Info { maps: vec!["de_mirage".into()], me_name: "Eu".into(), kills, rounds: [rd(1, 0, 3000, 2, r1), rd(2, 4000, 8000, 0, r2)].into(), ..Default::default() }
    }

    fn names(v: &[Job]) -> Vec<String> { v.iter().map(|j| j.name.clone()).collect() }

    /// From 1 against 2 the clutch is one calm take with its text, and no victim's view cuts into it.
    #[test]
    fn a_clutch_is_one_take_with_its_text() {
        let mut info = synthetic();
        info.rounds.get_mut(&1).unwrap().alone_at = 1000;
        let plan = build(&info, &Settings { include_victims: true, ..Settings::default() }, &HashSet::new());
        let r1: Vec<&Job> = plan.me.iter().filter(|j| j.round == 1).collect();
        let last = r1.last().unwrap();
        assert_eq!((last.kills.len(), last.card), (1, Some((1088, 2))), "the text a while before the kill, not 1 s after it became 1v2");
        assert!(last.start <= 1088 - 64 && r1[0].card.is_none());
        assert!(plan.victim.iter().all(|j| j.round != 1));
        assert_eq!(last.local().card, last.card);
        // Alone right after a kill, or just before the next one: the text still comes, before the take's first kill.
        for (at, kills) in [(1400, 1), (650, 3)] {
            info.rounds.get_mut(&1).unwrap().alone_at = at;
            let me = build(&info, &Settings::default(), &HashSet::new()).me;
            let j = me.iter().find(|j| j.card.is_some()).unwrap();
            let room = j.kills[0].tick - j.card.unwrap().0;
            assert!(j.start < j.card.unwrap().0 && room as f64 >= CARD_ROOM * 64.0 - 1.0, "{at}: {room}");
            assert_eq!(j.kills.len(), kills, "{at}");
        }
    }

    #[test]
    fn grouping_titles_and_order() {
        let (info, none) = (synthetic(), HashSet::new());
        let s = Settings::default();
        let me = build(&info, &s, &none).me;
        assert_eq!(me.iter().map(|j| j.kills.len()).collect::<Vec<_>>(), [2, 1, 1]); // third kill > pre+post+gap away
        assert_eq!((me[0].title.as_str(), me[1].title.as_str()), ("ROUND 1", "ROUND 1  ·  3K · CLUTCH 1v2"));
        assert_eq!(names(&me), ["R01_ak47_a+b_limpo4_1440x1080b", "R01_ak47_c_feed_limpo4_1440x1080b", "R02_m4a1_silencer_d_limpo4_1440x1080b"]);
        assert_eq!(me.iter().map(Job::seconds).collect::<Vec<_>>(), [7.0, 6.0, 4.0]); // the lone kill is shorter
        assert_eq!(me.iter().map(|j| j.slow).collect::<Vec<_>>(), [false, true, false]); // only the clutch's last kill
        assert!(me[1].score > me[0].score && me[0].score > me[2].score);
        let joined = build(&info, &Settings { join_gap: 7.0, ..s.clone() }, &none).me;
        assert_eq!(joined.iter().map(|j| j.kills.len()).collect::<Vec<_>>(), [3, 1]);
        let best = build(&info, &Settings { order: "best_last".into(), ..s.clone() }, &none).me;
        assert!(best[2].badge.starts_with("3K") && best[0].round == 2);
        // Turning the HUD on must re-record, never reuse a clip recorded without it.
        for mode in ["kills", "match"] {
            let p = |clean_hud| build(&info, &Settings { mode: mode.into(), clean_hud, ..s.clone() }, &none).all().map(|j| j.name.clone()).collect::<Vec<_>>();
            assert!(p(false).iter().all(|n| n.ends_with("_hud4_1440x1080b")) && p(true).iter().all(|n| n.ends_with("_limpo4_1440x1080b")));
        }
    }

    #[test]
    fn skip_and_filters() {
        let info = synthetic();
        let p = build(&info, &Settings::default(), &HashSet::from([640, 704]));
        assert_eq!(names(&p.victim), ["R01_ak47_c_limpo4_1440x1080b"]); // not the unchecked moment, nor the round with a lone kill
        assert_eq!(p.victim[0].seconds(), 2.0 + VICTIM_TAIL);
        assert_eq!(p.me.len(), 2);
        // killed 0.6 s after my last kill: with the whole HUD the camera would go to a teammate
        let mut dead = info.clone();
        let last = dead.rounds[&1].kills.iter().map(|k| k.tick).max().unwrap();
        dead.rounds.get_mut(&1).unwrap().my_death = Some(last + 40);
        let end = |clean_hud| build(&dead, &Settings { clean_hud, ..Default::default() }, &HashSet::new()).me.iter().filter(|j| j.round == 1).map(|j| j.end).max().unwrap();
        assert_eq!((end(false), end(true)), (last + 40 + LEAVES, last + 128));
        let only = Settings { only_highlights: true, include_victims: false, ..Default::default() };
        let p = build(&info, &only, &HashSet::new());
        assert!(p.me.iter().all(|j| j.round == 1) && p.victim.is_empty());
        // The end-of-match screen cuts the clips it would cover.
        let p = build(&Info { over: vec![5002], ..info }, &Settings::default(), &HashSet::new());
        assert!((p.me[2].stop, p.me[2].end) == (5030, 5078) && p.me[1].stop == p.me[1].end && p.me[1].end < 5002);
        let p = build(&Info { blinds: vec![(300, 500, 1), (300, 500, 7), (100, 200, 1)], ..synthetic() }, &Settings::default(), &HashSet::new());
        assert_eq!((p.me[0].start, p.me[0].lead, p.me[2].lead), (384, 268, p.me[2].start)); // flashed when it starts
    }

    #[test]
    fn several_matches_as_one() {
        let other = Info { maps: vec!["de_nuke".into()], over: vec![5002], ..synthetic() };
        let (one, two) = (synthetic(), crate::demo::join(vec![synthetic(), other.clone()]));
        let (s, none) = (Settings::default(), HashSet::new());
        let (alone, all) = (build(&one, &s, &none), build(&two, &s, &none));
        assert_eq!((all.me.len(), all.victim.len()), (2 * alone.me.len(), 2 * alone.victim.len()));
        // The clips of each match are the ones it would have alone: names, ticks and the end-of-match cut.
        let last = all.me[5].local();
        let same = build(&other, &s, &none).me[2].clone();
        assert_eq!((all.me[5].of(), last.name, last.start, last.stop, last.end, last.lead), (1, same.name, same.start, same.stop, same.end, same.lead));
        assert_eq!(last.kills[0].tick, same.kills[0].tick); // the camera of the opening reads them in its own demo
        assert_eq!((all.me[2].stop, all.me[2].end), (alone.me[2].stop, alone.me[2].end));
        assert_eq!(all.me[4].title, "NUKE  ·  ROUND 1  ·  3K · CLUTCH 1v2");
        assert_eq!((place(&one), place(&two), stats(&two)), ("Mirage".into(), "2 Matches".into(), "8 KILLS  ·  25% HS  ·  2× 3K  ·  2 CLUTCHES".into()));
        let nuke: Vec<&Job> = all.me.iter().filter(|j| j.of() == 1).collect();
        assert_eq!(place(&shown(&two, &nuke)), "Nuke"); // a Short with plays of one match only
        assert_eq!(build(&two, &s, &all.me[3].kills.iter().map(|k| k.tick).collect()).me.len(), 5); // unchecked in one match only
    }

    #[test]
    fn impact_is_of_the_round() {
        let rd = |n: i32, gap: i32| Round { won: true, kills: (0..n).map(|i| Kill { swing: 0.1, ..kill(i * gap, 1, "x") }).collect(), ..Default::default() };
        let (two, three) = (rd(2, 64), rd(3, 64));
        assert!(impact(&three) > impact(&two) && impact(&three) > impact(&rd(3, 64 * 30)));
        assert!(impact(&rd(3, 64 * 30)) > impact(&two)); // a 3K in pieces still beats two quick kills
        assert!(impact(&Round { clutch: 2, ..two.clone() }) > impact(&two) && impact(&Round { won: false, ..two.clone() }) < impact(&two));
        let info = Info { rounds: (1..=8).map(|n| (n, rd(if n == 1 { 5 } else { 2 }, 64))).collect(), ..Default::default() };
        assert!((cut(&info) - impact(&two)).abs() < 1e-9); // never fewer than five rounds with more than one kill
    }

    #[test]
    fn texts() {
        assert_eq!((weapon_name("m4a1_silencer"), weapon_name("knife_karambit"), weapon_name("new_gun")), ("M4A1-S".into(), "Knife".into(), "NEW GUN".into()));
        assert_eq!(map_name("de_mirage"), "Mirage");
        let info = synthetic();
        assert_eq!(stats(&info), "4 KILLS  ·  25% HS  ·  1× 3K  ·  1 CLUTCH");
        let p = build(&info, &Settings::default(), &HashSet::from([704 + 12 * 64]));
        assert_eq!(stats(&shown(&info, &p.all().collect::<Vec<_>>())), "3 KILLS  ·  33% HS"); // the clutch kill was left out
    }
}

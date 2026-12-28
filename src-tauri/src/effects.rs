//! The big effects: which rounds get one, and which kind. One for each round at most, with a round free between two of
//! them, never the same kind twice in a row, and not as in the last videos. Chosen by the app (`fill`), they go in most rounds.
use crate::cams::Shot;
use crate::cine;
use crate::config::{app_dir, err, write_atomic, Res, Settings};
use crate::demo::TICKRATE;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Big {
    Death,  // the victims' views after the round
    Path,   // a camera flies from the victim into my eyes before it
    Freeze, // the picture stops at its last kill, with "ACE" over it
    // Other cameras into my eyes before the round's first kill (`cams`).
    Dive,
    Travel,
    Dolly,
    Xray,
    // A kill again, slowed down, right after the round: from a free camera (`cams`) or as seen by who died.
    Orbit,
    Bullet,
    Angle,
    Enemy,
    Split, // the last kill on half of the screen, and as its victim sees it on the other
}

/// In the order of the settings page, which settles the ties.
pub const ALL: [Big; 12] = [Big::Death, Big::Path, Big::Freeze, Big::Dive, Big::Travel, Big::Dolly, Big::Xray, Big::Orbit, Big::Bullet, Big::Angle, Big::Enemy, Big::Split];
/// The cameras that end in my eyes; the first one is the usual.
pub const OPENERS: [Big; 5] = [Big::Path, Big::Dive, Big::Travel, Big::Dolly, Big::Xray];

impl Big {
    pub fn shot(self) -> Option<Shot> {
        Some(match self {
            Big::Dive => Shot::Dive, Big::Travel => Shot::Travel, Big::Dolly => Shot::Dolly, Big::Xray => Shot::Xray,
            Big::Orbit => Shot::Orbit, Big::Bullet => Shot::Bullet, Big::Angle => Shot::Angle,
            Big::Death | Big::Path | Big::Freeze | Big::Enemy | Big::Split => return None,
        })
    }

    pub fn opens(self) -> bool {
        self == Big::Path || self.shot().is_some_and(Shot::opens)
    }

    /// Ticks: of an opener, how long before the kill it starts and arrives; of a kill shown again, before and after it.
    pub fn span(self) -> (i32, i32) {
        match self.shot() {
            Some(shot) => shot.span(),
            None if self == Big::Path => (cine::LEAD, cine::ARRIVE),
            None => (TICKRATE, 14), // 16 ticks after dying a player may already be watching a teammate
        }
    }

    /// The latest start of an opener, for the music to choose from: ticks before the kill.
    pub fn latest(self) -> i32 {
        let (start, arrive) = self.span();
        (start - 54).max(arrive + 32).min(start)
    }

    /// How many times slower a kill shown again is: it lasts 2 to 3 s, whatever its span.
    pub fn rate(self) -> u32 {
        let (before, after) = self.span();
        let seconds = if self == Big::Orbit { 3.0 } else { 2.4 };
        (seconds * TICKRATE as f64 / (before + after) as f64).round().clamp(2.0, 8.0) as u32
    }

    /// End of the name of its clips, so that one is never taken for another.
    pub fn tag(self) -> String {
        match self {
            // a number goes up when the flight changes, for the clips of the old one not to be used again
            Big::Path => "cena2".into(),
            Big::Travel => "travel2".into(),
            Big::Xray => "xray4".into(),
            _ => format!("{self:?}").to_lowercase(),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Big::Death => tr!("victims' views", "visão das vítimas"),
            Big::Path => tr!("camera path", "caminho de câmera"),
            Big::Freeze => tr!("freeze frame", "imagem congelada"),
            Big::Dive => tr!("dive from above", "mergulho do alto"),
            Big::Travel => tr!("tracking shot", "travelling lateral"),
            Big::Dolly => tr!("dolly zoom", "dolly zoom"),
            Big::Xray => tr!("behind the wall", "atrás da parede"),
            Big::Orbit => tr!("orbit", "órbita"),
            Big::Bullet => tr!("bullet camera", "câmera da bala"),
            Big::Angle => tr!("another angle", "outro ângulo"),
            Big::Enemy => tr!("replay by the enemy", "replay do inimigo"),
            Big::Split => tr!("split screen", "tela dividida"),
        }
    }
}

/// The effects of a video: (kind, place of the round in the video).
pub type Used = Vec<(Big, usize)>;

/// How many of each the person asked for; all of them when the app chooses.
pub fn wanted(s: &Settings) -> [(Big, usize); 12] {
    if s.auto_effects { return ALL.map(|b| (b, 10)) }
    ALL.map(|b| (b, match b {
        Big::Death => if s.include_victims { s.death_screens } else { 0 },
        Big::Path => s.camera_paths,
        Big::Freeze => s.freezes,
        Big::Dive => s.dives,
        Big::Travel => s.travels,
        Big::Dolly => s.dollies,
        Big::Xray => s.xrays,
        Big::Orbit => s.orbits,
        Big::Bullet => s.bullets,
        Big::Angle => s.angles,
        Big::Enemy => s.enemy_replays,
        Big::Split => s.splits,
    }.min(10)))
}

/// The kinds in the order they come: always the one with most left, but the last used. `first`: which wins a tie.
fn sequence(counts: &[(Big, usize)], first: &[Big]) -> Vec<Big> {
    let mut left = counts.to_vec();
    left.sort_by_key(|c| first.iter().position(|f| *f == c.0));
    let mut out: Vec<Big> = vec![];
    while let Some(i) = (0..left.len()).filter(|i| left[*i].1 > 0 && (left.len() == 1 || out.last() != Some(&left[*i].0))).min_by_key(|i| (std::cmp::Reverse(left[*i].1), *i)) {
        left[i].1 -= 1;
        out.push(left[i].0);
    }
    out
}

/// The rounds for `kinds`, as evenly spread as the ones each round takes (`can`) allow, with a free round between two.
fn place(kinds: &[Big], can: &[Vec<Big>], shift: i32) -> Option<(usize, Vec<usize>)> {
    let last = can.len() as i32 - 1;
    // ways[p]: the cost of the best places so far, the last of them at p; back[i][p]: where the one before it is
    let (mut ways, mut back): (Vec<Option<usize>>, Vec<Vec<usize>>) = (vec![], vec![]);
    for (i, kind) in kinds.iter().enumerate() {
        let ideal = if kinds.len() < 2 { 0 } else { (i as f64 * last as f64 / (kinds.len() - 1) as f64).round() as i32 };
        let ideal = (ideal + shift).clamp(0, last);
        let (mut best, mut from): (Option<(usize, usize)>, _) = (None, vec![0; can.len()]);
        ways = (0..can.len()).map(|p| {
            if let Some(cost) = p.checked_sub(2).and_then(|b| *ways.get(b)?) {
                if best.is_none_or(|b| cost < b.0) { best = Some((cost, p - 2)) }
            }
            if !can[p].contains(kind) { return None }
            let (cost, before) = if i == 0 { (0, 0) } else { best? };
            from[p] = before;
            Some(cost + ideal.abs_diff(p as i32) as usize)
        }).collect();
        back.push(from);
    }
    let (cost, mut p) = ways.iter().enumerate().filter_map(|(p, w)| Some(((*w)?, p))).min()?;
    let mut at: Vec<usize> = back.iter().rev().map(|from| { let at = p; p = from[p]; at }).collect();
    at.reverse();
    Some((cost, at))
}

/// How much a choice looks like the last videos, the newest one weighing most.
fn likeness(now: &Used, past: &[Used]) -> usize {
    past.iter().enumerate().map(|(i, old)| {
        let same = now.iter().zip(old).filter(|(a, b)| a.0 == b.0).count();
        let first = now.first().map(|b| b.0) == old.first().map(|b| b.0);
        let order = now.len() == old.len() && same == now.len();
        (i + 1) * (same + 2 * first as usize + 2 * order as usize + (now == old) as usize)
    }).sum()
}

/// The ways to have `counts` in the video, with their costs: one for each of `orders` and `shifts` that fits.
fn ways<'a>(counts: Vec<(Big, usize)>, orders: &'a [Vec<Big>], can: &'a [Vec<Big>], shifts: &'a [i32]) -> impl Iterator<Item = (usize, Used)> + 'a {
    orders.iter().flat_map(move |o| {
        let kinds = sequence(&counts, o);
        shifts.iter().filter_map(move |s| place(&kinds, can, *s).map(|(cost, at)| (cost, kinds.iter().copied().zip(at).collect())))
    })
}

/// Chooses the effects of a video. `can`: what each round takes, in the order of the video. `past`: of the last videos,
/// oldest first. When what was asked for does not fit, there are fewer: a kind has at most one more than the others together.
pub fn pick(wanted: &[(Big, usize)], can: &[Vec<Big>], past: &[Used]) -> Used {
    let suits = |b: Big| can.iter().enumerate().filter(move |c| c.1.contains(&b)).map(|c| c.0);
    let kinds: Vec<(Big, usize)> = wanted.iter().map(|&(b, n)| (b, n.min(suits(b).count()))).filter(|k| k.1 > 0).collect();
    let mut orders: Vec<Vec<Big>> = kinds.iter().flat_map(|a| {
        let rest: Vec<Big> = kinds.iter().map(|k| k.0).filter(|k| *k != a.0).collect();
        [rest.clone(), rest.into_iter().rev().collect()].map(|r| [vec![a.0], r].concat())
    }).collect();
    // and as the rounds that take each kind come, for the kinds that few rounds take
    let mut early: Vec<Big> = kinds.iter().map(|k| k.0).collect();
    early.sort_by_key(|b| suits(*b).sum::<usize>() * 100 / suits(*b).count());
    orders.push(early);
    let of = |counts: &[usize]| -> Vec<(Big, usize)> { kinds.iter().zip(counts).map(|(k, n)| (k.0, *n)).filter(|k| k.1 > 0).collect() };
    let fits = |counts: &[usize]| {
        let total: usize = counts.iter().sum();
        2 * total <= can.len() + 1 && counts.iter().all(|n| *n == total || 2 * n <= total + 1) && ways(of(counts), &orders, can, &[0]).next().is_some()
    };
    // One of each kind first, in the order of the page; then more of each while they fit, where the first kind is the one that loses.
    let mut counts = vec![0; kinds.len()];
    let mut add = |i: usize| {
        counts[i] += 1;
        let ok = counts[i] <= kinds[i].1 && fits(&counts);
        if !ok { counts[i] -= 1 }
        ok
    };
    for i in 0..kinds.len() { add(i); }
    while (0..kinds.len()).rev().fold(false, |more, i| add(i) || more) {}
    if counts.iter().all(|n| *n == 0) { return vec![] }
    let shifts: &[i32] = if past.is_empty() { &[0] } else { &[0, 1, -1] };
    ways(of(&counts), &orders, can, shifts).min_by_key(|w| (past.contains(&w.1), likeness(&w.1, past), w.0)).map(|w| w.1).unwrap_or_default()
}

/// How many of `n` rounds get an effect when the app chooses: four of each five.
pub fn covered(n: usize) -> usize { n - n / 5 }

/// The effects when the app chooses: in `covered` rounds, so always in the ones of most `weight` (3 or more: never left
/// out). As many kinds as there can be, none twice in a row, the cameras before the freeze frame. `fixed`: the ones the
/// person chose, in rounds that take nothing else.
pub fn fill(can: &[Vec<Big>], weight: &[usize], past: &[Used], fixed: &Used) -> Used {
    let chosen = |i: &usize| fixed.iter().any(|f| f.1 == *i);
    let mut bare: Vec<usize> = (0..can.len()).filter(|i| can[*i].is_empty() && !chosen(i)).collect();
    let mut light: Vec<usize> = (0..can.len()).filter(|i| !can[*i].is_empty() && weight[*i] < 3).collect();
    light.sort_by_key(|i| weight[*i]);
    for together in [false, true] { // the ones left without are apart, if they can be
        for i in &light {
            if bare.len() < can.len() - covered(can.len()) && !bare.contains(i) && (together || !bare.iter().any(|b| b.abs_diff(*i) == 1)) { bare.push(*i) }
        }
    }
    let mut order: Vec<usize> = (0..can.len()).filter(|i| !bare.contains(i) && !chosen(i)).collect();
    order.sort_by_key(|i| (can[*i].len(), std::cmp::Reverse(weight[*i]))); // who has less to choose from chooses first
    let mut out = fixed.clone();
    let sure = order.len();
    bare.retain(|i| !can[*i].is_empty());
    for (i, at) in order.into_iter().chain(bare).enumerate() { // one left without comes in for one that got none
        if i >= sure && out.len() >= covered(can.len()) { break }
        let cost = |b: Big| {
            let times = |u: &Used| u.iter().filter(|x| x.0 == b).count();
            let again = past.iter().filter(|u| u.contains(&(b, at))).count();
            3 * times(&out) + past.last().map_or(0, times) + 2 * again + if b == Big::Freeze { 2 } else { 0 }
        };
        let beside = |b: Big| out.iter().any(|x| x.0 == b && x.1.abs_diff(at) == 1);
        let best = can[at].iter().copied().filter(|b| !beside(*b)).min_by_key(|b| cost(*b));
        out.extend(best.map(|b| (b, at)));
    }
    out.sort_by_key(|x| x.1);
    // The cheapest combination can still be identical to a recent video.
    if past.contains(&out) {
        for i in 0..out.len() {
            let (old, at) = out[i];
            if chosen(&at) { continue }
            for &b in &can[at] {
                if out.iter().any(|x| x.0 == b && x.1.abs_diff(at) == 1) { continue }
                out[i].0 = b;
                if !past.contains(&out) { return out }
            }
            out[i].0 = old;
        }
    }
    out
}

/// What went into the last videos, for the next one to be different.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct History {
    pub made: u32, // videos and Shorts so far: the small effects change with it
    pub titles: u32, // "1x3" so far: their styles take turns
    pub videos: Vec<Used>,
    pub shorts: Vec<Used>,
}

const FILE: &str = "efeitos_usados.json";

impl History {
    pub fn load() -> Self {
        Self::recent(3)
    }

    fn recent(limit: usize) -> Self {
        let mut h: Self = std::fs::read_to_string(app_dir().join(FILE)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        for list in [&mut h.videos, &mut h.shorts] { list.drain(..list.len().saturating_sub(limit)); }
        h
    }

    /// `titles`: how many "1x3" the video has.
    pub fn add(short: bool, used: &Used, titles: u32) -> Res<()> {
        let mut h = Self::recent(10);
        h.made = h.made.wrapping_add(1);
        h.titles = h.titles.wrapping_add(titles);
        let list = if short { &mut h.shorts } else { &mut h.videos };
        list.push(used.clone());
        list.drain(..list.len().saturating_sub(10));
        write_atomic(&app_dir().join(FILE), &serde_json::to_string(&h).map_err(err)?)
    }
}

/// "2 victims' views and 1 camera path went in…", when what was asked for did not fit.
pub fn notice(wanted: &[(Big, usize)], got: &Used, rounds: usize) -> Option<String> {
    let count = |b: Big| got.iter().filter(|g| g.0 == b).count();
    if rounds == 0 || got.len() >= covered(rounds) || wanted.iter().all(|w| count(w.0) >= w.1) {
        return None;
    }
    let all: Vec<String> = wanted.iter().filter(|w| w.1 > 0 && count(w.0) > 0).map(|w| match (w.0, count(w.0)) {
        (Big::Death, 1) => tr!("1 round with victims' views", "1 round com visão das vítimas").into(),
        (Big::Death, n) => t!("{n} rounds with victims' views", "{n} rounds com visão das vítimas"),
        (Big::Path, 1) => tr!("1 camera path", "1 caminho de câmera").into(),
        (Big::Path, n) => t!("{n} camera paths", "{n} caminhos de câmera"),
        (Big::Freeze, 1) => tr!("1 freeze frame", "1 imagem congelada").into(),
        (Big::Freeze, n) => t!("{n} freeze frames", "{n} imagens congeladas"),
        (b, n) => format!("{n}× {}", b.name()),
    }).collect();
    let out: Vec<&str> = wanted.iter().filter(|w| w.1 > 0 && count(w.0) == 0).map(|w| w.0.name()).collect();
    let mut text = if all.is_empty() { String::new() } else { t!("What fits in these rounds: {}.", "O que cabe nestes rounds: {}.", all.join(", ")) };
    if !out.is_empty() {
        if !text.is_empty() { text.push(' ') }
        text += &t!("Left out, with no round for it: {}.", "De fora, sem round que sirva: {}.", out.join(", "));
    }
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use Big::*;

    fn all(n: usize) -> Vec<Vec<Big>> { vec![vec![Death, Path, Freeze]; n] }
    fn count(u: &Used, b: Big) -> usize { u.iter().filter(|x| x.0 == b).count() }

    #[test]
    fn spreads_and_alternates() {
        let two = [(Death, 2), (Path, 2)];
        assert_eq!(pick(&two, &all(9), &[]), [(Death, 0), (Path, 3), (Death, 5), (Path, 8)]);
        assert_eq!(pick(&two, &all(3), &[]), [(Death, 0), (Path, 2)]);
        assert_eq!(pick(&two, &all(1), &[]), [(Death, 0)]);
        assert_eq!(pick(&two, &[], &[]), []);
        assert_eq!(pick(&[(Death, 0), (Path, 0)], &all(9), &[]), []);
        assert_eq!(pick(&[(Death, 0), (Path, 3)], &all(9), &[]), [(Path, 0), (Path, 4), (Path, 8)]);
        let more = pick(&[(Death, 3), (Path, 1)], &all(9), &[]);
        assert_eq!(more.iter().map(|m| m.0).collect::<Vec<_>>(), [Death, Path, Death]);
        // the tie takes from the victims' views
        assert_eq!(pick(&two, &all(5), &[]).iter().map(|m| m.0).collect::<Vec<_>>(), [Path, Death, Path]);
    }

    #[test]
    fn never_breaks_its_rules() {
        for n in 0..14 {
            for ask in [[2, 2, 0], [3, 1, 0], [2, 2, 2], [10, 10, 10], [0, 5, 1], [1, 4, 0]] {
                // some rounds take only one kind, or none
                let can: Vec<Vec<Big>> = (0..n).map(|i| match i % 4 { 0 => vec![Path], 1 => vec![Death, Path, Freeze], 2 => vec![], _ => vec![Death, Freeze] }).collect();
                let ask: Vec<(Big, usize)> = [Death, Path, Freeze].into_iter().zip(ask).collect();
                let got = pick(&ask, &can, &[vec![(Path, 0)]]);
                assert!(got.iter().all(|(b, at)| can[*at].contains(b)));
                assert!(got.windows(2).all(|w| w[1].1 >= w[0].1 + 2 && (w[0].0 != w[1].0 || count(&got, w[0].0) == got.len())), "{got:?}");
                assert!(ask.iter().all(|(b, n)| count(&got, *b) <= *n));
            }
        }
        // a kind that no round takes does not hold back the other
        assert_eq!(pick(&[(Death, 2), (Path, 2)], &vec![vec![Path]; 5], &[]), [(Path, 0), (Path, 4)]);
    }

    #[test]
    fn the_app_covers_most_rounds() {
        // singles take little, the others more; one round takes nothing
        let weight = [1, 3, 2, 4, 2, 1, 5, 2, 3, 2];
        let can: Vec<Vec<Big>> = weight.iter().enumerate().map(|(i, w)| match w { _ if i == 4 => vec![], 1 => vec![Path, Angle], 2 => vec![Death, Freeze, Path, Angle], _ => ALL.to_vec() }).collect();
        let got = fill(&can, &weight, &[], &vec![]);
        assert_eq!(got.len(), 8);
        assert!((0..10).filter(|i| weight[*i] > 2).all(|i| got.iter().any(|x| x.1 == i)));
        assert!(got.iter().all(|(b, at)| can[*at].contains(b)) && got.windows(2).all(|w| w[1].1 != w[0].1 + 1 || w[0].0 != w[1].0));
        assert!(ALL.iter().filter(|b| count(&got, **b) > 0).count() >= 6, "{got:?}");
        assert_ne!(fill(&can, &weight, &[got.clone()], &vec![]), got); // the next video differs
        assert!(fill(&[], &[], &[], &vec![]).is_empty() && fill(&[vec![Path]], &[1], &[], &vec![]).len() == 1);
    }

    #[test]
    fn avoid_all_three_recent_recipes_unless_manually_chosen() {
        let past = [vec![(Path, 0)], vec![(Death, 0)], vec![(Orbit, 0)]];
        let can = [vec![Path, Death, Orbit, Freeze]];
        assert_eq!(fill(&can, &[4], &past, &vec![]), [(Freeze, 0)]);
        assert_eq!(fill(&can, &[4], &past, &past[0]), past[0]);
    }

    #[test]
    fn three_videos_of_a_match_differ() {
        for ask in [[(Death, 2), (Path, 2)], [(Death, 0), (Path, 2)]] {
            let mut past: Vec<Used> = vec![];
            for _ in 0..3 {
                let next = pick(&ask, &all(9), &past);
                assert_eq!(next.len(), pick(&ask, &all(9), &[]).len());
                if let Some(old) = past.last() {
                    assert_ne!(old, &next);
                    assert!(ask[0].1 == 0 || old[0].0 != next[0].0);
                }
                past.push(next);
            }
        }
    }

    #[test]
    fn says_what_did_not_fit() {
        let two = [(Death, 2), (Path, 2), (Freeze, 0)];
        assert!(notice(&two, &pick(&two, &all(9), &[]), 9).is_none());
        let text = notice(&two, &pick(&two, &all(3), &[]), 3).unwrap();
        assert!(text.contains('1') && !text.contains("freeze"), "{text}");
    }

    #[test]
    fn many_kinds_stay_fast_and_within_the_rules() {
        let ask = ALL.map(|b| (b, 10));
        let every = vec![ALL.to_vec(); 30];
        // each kind in a few rounds only, and rounds that take nothing
        let few: Vec<Vec<Big>> = (0..30).map(|i| ALL.iter().enumerate().filter(|(k, _)| i % 5 != 4 && (i * 7 + k * 3) % 11 < 3).map(|k| *k.1).collect()).collect();
        // all of them fight for the same two rounds
        let tight: Vec<Vec<Big>> = (0..30).map(|i| if i == 3 || i == 4 { ALL.to_vec() } else { vec![] }).collect();
        for (can, least) in [(&every, 15), (&few, 8), (&tight, 1)] {
            let past = [vec![(Dive, 0), (Orbit, 3)], vec![(Death, 0), (Path, 4)]];
            let t = std::time::Instant::now();
            let got = pick(&ask, can, &past);
            let ms = t.elapsed().as_millis();
            assert!(cfg!(debug_assertions) || ms < 50, "{ms} ms");
            assert!(got.len() >= least, "{got:?}");
            assert!(got.iter().all(|(b, at)| can[*at].contains(b)));
            assert!(got.windows(2).all(|w| w[1].1 >= w[0].1 + 2 && w[0].0 != w[1].0), "{got:?}");
        }
        assert!(ALL.iter().all(|b| count(&pick(&ask, &every, &[]), *b) > 0));
        // few rounds: the first kinds of the page
        assert_eq!(pick(&ask, &every[..5], &[]).iter().map(|b| b.0).collect::<Vec<_>>(), [Death, Path, Freeze]);
        // three kinds with a round each, in another order than the page's
        let one = [vec![Orbit], vec![], vec![Death], vec![], vec![Path]];
        assert_eq!(pick(&[(Death, 1), (Path, 1), (Orbit, 1)], &one, &[]), [(Orbit, 0), (Death, 2), (Path, 4)]);
    }

    #[test]
    fn a_kind_without_a_round_is_left_out_and_said() {
        let ask = [(Path, 1), (Bullet, 2), (Split, 1)];
        let got = pick(&ask, &vec![vec![Path, Split]; 5], &[]);
        assert_eq!((got.len(), count(&got, Bullet)), (2, 0));
        let text = notice(&ask, &got, 5).unwrap();
        assert!(text.contains(Bullet.name()) && text.contains(&format!("1× {}", Split.name())), "{text}");
    }

    #[test]
    fn each_camera_has_its_own_name_and_pace() {
        let tags: std::collections::HashSet<String> = ALL.iter().map(|b| b.tag()).collect();
        assert_eq!(tags.len(), ALL.len());
        assert_eq!(ALL.iter().copied().filter(|b| b.opens()).collect::<Vec<_>>(), OPENERS);
        for b in OPENERS { assert!(b.latest() > b.span().1 && b.latest() <= b.span().0, "{b:?}") }
        for b in [Orbit, Bullet, Angle, Enemy] {
            let (before, after) = b.span();
            let shown = (before + after) as f64 / TICKRATE as f64 * b.rate() as f64;
            assert!((1.0..6.0).contains(&shown), "{b:?}: {shown}");
        }
    }
}

//! HLTV's Rating 3.0 of every player of a demo: how much they moved the chance of winning each round (Round Swing), and
//! kills, deaths, damage and KAST worth more against better guns. HLTV doesn't publish its formula. This follows what it
//! explains, with the weights measured on its results by github.com/SamGu-NRX/cs2-stats (off by 0.04 on average there).
//! The chance of winning a round is measured on real Premier and Competitive rounds: see `tests::rating_data`.
use crate::config::Res;
use crate::demo::{self, Event, Query, TICKRATE};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

const T: usize = 0;
const CT: usize = 1;
const TRADE: i32 = TICKRATE * 11 / 2;

/// What a scoreboard says, and the rating only a demo gives.
#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct Line {
    pub rating: f64,
    pub rounds: i32,
    pub won: i32,
    pub kills: i32,
    pub deaths: i32,
    pub assists: i32,
    pub headshots: i32,
    pub mvps: i32,
    pub swing: f64, // points of chance per round
    sides: [Side; 2],
}

/// Sums over the rounds of one side.
#[derive(Clone, Debug, Default, serde::Serialize)]
struct Side {
    rounds: f64,
    kills: f64,
    damage: f64,
    deaths: f64,
    kast: f64,
    swing: f64,
    multi: [f64; 4],
}

/// Straight pieces: a slope that changes at each knot.
fn curve(x: f64, slope: f64, knots: [f64; 6], changes: [f64; 6]) -> f64 {
    slope * x + knots.iter().zip(changes).map(|(k, c)| c * (x - k).max(0.0)).sum::<f64>()
}

impl Side {
    fn rating(&self, side: usize) -> f64 {
        let per = |x: f64| x / self.rounds;
        0.5026 - if side == CT { 0.074 } else { 0.0 }
            + curve(per(self.kills), 0.2075, [0.2, 0.4167, 0.5833, 0.7143, 0.8571, 1.1667], [0.1153, 0.0356, 0.0007, 0.0216, 0.022, 0.0481])
            + curve(per(self.damage), 0.001244, [32.4, 53.1, 64.9, 76.3, 89.7, 117.1], [0.001756, 0.000565, 0.000238, 0.000825, 0.000633, 0.002028])
            + curve(per(self.deaths), -0.2702, [0.3333, 0.5833, 0.6667, 0.75, 0.8333, 1.0], [-0.0431, -0.0278, -0.0375, -0.0294, 0.0925, 0.3198])
            + curve(per(self.kast) * 100.0, 0.001788, [39.7, 57.4, 66.5, 74.2, 81.8, 94.5], [0.001199, 0.000864, 0.000018, 0.001186, 0.000396, 0.001014])
            + curve(per(self.swing) * 100.0, 0.009685, [-9.287, -4.515, -1.731, 0.98, 4.121, 10.361], [0.013924, 0.008332, 0.005843, 0.005441, 0.012887, -0.012963])
            + self.multi.iter().zip([0.2091, 0.4646, 0.8678, 1.1965]).map(|(n, w)| per(*n) * w).sum::<f64>()
    }
}

/// How strong a gun is in a duel. None: a knife, a grenade.
fn strength(weapon: &str) -> Option<f64> {
    let w: String = weapon.to_lowercase().chars().filter(char::is_ascii_alphanumeric).collect();
    let is = |list: &[&str]| list.iter().any(|x| w.contains(x));
    Some(if is(&["awp", "g3sg1", "scar20"]) { 0.766 }
        else if is(&["ak47", "m4a", "aug", "sg55"]) { 0.603 }
        else if is(&["galil", "famas", "ssg08"]) { 0.299 }
        else if is(&["mac10", "mp9", "mp7", "mp5", "ump45", "p90", "bizon", "nova", "xm1014", "sawedoff", "mag7", "m249", "negev"]) { 0.426 }
        else if is(&["deagle", "deserteagle", "revolver", "p250", "fiveseven", "tec9", "cz75", "elite", "dual"]) { 0.239 }
        else if is(&["glock", "hkp2000", "p2000", "usp"]) { 0.0 }
        else { return None })
}

/// The same from what was spent, for who has no gun in their hands.
fn by_value(equipment: i64) -> f64 {
    match equipment { ..1000 => 0.0, 1000..2200 => 0.239, 2200..3500 => 0.426, _ => 0.603 }
}

/// What beating that gun with this one is worth: about 1 between equals.
fn worth(attacker: f64, victim: f64, side: usize) -> f64 {
    let edge = if side == CT { 0.08 } else { -0.08 };
    2.025 * (1.0 - 1.0 / (1.0 + (victim - attacker - edge).exp()))
}

/// What decides a round, as the model sees it.
#[derive(Clone, Copy, Debug, serde::Serialize)]
pub struct State {
    pub alive: [usize; 2],
    pub gear: [i64; 2], // of who is alive
    pub planted: bool,
}

/// Chance of T winning the round.
fn chance(s: State) -> f64 {
    let [t, ct] = s.alive.map(|n| n as f64);
    if s.alive[T] == 0 && !s.planted { return 0.0 }
    if s.alive[CT] == 0 { return 1.0 }
    if s.alive[T] == 0 { return 0.1 } // they still have to defuse, and nearly always do
    let gear = ((s.gear[T] as f64 / t + 1000.0) / (s.gear[CT] as f64 / ct + 1000.0)).ln();
    let x = SIDE + ALIVE * (t / ct).ln() + GEAR * gear + if s.planted { PLANTED } else { 0.0 };
    1.0 / (1.0 + (-x).exp())
}
const SIDE: f64 = 0.055;
const ALIVE: f64 = 2.228;
const GEAR: f64 = 1.022;
const PLANTED: f64 = 0.87;

/// Something that moved the chance, and who it is owed to. `change` is T's; the credits already have their sign.
struct Move {
    change: f64,
    planted: bool, // after the plant
    credits: Vec<(String, f64)>,
}

/// Shares a change among who made the earlier moves in the same direction. None of them: equally among who is alive.
fn replay(change: f64, of: &[&Move], alive: &[(String, usize)]) -> Vec<(String, f64)> {
    let same: Vec<_> = of.iter().filter(|m| m.change * change > 0.0).collect();
    let total: f64 = same.iter().map(|m| m.change).sum();
    if total != 0.0 {
        return same.iter().flat_map(|m| m.credits.iter().map(|(p, c)| (p.clone(), c * change / total))).collect();
    }
    equally(change, T, alive).into_iter().chain(equally(change, CT, alive)).collect()
}

fn equally(change: f64, side: usize, alive: &[(String, usize)]) -> Vec<(String, f64)> {
    let who: Vec<_> = alive.iter().filter(|p| p.1 == side).collect();
    let each = change * if side == T { 1.0 } else { -1.0 } / who.len().max(1) as f64;
    who.iter().map(|p| (p.0.clone(), each)).collect()
}

fn side(team: i64) -> Option<usize> {
    match team { 2 => Some(T), 3 => Some(CT), _ => None }
}

/// The scoreboard by steamid64, and every state of every round with whether T won it.
pub fn board(path: &Path) -> Res<(BTreeMap<String, Line>, Vec<(State, bool)>)> {
    let out = demo::scan(path, Query {
        events: &["player_hurt", "player_death", "player_blind", "round_end", "round_freeze_end", "bomb_planted", "bomb_defused", "bomb_exploded"],
        player: &["team_num", "active_weapon_name", "current_equip_value"],
        other: &["is_warmup_period"],
        ..Default::default()
    })?;
    let mut events: Vec<Event> = out.game_events.iter().map(Event).filter(|e| !e.is("is_warmup_period")).collect();
    events.sort_by_key(|e| e.0.tick);
    let mut freezes: Vec<i32> = events.iter().filter(|e| e.0.name == "round_freeze_end").map(|e| e.0.tick).collect();
    freezes.dedup();
    if freezes.is_empty() {
        return Ok(Default::default());
    }
    let ends: BTreeMap<i64, &Event> = events.iter().filter(|e| e.0.name == "round_end").map(|e| (e.int("round"), e)).collect();
    let over = ends.values().map(|e| e.0.tick).max().unwrap_or(0) + TICKRATE;
    let ticks = freezes.iter().copied().chain([over]).collect();
    let start = demo::scan(path, Query { player: &["team_num", "is_alive", "current_equip_value", "mvps"], ticks, ..Default::default() })?;
    let start = demo::rows(&start, &["tick", "steamid", "team_num", "is_alive", "current_equip_value", "mvps"]);

    let mut lines: BTreeMap<String, Line> = BTreeMap::new();
    let mut states = vec![];
    for end in ends.values() {
        let Some(from) = freezes.iter().copied().filter(|t| *t < end.0.tick).max() else { continue };
        let gear: HashMap<String, (usize, i64)> = start.iter().filter_map(|r| {
            (r[0]? == from as i64 && r[3]? > 0 && r[1]? != 0).then_some(((r[1]? as u64).to_string(), (side(r[2]?)?, r[4].unwrap_or(0))))
        }).collect();
        let won = if end.str("winner") == "T" { T } else { CT };
        let here: Vec<&Event> = events.iter().filter(|e| (from..=end.0.tick).contains(&e.0.tick)).collect();
        round(&gear, &here, won, &mut lines, &mut states);
    }
    for r in start.iter().filter(|r| r[0] == Some(over as i64)) {
        if let Some(l) = lines.get_mut(&(r[1].unwrap_or(0) as u64).to_string()) {
            l.mvps = r[5].unwrap_or(0) as i32;
        }
    }
    for l in lines.values_mut() {
        let sum: f64 = [T, CT].iter().filter(|s| l.sides[**s].rounds > 0.0).map(|s| l.sides[*s].rating(*s) * l.sides[*s].rounds).sum();
        l.swing = l.sides.iter().map(|s| s.swing).sum::<f64>() * 100.0 / l.rounds as f64;
        l.rating = (sum / l.rounds as f64).max(0.0);
    }
    Ok((lines, states))
}

fn round(gear: &HashMap<String, (usize, i64)>, events: &[&Event], won: usize, lines: &mut BTreeMap<String, Line>, states: &mut Vec<(State, bool)>) {
    let mut alive: Vec<(String, usize)> = gear.iter().map(|(p, g)| (p.clone(), g.0)).collect();
    alive.sort();
    let state = |alive: &[(String, usize)], planted| {
        let of = |s| alive.iter().filter(move |p| p.1 == s);
        State { alive: [of(T).count(), of(CT).count()], gear: [T, CT].map(|s| of(s).map(|p| gear[&p.0].1).sum()), planted }
    };
    let enemies = |a: &str, v: &str| matches!((gear.get(a), gear.get(v)), (Some(a), Some(v)) if a.0 != v.0);
    // What the one who loses this duel gives to the other.
    let value = |e: &Event, a: &str, v: &str| {
        let gun = |p: &str, name: String| strength(&name).unwrap_or_else(|| by_value(gear[p].1));
        worth(gun(a, e.str("weapon")), gun(v, e.str("user_active_weapon_name")), gear[a].0)
    };
    let deaths: Vec<(i32, String, String)> = events.iter().filter(|e| e.0.name == "player_death")
        .map(|e| (e.0.tick, e.str("attacker_steamid"), e.str("user_steamid"))).collect();

    let mut now: HashMap<String, Side> = HashMap::new(); // this round
    let mut health: HashMap<String, i64> = HashMap::new();
    let mut hurt: HashMap<(String, String), f64> = HashMap::new();
    let mut blind: Vec<(String, String, i32)> = vec![]; // who threw it, who is blind, until
    let mut moves: Vec<Move> = vec![];
    let (mut planted, mut defuser, mut exploded) = (false, None, false);
    let mut p = chance(state(&alive, false));
    let mut there = vec![]; // alive when the bomb was planted
    states.push((state(&alive, false), won == T));

    for e in events {
        let (a, v) = (e.str("attacker_steamid"), e.str("user_steamid"));
        match e.0.name.as_str() {
            "player_hurt" => {
                let left = health.entry(v.clone()).or_insert(100);
                let damage = e.int("dmg_health").min(*left).max(0) as f64;
                *left = e.int("health").max(0);
                if enemies(&a, &v) {
                    now.entry(a.clone()).or_default().damage += damage * value(e, &a, &v);
                    *hurt.entry((a, v)).or_default() += damage;
                }
            }
            "player_blind" if enemies(&a, &v) => blind.push((a, v, e.0.tick + (e.float("blind_duration") * TICKRATE as f64) as i32)),
            "player_death" => {
                let Some(i) = alive.iter().position(|x| x.0 == v) else { continue };
                let (_, theirs) = alive.remove(i);
                let duel = enemies(&a, &v);
                let points = if duel { value(e, &a, &v) } else { 1.0 };
                now.entry(v.clone()).or_default().deaths += points;
                let helper = e.str("assister_steamid");
                for q in [(&a, duel), (&helper, enemies(&helper, &v))].iter().filter(|q| q.1).map(|q| q.0) {
                    let s = now.entry(q.clone()).or_default();
                    s.kast = s.kast.max(points);
                }
                let next = chance(state(&alive, planted));
                let gain = if theirs == CT { next - p } else { p - next }.max(0.0); // of the side that got the kill
                let mut credits = vec![];
                if duel {
                    let s = now.entry(a.clone()).or_default();
                    s.kills += points;
                    s.multi[0] += 1.0; // counted here, sorted out below
                    let mut shares: Vec<(String, f64)> = hurt.iter().filter(|(k, _)| k.1 == v).map(|(k, d)| (k.0.clone(), *d)).collect();
                    shares.push((a.clone(), 57.1));
                    if let Some(d) = deaths.iter().find(|d| d.1 == v && enemies(&d.1, &d.2) && (0..=TRADE).contains(&(e.0.tick - d.0))) {
                        shares.push((d.2.clone(), 100.0));
                        let s = now.entry(d.2.clone()).or_default();
                        s.kast = s.kast.max(1.0);
                    }
                    shares.extend(blind.iter().filter(|b| b.1 == v && b.2 >= e.0.tick).map(|b| (b.0.clone(), 28.6)));
                    let total: f64 = shares.iter().map(|s| s.1).sum();
                    credits.extend(shares.into_iter().map(|(q, w)| (q, gain * w / total)));
                }
                let failed = deaths.iter().find(|d| duel && d.1 == a && d.2 != v && enemies(&a, &d.2) && (0..=TRADE).contains(&(d.0 - e.0.tick)) && alive.iter().any(|x| x.0 == d.2));
                credits.push((v.clone(), -gain * if failed.is_some() { 0.682 } else { 1.0 }));
                if let Some(d) = failed {
                    credits.push((d.2.clone(), -gain * 0.318));
                }
                moves.push(Move { change: if theirs == CT { gain } else { -gain }, planted, credits });
                p = next;
                states.push((state(&alive, planted), won == T));
            }
            "bomb_planted" if !planted => {
                planted = true;
                there = alive.clone();
                let next = chance(state(&alive, true));
                let credits = replay(next - p, &moves.iter().collect::<Vec<_>>(), &alive);
                moves.push(Move { change: next - p, planted: false, credits });
                p = next;
                states.push((state(&alive, true), won == T));
            }
            "bomb_defused" => defuser = Some(v),
            "bomb_exploded" => exploded = true,
            _ => {}
        }
    }

    // What was still in doubt when the round ended.
    let rest = if won == T { 1.0 - p } else { -p };
    let after: Vec<&Move> = moves.iter().filter(|m| m.planted).collect();
    let gains = |list: Vec<(String, f64)>| list.into_iter().filter(|c| c.1 > 0.0).collect::<Vec<_>>();
    let end = if let Some(d) = defuser {
        let helped: f64 = after.iter().filter(|m| m.change < 0.0).map(|m| -m.change).sum();
        let mine = if helped > 0.0 { 0.6 } else { 1.0 };
        let mut c = vec![(d, -rest * mine)];
        if helped > 0.0 {
            c.extend(gains(replay(rest, &after, &alive)).into_iter().map(|(q, x)| (q, x * 0.4)));
        }
        c.extend(equally(rest, T, &there));
        c
    } else if exploded {
        gains(replay(rest, &after, &alive)).into_iter().chain(equally(rest, CT, &alive)).collect()
    } else if alive.iter().any(|x| x.1 != won) { // the clock
        equally(rest, T, &alive).into_iter().chain(equally(rest, CT, &alive)).collect()
    } else {
        replay(rest, &moves.iter().collect::<Vec<_>>(), &alive)
    };
    moves.push(Move { change: rest, planted, credits: end });

    for (q, c) in moves.into_iter().flat_map(|m| m.credits) {
        now.entry(q).or_default().swing += c;
    }
    for (q, (s, _)) in gear {
        let l = lines.entry(q.clone()).or_default();
        let r = now.remove(q).unwrap_or_default();
        let survived = alive.iter().any(|x| x.0 == *q);
        let sum = &mut l.sides[*s];
        sum.rounds += 1.0;
        sum.kills += r.kills;
        sum.damage += r.damage;
        sum.deaths += r.deaths;
        sum.swing += r.swing;
        sum.kast += if survived && *s == won { r.kast.max(1.0) } else { r.kast };
        if r.multi[0] > 1.0 {
            sum.multi[(r.multi[0] as usize).min(5) - 2] += 1.0;
        }
        l.rounds += 1;
        l.won += (*s == won) as i32;
        l.kills += r.multi[0] as i32;
        l.deaths += !survived as i32;
    }
    for e in events.iter().filter(|e| e.0.name == "player_death") {
        let (a, v, h) = (e.str("attacker_steamid"), e.str("user_steamid"), e.str("assister_steamid"));
        if enemies(&a, &v) && e.is("headshot") {
            lines.get_mut(&a).unwrap().headshots += 1;
        }
        if enemies(&h, &v) {
            lines.get_mut(&h).unwrap().assists += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::steam;

    #[test]
    fn adds_up() {
        assert!((worth(0.603, 0.603, T) - 1.0).abs() < 0.06 && worth(0.0, 0.603, T) > 1.2 && worth(0.603, 0.0, T) < 0.8);
        let s = |t, ct, planted| chance(State { alive: [t, ct], gear: [t as i64 * 5000, ct as i64 * 5000], planted });
        assert!(s(5, 4, false) > s(5, 5, false) && s(3, 3, true) > s(3, 3, false) && s(0, 2, false) == 0.0 && s(2, 0, false) == 1.0);
        let Ok(cs2) = steam::find_cs2("") else { return };
        for d in steam::list_demos(&steam::replays_dir(&cs2)).iter().take(2) {
            let (lines, _) = board(d).unwrap();
            let rounds: i32 = lines.values().map(|l| l.rounds).sum();
            let mean = lines.values().map(|l| l.rating * l.rounds as f64).sum::<f64>() / rounds as f64;
            let swing: f64 = lines.values().flat_map(|l| &l.sides).map(|s| s.swing).sum();
            assert!((0.8..1.25).contains(&mean), "{mean}");
            assert!(swing.abs() / (rounds as f64) < 0.02, "{swing}"); // what one wins, another loses
        }
    }

    /// What the constants above and the estimate in Stats.tsx are fitted on: OUT=<file> cargo test --release rating_data -- --ignored
    #[test]
    #[ignore]
    fn rating_data() {
        let all: Vec<_> = steam::list_demos(&steam::replays_dir(&steam::find_cs2("").unwrap())).iter()
            .filter_map(|d| board(d).ok().map(|b| serde_json::json!({ "demo": d.file_stem().unwrap().to_string_lossy(), "lines": b.0, "states": b.1 }))).collect();
        std::fs::write(std::env::var("OUT").unwrap(), serde_json::to_string(&all).unwrap()).unwrap();
    }
}

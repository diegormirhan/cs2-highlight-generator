//! A copy of a demo with something more for CS2 to show, as if the server had sent it: the rain of the game itself, and
//! my earlier kills of the round in the kill feed of a clip that starts after them. The demo itself is only read.
use crate::walls::Walls;
use crate::config::{err, Res};
use csgoproto::c_user_msg_particle_manager::*;
use csgoproto::*;
use parser::first_pass::read_bits::{read_varint, Bitreader};
use prost::Message;
use std::collections::{BTreeMap, HashMap};
use std::io::{BufWriter, Write};
use std::path::Path;

const INFO: u32 = 40; // svc_ServerInfo: has the list of the files to load
const EVENTS: u32 = 205; // what each game event has
const EVENT: u32 = 207;
const PARTICLE: u32 = 145;
const RAIN: &str = "particles/rain_fx/rain_single_800.vpcf";
const RAINS: u32 = 3;
const RAIN_OVER: f32 = 720.0; // units over the feet: it falls from there and stops at a roof
const FOLLOW: i32 = 1; // PATTACH_ABSORIGIN_FOLLOW

/// What to add when the playback gets to `at`.
#[derive(Debug, Default)]
pub struct Extra {
    pub at: i32,
    pub slot: i32,
    pub kills: Vec<(i32, i32)>, // (tick, victim's slot) of the ones of `slot` to show again, all before `at`
    pub rain: Option<(u32, Rain)>,
}

#[derive(Clone, Copy, Debug)]
pub enum Rain {
    Start([f32; 3]),
    Move([f32; 3]),
    Stop,
}

/// The sound of the rain, as an MP3, from the files of the installed CS2.
pub fn heard(cs2: &Path) -> Res<Vec<u8>> {
    let file = crate::skins::Pak::open(cs2)?.read("sounds/ambient/common/water/rain_exterior.vsnd_c")?;
    let head = crate::skins::u32(&file, 0).unwrap_or(0); // what describes it comes first
    file.get(head..).filter(|b| b.starts_with(&[0xff, 0xfb])).map(<[u8]>::to_vec).ok_or(tr!("The sound of the rain is not as expected.", "O som da chuva não é como o esperado.").into())
}

// ---------- the format ----------

fn varint(mut n: u32, out: &mut Vec<u8>) {
    while n > 127 {
        out.push(n as u8 | 128);
        n >>= 7;
    }
    out.push(n as u8);
}

#[derive(Default)]
struct Bits { out: Vec<u8>, last: u32 }

impl Bits {
    fn put(&mut self, n: u32, count: u32) {
        for i in 0..count {
            if self.last == 0 { self.out.push(0) }
            *self.out.last_mut().unwrap() |= ((n >> i & 1) as u8) << self.last;
            self.last = (self.last + 1) % 8;
        }
    }
    fn bytes(&mut self, b: &[u8]) { b.iter().for_each(|b| self.put(*b as u32, 8)) }
    fn text(&mut self, t: &str) { self.bytes(t.as_bytes()); self.put(0, 8) }
}

type Messages = Vec<(u32, Vec<u8>)>;

/// The messages of a packet, only the ones `want`ed.
fn messages(data: &[u8], want: impl Fn(u32) -> bool) -> Option<Messages> {
    let (mut r, mut out) = (Bitreader::new(data), vec![]);
    while r.bits_remaining().is_some_and(|n| n > 8) {
        let kind = r.read_u_bit_var().ok()?;
        let size = r.read_varint().ok()?;
        if want(kind) { out.push((kind, r.read_n_bytes(size as usize).ok()?)) } else { r.skip(size.checked_mul(8)?) }
    }
    Some(out)
}

fn packet(all: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let mut b = Bits::default();
    for (kind, data) in all {
        b.put(kind & 15 | 32, 6);
        b.put(kind >> 4, 8);
        let mut size = vec![];
        varint(data.len() as u32, &mut size);
        b.bytes(&size);
        b.bytes(data);
    }
    b.out
}

/// One command of the file, with its packet not compressed.
fn command(kind: u32, tick: u32, body: &[u8]) -> Vec<u8> {
    let mut out = vec![];
    for n in [kind, tick, body.len() as u32] { varint(n, &mut out) }
    out.extend(body);
    out
}

/// Valve's LZSS.
fn lzss(b: &[u8]) -> Option<Vec<u8>> {
    let size = u32::from_le_bytes(b.strip_prefix(b"LZSS")?.get(..4)?.try_into().ok()?) as usize;
    let (mut b, mut out) = (b[8..].iter().copied(), vec![]);
    while out.len() < size {
        let flags = b.next()?;
        for i in 0..8 {
            if out.len() >= size { break }
            let one = b.next()?;
            if flags >> i & 1 == 0 { out.push(one); continue }
            let two = b.next()?;
            let from = out.len().checked_sub(((one as usize) << 4 | two as usize >> 4) + 1)?;
            for k in 0..(two as usize & 15) + 1 { out.push(out[from + k]) }
        }
    }
    Some(out)
}

/// Adds a file to the list of what CS2 loads before the match: folders, names and extensions, each apart.
fn load(list: &[u8], file: &str) -> Option<Vec<u8>> {
    let mut r = Bitreader::new(list);
    let packed = r.read_boolean().ok()?;
    let size = r.read_nbits(24).ok()? as usize;
    let raw = r.read_n_bytes(size).ok()?;
    let raw = if packed { lzss(&raw)? } else { raw };
    let mut r = Bitreader::new(&raw);
    let [kinds, folders, files] = [(); 3].map(|_| r.read_nbits(16));
    let text = |r: &mut Bitreader| {
        let mut t = vec![];
        loop {
            match r.read_nbits(8).ok()? { 0 => return String::from_utf8(t).ok(), c => t.push(c as u8) }
        }
    };
    let width = |n: usize| (usize::BITS - n.saturating_sub(1).leading_zeros()).max(1);
    let mut kinds = (0..kinds.ok()?).map(|_| text(&mut r)).collect::<Option<Vec<_>>>()?;
    let mut folders = (0..folders.ok()?).map(|_| text(&mut r)).collect::<Option<Vec<_>>>()?;
    let (a, b) = (width(folders.len()), width(kinds.len()));
    let mut files = (0..files.ok()?).map(|_| Some((r.read_nbits(a).ok()? as usize, text(&mut r)?, r.read_nbits(b).ok()? as usize))).collect::<Option<Vec<_>>>()?;
    let (folder, name) = file.split_at(file.rfind('/')? + 1);
    let (name, kind) = name.rsplit_once('.')?;
    let place = |all: &mut Vec<String>, t: &str| all.iter().position(|x| x == t).unwrap_or_else(|| { all.push(t.into()); all.len() - 1 });
    files.push((place(&mut folders, folder), name.into(), place(&mut kinds, kind)));
    let mut o = Bits::default();
    for n in [kinds.len(), folders.len(), files.len()] { o.put(n as u32, 16) }
    kinds.iter().chain(&folders).for_each(|t| o.text(t));
    for (f, name, k) in &files {
        o.put(*f as u32, width(folders.len()));
        o.text(name);
        o.put(*k as u32, width(kinds.len()));
    }
    let mut out = Bits::default();
    out.put(0, 1);
    out.put(o.out.len() as u32, 24);
    out.bytes(&o.out);
    Some(out.out)
}

/// How Source 2 calls a file: MurmurHash64B of its name.
fn id(name: &str) -> u64 {
    const M: u32 = 0x5bd1e995;
    let mix = |k: u32| { let k = k.wrapping_mul(M); (k ^ k >> 24).wrapping_mul(M) };
    let (mut h1, mut h2) = (0xEDABCDEF ^ name.len() as u32, 0u32);
    let words = name.as_bytes().chunks_exact(4);
    let rest = words.remainder();
    let words: Vec<u32> = words.map(|w| mix(u32::from_le_bytes(w.try_into().unwrap()))).collect();
    for (i, w) in words.iter().enumerate() {
        let h = if i % 2 == 0 { &mut h1 } else { &mut h2 };
        *h = h.wrapping_mul(M) ^ w;
    }
    if !rest.is_empty() {
        h2 ^= rest.iter().rev().fold(0, |n, b| n << 8 | *b as u32);
        h2 = h2.wrapping_mul(M);
    }
    h1 = (h1 ^ h2 >> 18).wrapping_mul(M);
    h2 = (h2 ^ h1 >> 22).wrapping_mul(M);
    h1 = (h1 ^ h2 >> 17).wrapping_mul(M);
    h2 = (h2 ^ h1 >> 19).wrapping_mul(M);
    (h1 as u64) << 32 | h2 as u64
}

// ---------- what is added ----------

/// The rain around the player whose body is `pawn`.
fn rain(pawn: Option<u32>, first: u32, offset: [f32; 3]) -> Messages {
    let mut out = vec![];
    for i in 0..RAINS {
        let mut send = |what: ParticleMessage, m: CUserMsgParticleManager| {
            out.push((PARTICLE, CUserMsgParticleManager { r#type: Some(what as i32), index: Some(first + i), ..m }.encode_to_vec()))
        };
        if let Some(pawn) = pawn {
            send(ParticleMessage::GameParticleManagerEventCreate, CUserMsgParticleManager {
                create_particle: Some(CreateParticle { particle_name_index: Some(id(RAIN)), attach_type: Some(FOLLOW), entity_handle: Some(pawn), ..Default::default() }), ..Default::default()
            });
            for point in 0..3 {
                send(ParticleMessage::GameParticleManagerEventUpdateEnt, CUserMsgParticleManager {
                    update_particle_ent: Some(UpdateParticleEnt { control_point: Some(point), entity_handle: Some(pawn), attach_type: Some(FOLLOW), ..Default::default() }), ..Default::default()
                });
            }
        }
        let [x, y, z] = offset;
        for point in 0..2 { // the third one stays on the viewer
            send(ParticleMessage::GameParticleManagerEventUpdateOffset, CUserMsgParticleManager {
                update_particle_offset: Some(UpdateParticleOffset { control_point: Some(point), origin_offset: Some(CMsgVector { x: Some(x), y: Some(y), z: Some(RAIN_OVER + z), w: None }), angle_offset: None }), ..Default::default()
            });
        }
    }
    out
}

pub type RainView = (i32, i32, [f64; 3], [f64; 3], f64); // tick, slot, eyes, camera, yaw

/// Keep emitting outside a doorway even after the viewer walks inside. The native particle
/// follows the pawn, so move its source by the difference between the pawn and the open patch.
pub fn rains(walls: &Walls, clips: &[Vec<RainView>]) -> Vec<Extra> {
    let (mut out, mut next) = (vec![], 900_000);
    for clip in clips {
        let mut active = None;
        let mut patch: Option<[f64; 3]> = None;
        for &(at, slot, eye, camera, yaw) in clip {
            let open = |p: &[f64; 3]| walls.clear(p, &[p[0], p[1], p[2] + 4096.0]);
            let source = if open(&camera) { Some(camera) } else {
                // The native emitter has a 390-unit radius. Keep it beyond the viewer and
                // look through the opening in front first, even in a long covered passage.
                let (sin, cos) = yaw.to_radians().sin_cos();
                let visible = |p: &[f64; 3]| {
                    let (x, y) = (p[0] - camera[0], p[1] - camera[1]);
                    let d = x.hypot(y);
                    (420.0..=1280.0).contains(&d) && x*cos + y*sin >= 0.7*d && walls.clear(&camera, p)
                };
                patch = patch.filter(visible).or_else(|| {
                    // Prefer level openings. A sill or a ramp may hide the horizontal ray.
                    let probe = |angle: f64, slope: f64| {
                        let (s, c) = (yaw + angle).to_radians().sin_cos();
                        [480., 640., 840., 1080., 1240.].into_iter().map(|r| {
                            [camera[0] + r*c, camera[1] + r*s, camera[2] + r*slope]
                        }).take_while(|p| walls.clear(&camera, p)).find(open)
                    };
                    [0., -12., 12., -25., 25., -38., 38.].into_iter().find_map(|a| probe(a, 0.))
                        .or_else(|| [0., -12., 12.].into_iter().find_map(|a| probe(a, 0.2).or_else(|| probe(a, -0.2))))
                });
                patch
            };
            let offset = source.map(|p| std::array::from_fn(|i| (p[i] - eye[i]) as f32));
            if let Some((who, first, old)) = active {
                if let Some(pos) = offset.filter(|_| who == slot) {
                    if old != pos {
                        out.push(Extra { at, slot, rain: Some((first, Rain::Move(pos))), ..Default::default() });
                        active = Some((slot, first, pos));
                    }
                    continue;
                }
                out.push(Extra { at, rain: Some((first, Rain::Stop)), ..Default::default() });
                active = None;
            }
            if let Some(pos) = offset {
                out.push(Extra { at, slot, rain: Some((next, Rain::Start(pos))), ..Default::default() });
                active = Some((slot, next, pos));
                next += RAINS;
            }
        }
        if let (Some((_, first, _)), Some(end)) = (active, clip.last()) {
            out.push(Extra { at: end.0 + 1, rain: Some((first, Rain::Stop)), ..Default::default() });
        }
    }
    out
}

/// Writes in `to` the demo with the `extras`, in the order of their ticks.
pub fn copy(demo: &Path, to: &Path, extras: &[Extra]) -> Res<()> {
    let bad = || tr!("This demo is not as expected.", "Esta demo não é como o esperado.");
    let file = std::fs::File::open(demo).map_err(err)?;
    let b = unsafe { memmap2::Mmap::map(&file) }.map_err(err)?;
    let edits = edits(&b, extras).ok_or_else(bad)?;
    // the header says where its last two parts are
    let moved = |at: usize| -> Option<[u8; 4]> {
        let from = i32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?) as i64;
        let more: i64 = edits.iter().filter(|e| (e.0 as i64) < from).map(|e| e.2.len() as i64 - (e.1 - e.0) as i64).sum();
        Some(((from + more) as i32).to_le_bytes())
    };
    let mut out = BufWriter::new(std::fs::File::create(to).map_err(err)?);
    let mut write = |b: &[u8]| out.write_all(b).map_err(err);
    write(&b[..8])?;
    write(&moved(8).ok_or_else(bad)?)?;
    write(&moved(12).ok_or_else(bad)?)?;
    let mut from = 16;
    for (a, z, new) in &edits {
        write(&b[from..*a])?;
        write(new)?;
        from = *z;
    }
    write(&b[from..])?;
    out.flush().map_err(err)
}

/// (from, to, what goes in its place), in the order of the file.
fn edits(b: &[u8], extras: &[Extra]) -> Option<Vec<(usize, usize, Vec<u8>)>> {
    let mut wait: Vec<&Extra> = extras.iter().collect();
    wait.sort_by_key(|e| e.at);
    let mut wait = wait.into_iter().peekable();
    let (mut out, mut at, mut started) = (vec![], 16, false);
    let mut names: HashMap<i32, (String, Vec<String>)> = HashMap::new();
    let mut deaths: BTreeMap<(i32, i32, i32), Vec<u8>> = BTreeMap::new(); // (tick, attacker, victim)
    let mut pawns: HashMap<i32, u32> = HashMap::new(); // slot -> how the network calls his body
    while wait.peek().is_some() {
        let start = at;
        let [kind, tick, size] = [(); 3].map(|_| read_varint(b, &mut at));
        let (kind, tick, size) = (kind.ok()?, tick.ok()?, size.ok()? as usize);
        let body = b.get(at..at + size)?;
        at += size;
        let (packed, kind) = (kind & 64 != 0, kind & !64);
        if kind == 0 { break } // the end of the demo
        if kind != 7 && kind != 8 { continue }
        while let Some(e) = wait.next_if(|e| kind == 7 && tick as i32 >= e.at) {
            let mut all: Messages = e.kills.iter().filter_map(|k| Some((EVENT, deaths.get(&(k.0, e.slot, k.1))?.clone()))).collect();
            match e.rain {
                Some((first, Rain::Start(pos))) => if let Some(pawn) = pawns.get(&e.slot) { all.extend(rain(Some(*pawn), first, pos)) },
                Some((first, Rain::Move(pos))) => all.extend(rain(None, first, pos)),
                Some((first, Rain::Stop)) => for index in first..first + RAINS {
                    all.push((PARTICLE, CUserMsgParticleManager {
                        r#type: Some(ParticleMessage::GameParticleManagerEventDestroy as i32), index: Some(index),
                        destroy_particle: Some(DestroyParticle { destroy_immediately: Some(true) }), ..Default::default()
                    }.encode_to_vec()));
                },
                None => {}
            }
            if !all.is_empty() { out.push((start, start, command(7, tick, &body_of(&packet(&all))))) }
        }
        let raw = if packed { snap::raw::Decoder::new().decompress_vec(body).ok()? } else { body.to_vec() };
        let packet_in = CDemoPacket::decode(&raw[..]).ok()?;
        let data = packet_in.data.as_deref().unwrap_or_default();
        for (what, m) in messages(data, |k| [INFO, EVENTS, EVENT].contains(&k))? {
            match what {
                INFO if !started => {
                    started = true;
                    if extras.iter().all(|e| e.rain.is_none()) { continue }
                    let mut info = CsvcMsgServerInfo::decode(&m[..]).ok()?;
                    info.game_session_manifest = Some(load(info.game_session_manifest.as_deref()?, RAIN)?.into());
                    let mut all = messages(data, |_| true)?;
                    all.iter_mut().filter(|x| x.0 == INFO).for_each(|x| x.1 = info.encode_to_vec());
                    out.push((start, at, command(kind, tick, &body_of(&packet(&all)))));
                }
                EVENTS => for d in CMsgSource1LegacyGameEventList::decode(&m[..]).ok()?.descriptors {
                    names.insert(d.eventid(), (d.name().into(), d.keys.iter().map(|k| k.name().into()).collect()));
                },
                EVENT => {
                    let e = CMsgSource1LegacyGameEvent::decode(&m[..]).ok()?;
                    let Some((name, keys)) = names.get(&e.eventid()) else { continue };
                    let get = |key: &str| keys.iter().position(|k| k == key).and_then(|i| e.keys.get(i));
                    let slot = |key: &str| get(key).map(|k| k.val_short());
                    if let (Some(slot), Some(pawn)) = (slot("userid"), get("userid_pawn")) {
                        // the network keeps 14 bits of its place and 10 of its serial number
                        let h = pawn.val_long() as u32;
                        if h != u32::MAX { pawns.insert(slot, h & 0x3fff | (h >> 15 & 0x3ff) << 14); }
                    }
                    if name == "player_death" {
                        if let (Some(a), Some(v)) = (slot("attacker"), slot("userid")) { deaths.insert((tick as i32, a, v), m); }
                    }
                }
                _ => {}
            }
        }
    }
    Some(out)
}

fn body_of(data: &[u8]) -> Vec<u8> {
    CDemoPacket { data: Some(data.to_vec().into()) }.encode_to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_joins_the_list() {
        // two folders, two kinds, two files
        let mut raw = Bits::default();
        for n in [2, 2, 2] { raw.put(n, 16) }
        for t in ["vmdl", "vpcf", "a/", "b/"] { raw.text(t) }
        for (f, n, k) in [(0, "x", 0), (1, "y", 1)] { raw.put(f, 1); raw.text(n); raw.put(k, 1) }
        let mut list = Bits::default();
        list.put(0, 1);
        list.put(raw.out.len() as u32, 24);
        list.bytes(&raw.out);
        let once = load(&list.out, "b/z.vpcf").unwrap();
        let twice = load(&once, RAIN).unwrap(); // a third folder: one more bit for each file
        assert!(once.len() > list.out.len() && twice.len() > once.len() + 20);
        assert!(load(&twice[..20], RAIN).is_none());
        assert_eq!(lzss(b"LZSS\x06\0\0\0\x04ab\0\x13zzz"), Some(b"ababab".to_vec()));
        assert_eq!(id("particles/weapons/cs_weapon_fx/weapon_shell_casing_9mm.vpcf"), 0xbbbc9ff0381a5067);
    }

    #[test]
    fn it_only_rains_under_the_open_sky() {
        let flat = |[a, b]: [f64; 2], z: f64| -> [[[f64; 3]; 3]; 2] { let p = |x: f64, y: f64| [x, y, z]; [[p(a, -2e3), p(b, -2e3), p(b, 2e3)], [p(a, -2e3), p(b, 2e3), p(a, 2e3)]] };
        // the ground, and a roof over the half to the right, 200 high
        let walls = Walls([flat([-2e3, 2e3], 0.0), flat([0.0, 2e3], 200.0)].concat());
        let (outside, inside) = ([-100.0, 0.0, 64.0], [100.0, 0.0, 64.0]);
        let run = vec![(0, 1, outside, outside), (8, 1, outside, outside), (16, 1, outside, inside),
            (24, 1, inside, outside), (32, 1, outside, outside), (40, 1, outside, outside)];
        let all = rains(&walls, &[run.into_iter().map(|(t, s, e, c)| (t, s, e, c, 180.0)).collect()]);
        assert_eq!(all.len(), 5);
        assert!(matches!(all[0].rain, Some((_, Rain::Start(_)))));
        assert!(matches!(all[1].rain, Some((_, Rain::Move(p))) if outside[0] + (p[0] as f64) < 0.0 &&
            (outside[0] + f64::from(p[0]) - inside[0]).hypot(f64::from(p[1])) >= 400.0));
        let deep = [1500.0, 0.0, 64.0];
        assert!(rains(&walls, &[vec![(0, 1, deep, deep, 180.0)]]).is_empty());
        assert!(matches!(all[2].rain, Some((_, Rain::Move(p))) if inside[0] + (p[0] as f64) < 0.0));
        assert!(matches!(all[4].rain, Some((_, Rain::Stop))));
        assert!(all.iter().all(|e| e.rain.unwrap().0 == all[0].rain.unwrap().0));
    }

    #[test]
    fn rain_through_windows_and_sloping_entrances() {
        let eye = [0., 0., 128.];
        let through = |end: f64, low: f64, high: f64| {
            let mut walls = Walls(vec![]);
            let mut panel = |a, b, c, d| walls.0.extend([[a,b,c], [a,c,d]]);
            let p = |x, z| [x, -2000., z];
            let q = |x, z| [x, 2000., z];
            panel(p(-1., 256.), p(end, 256.), q(end, 256.), q(-1., 256.));
            panel(p(end,-500.), q(end,-500.), q(end,low), p(end,low));
            panel(p(end,high), q(end,high), q(end,256.), p(end,256.));
            let events = rains(&walls, &[vec![(0, 1, eye, eye, 0.)]]);
            let (_, Rain::Start(offset)) = events.first()?.rain? else { panic!("expected a start") };
            let source = std::array::from_fn(|i| eye[i] + f64::from(offset[i]));
            assert!(source[0] > end && walls.clear(&eye, &source));
            assert!(walls.clear(&source, &[source[0], source[1], 4096.]));
            Some(offset[2])
        };
        assert_eq!(through(200., 118., 138.), Some(0.)); // narrow window
        assert_eq!(through(1100., 0., 256.), Some(0.)); // long corridor
        assert!(through(200., 150., 190.).unwrap() > 0.);
        assert!(through(200., 60., 105.).unwrap() < 0.);
        assert_eq!(through(200., 128., 128.), None); // sealed
    }

    /// cargo test --release real_rain -- --ignored
    #[test]
    #[ignore]
    fn real_rain_is_heard() {
        assert!(heard(&crate::steam::find_cs2("").unwrap()).unwrap().len() > 500_000);
    }

    #[test]
    fn a_packet_is_read_as_it_was_written() {
        let all = vec![(INFO, vec![1, 2, 3]), (EVENT, vec![7; 300]), (4, vec![])];
        let mut full = all.clone();
        full.push((PARTICLE, vec![9; 2]));
        assert_eq!(messages(&packet(&full), |_| true).unwrap(), full);
        assert_eq!(messages(&packet(&full), |k| k == EVENT).unwrap(), all[1..2]);
    }
}

//! The walls, floors and roofs of a map, as the installed CS2 has them (`maps\<map>.vpk`), and the way of the dive through
//! what is empty. A map that changed since the match, doors and what is only scenery, without collision, are not known.
use crate::cine::lerp;
use crate::config::{err, Res};
use crate::skins::{u32, Pak};
use std::collections::BinaryHeap;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

type V3 = [f64; 3];

// ---------- the file ----------

/// What a KV3 file holds. Only what the map needs is told apart.
enum Value { Nil, Num(f64), Text(String), Blob(Vec<u8>), List(Vec<Value>), Map(Vec<(String, Value)>) }

impl Value {
    fn get(&self, key: &str) -> &Value {
        match self { Value::Map(m) => m.iter().find(|x| x.0 == key).map_or(&Value::Nil, |x| &x.1), _ => &Value::Nil }
    }
    fn list(&self) -> &[Value] { if let Value::List(l) = self { l } else { &[] } }
    fn blob(&self) -> &[u8] { if let Value::Blob(b) = self { b } else { &[] } }
}

/// Numbers of 1, 2, 4 and 8 bytes, each size in its own part.
struct Pool<'a> { b: &'a [u8], at: [usize; 4] }

impl Pool<'_> {
    fn new(b: &[u8], mut at: usize, counts: [usize; 4]) -> (Pool<'_>, usize) {
        let starts = std::array::from_fn(|i| {
            if counts[i] > 0 { at = at.next_multiple_of(1 << i) }
            let start = at;
            at += counts[i] << i;
            start
        });
        (Pool { b, at: starts }, at)
    }
    /// The next one of `1 << size` bytes.
    fn next<const N: usize>(&mut self) -> Option<[u8; N]> {
        let at = &mut self.at[N.trailing_zeros() as usize];
        let out = self.b.get(*at..*at + N)?.try_into().ok()?;
        *at += N;
        Some(out)
    }
    fn int(&mut self) -> Option<i32> { self.next().map(i32::from_le_bytes) }
}

struct Reader<'a> { main: Pool<'a>, other: Pool<'a>, names: Vec<String>, types: std::slice::Iter<'a, u8>, sizes: Pool<'a>, blobs: Pool<'a>, blob: &'a [u8] }

impl Reader<'_> {
    fn kind(&mut self) -> Option<u8> {
        let k = *self.types.next()?;
        if k & 0x80 == 0 { return Some(k) }
        self.types.next()?; // a flag
        Some(k & 0x3f)
    }
    fn name(&mut self) -> Option<String> {
        let i = self.main.int()?;
        if i < 0 { return Some(String::new()) }
        self.names.get(i as usize).cloned()
    }
    fn value(&mut self, kind: u8) -> Option<Value> {
        Some(match kind {
            1 => Value::Nil,
            2 | 23 => Value::Num(self.main.next::<1>()?[0].into()),
            3 => Value::Num(i64::from_le_bytes(self.main.next()?) as f64),
            4 => Value::Num(u64::from_le_bytes(self.main.next()?) as f64),
            5 => Value::Num(f64::from_le_bytes(self.main.next()?)),
            6 => Value::Text(self.name()?),
            7 => {
                let (now, rest) = self.blob.split_at_checked(self.blobs.int()?.try_into().ok()?)?;
                self.blob = rest;
                Value::Blob(now.to_vec())
            }
            8 => {
                let n = self.main.int()?;
                Value::List((0..n).map(|_| { let k = self.kind()?; self.value(k) }).collect::<Option<_>>()?)
            }
            9 => {
                let n = self.sizes.int()?;
                Value::Map((0..n).map(|_| { let (name, k) = (self.name()?, self.kind()?); Some((name, self.value(k)?)) }).collect::<Option<_>>()?)
            }
            10 | 24 | 25 => {
                let n = if kind == 10 { self.main.int()? } else { self.main.next::<1>()?[0].into() };
                let k = self.kind()?;
                if kind == 25 { std::mem::swap(&mut self.main, &mut self.other) }
                let all = (0..n).map(|_| self.value(k)).collect::<Option<_>>()?;
                if kind == 25 { std::mem::swap(&mut self.main, &mut self.other) }
                Value::List(all)
            }
            11 => Value::Num(self.main.int()?.into()),
            12 => Value::Num(u32::from_le_bytes(self.main.next()?).into()),
            13 | 16 | 18 | 27 => Value::Num(1.0),
            14 | 15 | 17 | 26 => Value::Num(0.0),
            19 => Value::Num(f32::from_le_bytes(self.main.next()?).into()),
            20 => Value::Num(i16::from_le_bytes(self.main.next()?).into()),
            21 => Value::Num(u16::from_le_bytes(self.main.next()?).into()),
            _ => return None,
        })
    }
}

/// KV3 in binary, version 5 with Zstandard: how CS2 ships its maps.
fn kv3(b: &[u8]) -> Option<Value> {
    if b.get(..4)? != b"\x053VK" || u32(b, 20)? != 2 { return None }
    let n = |i: usize| u32(b, 28 + i * 4);
    let mut at = 120;
    let mut unpack = |packed: usize, size: usize| -> Option<Vec<u8>> {
        let mut out = vec![];
        ruzstd::decoding::StreamingDecoder::new(b.get(at..at + packed)?).ok()?.take(size as u64).read_to_end(&mut out).ok()?;
        at += packed;
        (out.len() == size).then_some(out)
    };
    // counts of 1, 4 and 8 bytes, of types, objects and arrays; sizes; blobs; counts of 2; then the same for the second part
    let (one, two) = (unpack(n(12)?, n(11)?)?, unpack(n(14)?, n(13)?)?);
    let (kinds, objects, blobs) = (n(3)?, n(20)?, n(7)?);
    let (mut other, _) = Pool::new(&one, 0, [n(0)?, n(9)?, n(1)?, n(2)?]);
    let mut names = vec![];
    for _ in 0..other.int()? {
        let from = other.at[0];
        let len = one.get(from..)?.iter().position(|c| *c == 0)?;
        names.push(String::from_utf8_lossy(&one[from..from + len]).into_owned());
        other.at[0] += len + 1;
    }
    let (main, end) = Pool::new(&two, objects * 4, [n(15)?, n(16)?, n(17)?, n(18)?]);
    let pool = |at: usize| Pool { b: &two, at: [0, 0, at, 0] };
    let blob = if blobs > 0 { let packed = b.len() - (120 + n(12)? + n(14)?); unpack(packed, n(8)?)? } else { vec![] };
    let mut r = Reader { main, other, names, types: two.get(end..end + kinds)?.iter(), sizes: pool(0), blobs: pool(end + kinds), blob: &blob };
    let kind = r.kind()?;
    r.value(kind)
}

/// The triangles of everything solid to the eye: without what only stops players, grenades or sound, and without the sky.
/// `through`: without what a player sees through either, glass and fences.
fn triangles(b: &[u8], through: bool) -> Option<Vec<[V3; 3]>> {
    let (list, count) = (8 + u32(b, 8)?, u32(b, 12)?);
    let at = (0..count).map(|i| list + i * 12).find(|at| b.get(*at..*at + 4) == Some(b"PHYS"))?;
    let from = at + 4 + u32(b, at + 4)?;
    let map = kv3(b.get(from..from + u32(b, at + 8)?)?)?;
    let seen: Vec<bool> = map.get("m_collisionAttributes").list().iter().map(|a| {
        let is = a.get("m_InteractAsStrings").list();
        let any = |of: &[&str]| is.iter().any(|t| matches!(t, Value::Text(t) if of.contains(&t.as_str())));
        is.is_empty() || any(&["solid", "window", "passbullets"]) && !(through && any(&["window", "passbullets"]))
    }).collect();
    let seen = |v: &&Value| matches!(v.get("m_nCollisionAttributeIndex"), Value::Num(n) if seen.get(*n as usize) == Some(&true));
    let points = |b: &[u8]| -> Vec<V3> { b.chunks_exact(12).map(|p| std::array::from_fn(|i| f32::from_le_bytes(p[i * 4..i * 4 + 4].try_into().unwrap()).into())).collect() };
    let mut out = vec![];
    for shape in map.get("m_parts").list().iter().map(|p| p.get("m_rnShape")) {
        for m in shape.get("m_meshes").list().iter().filter(seen).map(|m| m.get("m_Mesh")) {
            let v = points(m.get("m_Vertices").blob());
            for t in m.get("m_Triangles").blob().chunks_exact(12) {
                out.push([*v.get(u32(t, 0)?)?, *v.get(u32(t, 4)?)?, *v.get(u32(t, 8)?)?]);
            }
        }
        for h in shape.get("m_hulls").list().iter().filter(seen).map(|h| h.get("m_Hull")) {
            let (v, edges) = (points(h.get("m_VertexPositions").blob()), h.get("m_Edges").blob());
            // an edge: the next one of its face, its twin, the point it leaves and its face
            let edge = |i: u8| edges.get(i as usize * 4..i as usize * 4 + 4);
            for first in h.get("m_Faces").blob() {
                let a = edge(*first)?;
                let mut b = edge(a[0])?;
                for _ in 0..255 {
                    if b[0] == *first { break }
                    let c = edge(b[0])?;
                    out.push([*v.get(a[2] as usize)?, *v.get(b[2] as usize)?, *v.get(c[2] as usize)?]);
                    b = c;
                }
            }
        }
    }
    (!out.is_empty()).then_some(out)
}

/// Where a line goes through a triangle, from 0 to 1. Möller and Trumbore.
fn crosses(from: &V3, way: &V3, [a, b, c]: &[V3; 3]) -> Option<f64> {
    let (u, v) = (sub(b, a), sub(c, a));
    let p = cross(way, &v);
    let det = dot(&u, &p);
    if det.abs() < 1e-9 { return None }
    let s = sub(from, a);
    let q = cross(&s, &u);
    let (x, y, t) = (dot(&s, &p) / det, dot(way, &q) / det, dot(&v, &q) / det);
    (x >= 0.0 && y >= 0.0 && x + y <= 1.0 && (0.0..=1.0).contains(&t)).then_some(t)
}

pub struct Walls(pub Vec<[V3; 3]>);

impl Walls {
    /// Whether nothing is between two points.
    pub fn clear(&self, from: &V3, to: &V3) -> bool {
        self.intersections(from, to).next().is_none()
    }
    fn intersections(&self, from: &V3, to: &V3) -> impl Iterator<Item=f64> + '_ {
        let way = sub(to, from);
        let from = *from;
        self.0.iter().filter_map(move |t| crosses(&from, &way, t))
    }
    /// Where the way from one point to another goes through something, from 0 to 1, in order.
    pub fn hits(&self, from: &V3, to: &V3) -> Vec<f64> {
        let mut out: Vec<_> = self.intersections(from, to).collect();
        out.sort_by(f64::total_cmp);
        out
    }
    pub fn read(cs2: &Path, map: &str) -> Res<Walls> {
        triangles(&physics(cs2, map)?, false).map(Walls).ok_or_else(|| unknown(map))
    }
}

fn unknown(map: &str) -> String {
    format!("the walls of {map} are in a format this app does not know")
}

fn physics(cs2: &Path, map: &str) -> Res<Vec<u8>> {
    let base = cs2.join(r"game\csgo\maps");
    let mut f = std::fs::File::open(base.join(format!("{map}.vpk"))).map_err(err)?;
    let bad = || unknown(map);
    let mut b = vec![0; 28];
    f.read_exact(&mut b).map_err(err)?;
    // only the index: the whole file has hundreds of MB
    (&mut f).take(u32(&b, 8).ok_or_else(bad)? as u64).read_to_end(&mut b).map_err(err)?;
    let pak = Pak::index(base, b).ok_or_else(bad)?;
    let &(_, offset, len, ..) = pak.files.get(&format!("maps/{map}/world_physics.vmdl_c")).filter(|f| f.0 == 0x7fff && f.4 == 0).ok_or_else(bad)?;
    let mut b = vec![];
    f.seek(SeekFrom::Start((pak.data + offset) as u64)).map_err(err)?;
    f.take(len as u64).read_to_end(&mut b).map_err(err)?;
    Ok(b)
}

// ---------- who sees whom ----------

/// The same walls sorted in boxes inside boxes, for the many looks of `coach`: a millionth of a second each instead of a hundredth.
pub struct Sight { boxes: Vec<Bounds>, walls: Vec<[[f32; 3]; 3]> }
struct Bounds { lo: [f32; 3], hi: [f32; 3], at: u32, walls: u32 } // a leaf has `walls` from `at` on; the others, one box next to them and the other at `at`

impl Sight {
    pub fn read(cs2: &Path, map: &str) -> Res<Sight> {
        triangles(&physics(cs2, map)?, true).map(Sight::new).ok_or_else(|| unknown(map))
    }
    pub fn new(walls: Vec<[V3; 3]>) -> Sight {
        let mut s = Sight { boxes: vec![], walls: walls.into_iter().map(|t| t.map(|p| p.map(|x| x as f32))).collect() };
        let n = s.walls.len();
        s.split(0, n);
        s
    }
    fn split(&mut self, from: usize, to: usize) {
        let part = &mut self.walls[from..to];
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for p in part.iter().flatten() { for i in 0..3 { (lo[i], hi[i]) = (lo[i].min(p[i]), hi[i].max(p[i])) } }
        let me = self.boxes.len();
        self.boxes.push(Bounds { lo, hi, at: from as u32, walls: (to - from) as u32 });
        if to - from <= 4 { return }
        let axis = (0..3).max_by(|a, b| (hi[*a] - lo[*a]).total_cmp(&(hi[*b] - lo[*b]))).unwrap();
        let middle = |t: &[[f32; 3]; 3]| t[0][axis] + t[1][axis] + t[2][axis];
        part.select_nth_unstable_by((to - from) / 2, |a, b| middle(a).total_cmp(&middle(b)));
        self.boxes[me].walls = 0;
        self.split(from, (from + to) / 2);
        self.boxes[me].at = self.boxes.len() as u32;
        self.split((from + to) / 2, to);
    }
    /// Whether nothing is between two points.
    pub fn clear(&self, from: &V3, to: &V3) -> bool {
        let way = sub(to, from);
        let (mut stack, mut n) = ([0u32; 64], 1);
        while n > 0 {
            n -= 1;
            let b = &self.boxes[stack[n] as usize];
            let (mut a, mut z) = (0.0f64, 1.0f64);
            for i in 0..3 {
                let (lo, hi) = (f64::from(b.lo[i]) - 0.01, f64::from(b.hi[i]) + 0.01);
                if way[i].abs() < 1e-9 { if from[i] < lo || from[i] > hi { z = -1.0 } } else {
                    let (p, q) = ((lo - from[i]) / way[i], (hi - from[i]) / way[i]);
                    (a, z) = (a.max(p.min(q)), z.min(p.max(q)));
                }
            }
            if a > z { continue }
            if b.walls == 0 {
                (stack[n], stack[n + 1]) = (stack[n] + 1, b.at);
                n += 2;
            } else if self.walls[b.at as usize..(b.at + b.walls) as usize].iter().any(|t| crosses(from, &way, &t.map(|p| p.map(f64::from))).is_some()) { return false }
        }
        true
    }
}

// ---------- the empty space around me ----------

const SIZE: f64 = 12.0; // of a cell
const WIDE: usize = 168; // cells to each axis of the ground
const TALL: usize = 84;
const UNDER: f64 = 180.0; // from the bottom to my eyes

/// The cells around a point: how far each is from something solid, in thirds of a cell, up to 255.
struct Room { from: V3, far: Vec<u8>, roof: Vec<f64> }

fn at(x: usize, y: usize, z: usize) -> usize { (z * WIDE + y) * WIDE + x }
fn dot(a: &V3, b: &V3) -> f64 { a[0] * b[0] + a[1] * b[1] + a[2] * b[2] }
fn sub(a: &V3, b: &V3) -> V3 { std::array::from_fn(|i| a[i] - b[i]) }
fn cross(a: &V3, b: &V3) -> V3 { [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]] }
pub fn len(a: &V3) -> f64 { dot(a, a).sqrt() }

impl Room {
    fn new(walls: &Walls, eye: &V3) -> Room {
        let half = WIDE as f64 * SIZE / 2.0;
        let from = [eye[0] - half, eye[1] - half, eye[2] - UNDER];
        let mut far = vec![255u8; WIDE * WIDE * TALL];
        let mut roof = vec![f64::MIN; WIDE * WIDE];
        let most = [WIDE, WIDE, TALL].map(|n| n as f64 - 1.0);
        for t in &walls.0 {
            let t: [V3; 3] = t.map(|p| std::array::from_fn(|i| (p[i] - from[i]) / SIZE));
            let lo: V3 = std::array::from_fn(|i| t.iter().map(|p| p[i]).fold(f64::MAX, f64::min).floor());
            let hi: V3 = std::array::from_fn(|i| t.iter().map(|p| p[i]).fold(f64::MIN, f64::max).floor());
            if (0..3).any(|i| hi[i] < 0.0 || i < 2 && lo[i] > most[i]) { continue }
            let above = hi[2] > most[2];
            let [lo, hi] = [lo, hi].map(|p| -> [usize; 3] { std::array::from_fn(|i| p[i].clamp(0.0, most[i]) as usize) });
            let edges = [sub(&t[1], &t[0]), sub(&t[2], &t[1]), sub(&t[0], &t[2])];
            // along each of these a cell and the triangle may be apart: what the triangle covers there, with half a cell more
            let cover = |a: V3| {
                let r = 0.5 * (a[0].abs() + a[1].abs() + a[2].abs()) + 1e-9;
                let d = t.map(|p| dot(&a, &p));
                (a, d[0].min(d[1]).min(d[2]) - r, d[0].max(d[1]).max(d[2]) + r)
            };
            let from_top = edges.map(|e| cover([-e[1], e[0], 0.0]));
            let sides: Vec<_> = edges.iter().flat_map(|e| [[0.0, -e[2], e[1]], [e[2], 0.0, -e[0]]]).chain([cross(&edges[0], &edges[1])]).map(cover).collect();
            let touches = |all: &[(V3, f64, f64)], c: &V3| all.iter().all(|(a, lo, hi)| (*lo..=*hi).contains(&dot(a, c)));
            for y in lo[1]..=hi[1] { for x in lo[0]..=hi[0] {
                let c = [x as f64 + 0.5, y as f64 + 0.5, 0.0];
                if !touches(&from_top, &c) { continue }
                let top = &mut roof[y * WIDE + x];
                if above { *top = TALL as f64 }
                for z in lo[2]..=hi[2] {
                    if touches(&sides, &[c[0], c[1], z as f64 + 0.5]) {
                        far[at(x, y, z)] = 0;
                        *top = top.max(z as f64);
                    }
                }
            } }
        }
        // the distance to the nearest solid cell, there and back again
        let mut near = vec![];
        for (x, y, z) in (-1i32..=1).flat_map(|z| (-1i32..=1).flat_map(move |y| (-1i32..=1).map(move |x| (x, y, z)))).filter(|(x, y, z)| (*z, *y, *x) < (0, 0, 0)) {
            near.push((x, y, z, [3, 4, 5][(x.abs() + y.abs() + z.abs()) as usize - 1]));
        }
        let (w, h) = (WIDE as i32, TALL as i32);
        for back in [1, -1] {
            for i in 0..far.len() as i32 {
                let i = if back == 1 { i } else { far.len() as i32 - 1 - i };
                let (x, y, z) = (i % w, i / w % w, i / w / w);
                let mut best = far[i as usize];
                for (a, b, c, d) in &near {
                    let (x, y, z) = (x + a * back, y + b * back, z + c * back);
                    if (0..w).contains(&x) && (0..w).contains(&y) && (0..h).contains(&z) { best = best.min(far[at(x as usize, y as usize, z as usize)].saturating_add(*d)) }
                }
                far[i as usize] = best;
            }
        }
        Room { from, far, roof }
    }
    fn cell(&self, p: &V3) -> Option<[usize; 3]> {
        let c: V3 = std::array::from_fn(|i| ((p[i] - self.from[i]) / SIZE).floor());
        (c.iter().all(|c| *c >= 0.0) && c[0] < WIDE as f64 && c[1] < WIDE as f64 && c[2] < TALL as f64).then(|| c.map(|c| c as usize))
    }
    /// How far from something solid, in units; 0 outside what is known.
    fn gap(&self, p: &V3) -> f64 {
        self.cell(p).map_or(0.0, |[x, y, z]| f64::from(self.far[at(x, y, z)]) * SIZE / 3.0)
    }
    fn sky(&self, p: &V3) -> bool {
        self.cell(p).is_some_and(|[x, y, z]| self.roof[y * WIDE + x] < z as f64)
    }
    /// `to`, or `old` when that is too close to something: a line pulled straight does not go through a corner.
    fn keep(&self, old: V3, to: V3) -> V3 {
        let gap = self.gap(&to);
        if gap >= 28.0 || gap >= self.gap(&old) { to } else { old }
    }
    /// Away from what is solid.
    fn away(&self, p: &V3) -> V3 {
        let d: V3 = std::array::from_fn(|i| { let (mut a, mut b) = (*p, *p); a[i] += SIZE; b[i] -= SIZE; self.gap(&a) - self.gap(&b) });
        let l = len(&d);
        if l > 0.0 { d.map(|x| x / l) } else { d }
    }

    fn centre(&self, i: usize) -> V3 {
        let c = [i % WIDE, i / WIDE % WIDE, i / WIDE / WIDE];
        std::array::from_fn(|j| self.from[j] + (c[j] as f64 + 0.5) * SIZE)
    }

    fn trace(&self, best: &[(u32, u32)], mut i: usize, eye: V3) -> Vec<V3> {
        let mut way = vec![];
        while best[i].1 != u32::MAX {
            way.push(self.centre(i));
            i = best[i].1 as usize;
        }
        way.push(self.centre(i));
        way.push(eye);
        way
    }

    /// From my eyes, how each cell is best reached: the cost and the cell before it. Narrow places cost more. Goes two cells
    /// at a time, eight times faster, which still finds every opening the camera fits.
    fn flood(&self, eye: &V3) -> Option<Vec<(u32, u32)>> {
        let start = self.cell(eye)?;
        let start = at(start[0], start[1], start[2]);
        let mut best = vec![(u32::MAX, u32::MAX); self.far.len()];
        best[start].0 = 0;
        let mut queue = BinaryHeap::from([(std::cmp::Reverse(0u32), start as u32)]);
        while let Some((std::cmp::Reverse(cost), i)) = queue.pop() {
            if cost > best[i as usize].0 { continue }
            let (x, y, z) = ((i as usize % WIDE) as i32, (i as usize / WIDE % WIDE) as i32, (i as usize / WIDE / WIDE) as i32);
            for c in -1..=1 { for b in -1..=1 { for a in -1..=1i32 {
                let (u, v, w) = (x + 2 * a, y + 2 * b, z + 2 * c);
                if (a, b, c) == (0, 0, 0) || u < 0 || v < 0 || w < 0 || u >= WIDE as i32 || v >= WIDE as i32 || w >= TALL as i32 { continue }
                let n = at(u as usize, v as usize, w as usize);
                let far = f64::from(self.far[n].min(self.far[at((x + a) as usize, (y + b) as usize, (z + c) as usize)]));
                if far < 4.0 { continue }
                let cost = cost + (f64::from(a * a + b * b + c * c).sqrt() * 2.0 * SIZE * (1.0 + 12.0 / far)) as u32;
                if cost < best[n].0.min((LONGEST * 1.8) as u32) {
                    best[n] = (cost, i);
                    queue.push((std::cmp::Reverse(cost), n as u32));
                }
            } } }
        }
        Some(best)
    }
}

/// Use the same open cells as the dive, but start at the other player instead of the sky.
pub fn passage(walls: &Walls, start: V3, eye: V3, n: usize) -> Option<Vec<V3>> {
    let room = Room::new(walls, &eye);
    let best = room.flood(&eye)?;
    let mut near: Vec<_> = best.iter().enumerate().filter(|(_, b)| b.0 != u32::MAX)
        .map(|(i, _)| (len(&sub(&room.centre(i), &start)), i)).filter(|p| p.0 < 60.0).collect();
    near.sort_by(|a,b| a.0.total_cmp(&b.0));
    let (_, i) = near.into_iter().find(|&(_, i)| walls.clear(&start, &room.centre(i)))?;
    let mut line = room.trace(&best, i, eye);
    line.insert(0, start);
    let d = sub(&eye, &line[line.len()-3]);
    let ahead = d.map(|v| v / len(&d).max(1.0));
    let path = relax(&room, even(&line, POINTS), &ahead, 240);
    Some(even(&path, n))
}

// ---------- the way of the dive ----------

const POINTS: usize = 72; // of a way
const LONGEST: f64 = 1300.0;
const BEHIND: f64 = 40.0; // the end of it, in line with where I look

/// A way from the sky into my eyes, evenly spaced, and how good it is: less is better.
#[derive(Clone, Debug)]
pub struct Way { pub line: Vec<V3>, pub cost: f64 }

/// The best ways to `eye`, which looks along `ahead`, and whether there is only sky over it. `known`: whether somebody or a
/// grenade was ever over that place; elsewhere there may be scenery without collision.
pub fn ways(walls: &Walls, eye: &V3, ahead: &V3, known: impl Fn(&V3) -> bool) -> (bool, Vec<Way>) {
    let room = Room::new(walls, eye);
    let open = room.sky(eye);
    let Some(best) = room.flood(eye) else { return (open, vec![]) };
    let mut rough: Vec<(f64, Vec<V3>)> = vec![];
    // the cells the flood goes by: two at a time from mine
    let Some([x0, y0, z0]) = room.cell(eye).map(|c| c.map(|c| c % 2)) else { return (open, vec![]) };
    for z in [300.0, 380.0, 460.0, 540.0, 620.0].map(|h| ((h + UNDER) / SIZE) as usize / 2 * 2 + z0) {
        for y in (4 + y0..WIDE - 4).step_by(8) { for x in (4 + x0..WIDE - 4).step_by(8) {
            let i = at(x, y, z);
            let top = room.centre(i);
            if best[i].0 == u32::MAX || room.far[i] < 12 || !room.sky(&top) || (top[0] - eye[0]).hypot(top[1] - eye[1]) < 160.0 || !known(&top) { continue }
            let way = room.trace(&best, i, *eye);
            // how good it may be, from a few points, which straighten at once but may go through a wall
            let (all, turn, ..) = shape(&relax(&room, even(&way, 12), ahead, 40));
            rough.push((turn + (all - 900.0).abs() / 12.0, way));
        } }
    }
    rough.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut tried: Vec<Way> = vec![];
    for (_, way) in rough {
        if tried.len() == 48 { break }
        if tried.iter().any(|t| len(&sub(&t.line[0], &way[0])) < 90.0) { continue }
        let line = soften(&room, relax(&room, even(&relax(&room, even(&way, POINTS / 2), ahead, 500), POINTS), ahead, 300), ahead);
        tried.push(cost(&room, line, &known));
    }
    tried.retain(|w| w.cost.is_finite());
    tried.sort_by(|a, b| a.cost.total_cmp(&b.cost));
    // far enough from each other to be another choice, when there is smoke on one
    let mut keep: Vec<Way> = vec![];
    for w in tried {
        if keep.len() == 8 { break }
        if keep.iter().all(|k| len(&sub(&k.line[0], &w.line[0])) > 150.0) { keep.push(w) }
    }
    (open, keep)
}

/// The same line, in `n` points as far from each other.
pub fn even(line: &[V3], n: usize) -> Vec<V3> {
    let mut far = vec![0.0];
    for w in line.windows(2) { far.push(far[far.len() - 1] + len(&sub(&w[1], &w[0]))) }
    let all = far[far.len() - 1];
    let mut i = 0;
    (0..n).map(|k| {
        let x = all * k as f64 / (n - 1) as f64;
        while i + 2 < far.len() && far[i + 1] < x { i += 1 }
        lerp(line[i], line[i + 1], ((x - far[i]) / (far[i + 1] - far[i]).max(1e-9)).clamp(0.0, 1.0))
    }).collect()
}

/// Pulls the way as a flexible rod: as straight as the walls let it be, arriving the way I look.
fn relax(room: &Room, mut p: Vec<V3>, ahead: &V3, times: usize) -> Vec<V3> {
    let last = p.len() - 1;
    for round in 0..times {
        let step = len(&sub(&p[1], &p[0])).max(1.0);
        // the end comes straight from behind me, as far as there is room
        for k in 1..=((BEHIND / step) as usize).clamp(1, last - 1) {
            let want: V3 = std::array::from_fn(|i| p[last][i] - ahead[i] * step * k as f64);
            if room.gap(&want) < 16.0 { break }
            p[last - k] = lerp(p[last - k], want, 0.5);
        }
        let old = p.clone();
        for i in 1..last {
            let mid = lerp(old[i - 1], old[i + 1], 0.5);
            let bend: V3 = if i > 1 && i + 1 < last { std::array::from_fn(|c| (-old[i - 2][c] + 4.0 * old[i - 1][c] + 4.0 * old[i + 1][c] - old[i + 2][c]) / 6.0) } else { mid };
            let mut to = lerp(old[i], lerp(mid, bend, 0.55), 0.8);
            let gap = room.gap(&to);
            if gap < 64.0 {
                let away = room.away(&to);
                to = std::array::from_fn(|c| to[c] + away[c] * (64.0 - gap) * 0.06);
            }
            p[i] = room.keep(old[i], to);
        }
        if round % 10 == 9 { p = even(&p, last + 1) }
    }
    p
}

/// Rounds its corners, as if it went on straight past both ends.
fn soften(room: &Room, line: Vec<V3>, ahead: &V3) -> Vec<V3> {
    const PAST: usize = 24;
    let (last, step) = (line.len() - 1, len(&sub(&line[1], &line[0])));
    let back = sub(&line[0], &line[1]);
    let mut p: Vec<V3> = (1..=PAST).rev().map(|k| std::array::from_fn(|i| line[0][i] + back[i] * k as f64)).collect();
    p.extend(&line);
    p.extend((1..=PAST).map(|k| -> V3 { std::array::from_fn(|i| line[last][i] + ahead[i] * step * k as f64) }));
    for _ in 0..60 {
        let old = p.clone();
        for i in 1..p.len() - 1 { p[i] = room.keep(old[i], lerp(old[i], lerp(old[i - 1], old[i + 1], 0.5), 0.5)) }
    }
    let mut p = p[PAST..=PAST + last].to_vec();
    // rounding moved the end a little: brings it back, and what is before it less and less
    let off = sub(&line[last], &p[last]);
    for i in 0..=last {
        let k = (i as f64 / last as f64 * 2.0 - 1.0).max(0.0);
        p[i] = std::array::from_fn(|c| p[i][c] + off[c] * k * k * (3.0 - 2.0 * k));
    }
    even(&p, last + 1)
}

/// Of a line: its length, how much it turns in all and at the sharpest place (degrees, degrees a unit), and how much it climbs.
fn shape(line: &[V3]) -> (f64, f64, f64, f64) {
    let step: Vec<V3> = line.windows(2).map(|w| sub(&w[1], &w[0])).collect();
    let all: f64 = step.iter().map(len).sum();
    let turns: Vec<f64> = step.windows(2).map(|w| (dot(&w[0], &w[1]) / (len(&w[0]) * len(&w[1])).max(1e-9)).clamp(-1.0, 1.0).acos().to_degrees()).collect();
    (all, turns.iter().sum(), turns.windows(4).map(|w| w.iter().sum::<f64>()).fold(0.0, f64::max) / (4.0 * all / line.len() as f64), step.iter().map(|s| s[2].max(0.0)).sum())
}

/// Infinite for one that touches something, climbs or turns too much.
fn cost(room: &Room, line: Vec<V3>, known: &impl Fn(&V3) -> bool) -> Way {
    let n = line.len();
    let (all, turn, sharp, climb) = shape(&line);
    let bad = !(420.0..LONGEST).contains(&all) || turn > 170.0 || sharp > 0.8 || climb > 24.0;
    let (mut tight, mut out) = (0.0, 0.0);
    for p in line.windows(2).flat_map(|w| [0.0, 1.0, 2.0].map(|k| lerp(w[0], w[1], k / 3.0))) {
        let gap = room.gap(&p);
        if gap < 16.0 && len(&sub(&p, &line[n - 1])) > 24.0 { tight = f64::INFINITY }
        tight += (48.0 - gap).max(0.0) / n as f64;
        if !known(&p) { out += 1.0 }
    }
    Way { cost: if bad { f64::INFINITY } else { turn + 120.0 * sharp + climb * 2.0 + tight + out + (all - 900.0).abs() / 12.0 }, line }
}

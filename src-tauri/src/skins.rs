//! Skins of the recorded videos. Names and pictures come from the installed CS2 (pak01_*.vpk); the choices go to
//! DemoTools2.cfg, which DemoTools2 reads when the game opens.
use crate::config::{err, skins_dll, Res, Settings};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// What was chosen: "gun 7", "knife", "gloves", "t.agent" or "ct.agent" -> the rest of its line in DemoTools2.cfg.
pub type Picks = BTreeMap<String, String>;

const IMAGES: &str = "panorama/images/econ/";
const RADARS: &str = "panorama/images/overheadmaps/";

/// A map seen from above: the pixel of a place is ((X - x) / scale, (y - Y) / scale), in 1024 x 1024.
#[derive(Clone, Debug, Serialize, serde::Deserialize)]
pub struct Radar {
    image: String,
    x: f64,
    y: f64,
    scale: f64,
    lower: Option<(String, f64)>, // the picture of the floor below, with the same transform, and the height where it ends
}

fn radar(pak: &Pak, map: &str) -> Option<Radar> {
    let file = pak.files.keys().filter_map(|f| f.strip_prefix("resource/overviews/")?.strip_suffix(".txt"))
        .find(|f| crate::plan::map_name(f) == map && pak.files.contains_key(&format!("{RADARS}{f}_radar_psd.vtex_c")))?;
    let b = pak.read(&format!("resource/overviews/{file}.txt")).ok()?;
    let text = String::from_utf8_lossy(&b);
    let root = Node::parse(&text);
    let number = |key: &str| root.kids.first()?.1.get(key)?.text.trim().parse::<f64>().ok();
    Some(Radar { image: format!("http://skin.localhost/radar/{file}"), x: number("pos_x")?, y: number("pos_y")?, scale: number("scale")?,
        lower: root.kids.first()?.1.get("verticalsections").and_then(|v| v.get("lower")?.get("AltitudeMax")?.text.trim().parse().ok())
            .filter(|_| pak.files.contains_key(&format!("{RADARS}{file}_lower_radar_psd.vtex_c"))).map(|top| (format!("http://skin.localhost/radar/{file}_lower"), top)) })
}

#[derive(Serialize)]
pub struct Skin {
    paint: u32,
    name: String,
    en: String,
    rarity: String,
    wear: f64, // the least worn it gets
    image: String,
}

#[derive(Serialize)]
pub struct Item {
    def: u32,
    kind: &'static str,  // gun | knife | gloves
    group: String, // knife, gloves, pistol, rifle, sniperrifle, smg, shotgun, machinegun
    name: String,
    image: String,
    skins: Vec<Skin>,
}

#[derive(Serialize)]
pub struct Agent {
    model: String,
    name: String,
    rarity: String,
    image: String,
    ct: bool,
}

#[derive(Serialize)]
pub struct Catalog {
    items: Vec<Item>,
    agents: Vec<Agent>,
}

// ---------- the game's files ----------

/// pak01: an index (`_dir`) and numbered files with the contents.
pub(crate) struct Pak {
    base: PathBuf,
    index: Vec<u8>,
    pub(crate) files: HashMap<String, (u16, usize, usize, usize, usize)>, // archive, offset, length, preload offset and length
    pub(crate) data: usize, // where the contents kept in the index itself start
}

impl Pak {
    pub(crate) fn open(cs2: &Path) -> Res<Self> {
        let base = cs2.join(r"game\csgo");
        let b = std::fs::read(base.join("pak01_dir.vpk")).map_err(|e| t!("Could not read the files of CS2: {e}", "Não consegui ler os arquivos do CS2: {e}"))?;
        Self::index(base, b).ok_or(tr!("Could not understand the files of this version of CS2.", "Não entendi os arquivos desta versão do CS2.").into())
    }

    pub(crate) fn index(base: PathBuf, b: Vec<u8>) -> Option<Self> {
        let mut at = 28; // header, version 2
        let data = at + u32(&b, 8)?;
        let mut files = HashMap::new();
        let text = |at: &mut usize| {
            let end = *at + b.get(*at..)?.iter().position(|c| *c == 0)?;
            let s = String::from_utf8_lossy(&b[*at..end]).into_owned();
            *at = end + 1;
            Some(s)
        };
        loop {
            let ext = text(&mut at)?;
            if ext.is_empty() { break }
            loop {
                let dir = text(&mut at)?;
                if dir.is_empty() { break }
                loop {
                    let name = text(&mut at)?;
                    if name.is_empty() { break }
                    let preload = u16(&b, at + 4)?;
                    files.insert(format!("{dir}/{name}.{ext}"), (u16(&b, at + 6)? as u16, u32(&b, at + 8)?, u32(&b, at + 12)?, at + 18, preload));
                    at += 18 + preload;
                }
            }
        }
        Some(Self { base, index: b, files, data })
    }

    pub(crate) fn read(&self, name: &str) -> Res<Vec<u8>> {
        let &(archive, offset, len, pre, pre_len) = self.files.get(name).ok_or_else(|| t!("{name} is not in CS2.", "{name} não está no CS2."))?;
        let mut out = self.index.get(pre..pre + pre_len).unwrap_or_default().to_vec();
        if archive == 0x7fff {
            out.extend(self.index.get(self.data + offset..self.data + offset + len).unwrap_or_default());
        } else {
            let mut f = std::fs::File::open(self.base.join(format!("pak01_{archive:03}.vpk"))).map_err(err)?;
            f.seek(SeekFrom::Start(offset as u64)).map_err(err)?;
            f.take(len as u64).read_to_end(&mut out).map_err(err)?;
        }
        Ok(out)
    }
}

pub(crate) fn u16(b: &[u8], at: usize) -> Option<usize> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?) as usize)
}

pub(crate) fn u32(b: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?) as usize)
}

/// Valve's text format: `"key" "value"` or `"key" { … }`. Keys repeat.
#[derive(Default)]
struct Node<'a> {
    text: &'a str,
    kids: Vec<(&'a str, Node<'a>)>,
}

impl<'a> Node<'a> {
    fn parse(text: &'a str) -> Self {
        let (mut stack, mut key) = (vec![("", Node::default())], None);
        let mut rest = text;
        while let Some(at) = rest.find(['"', '{', '}', '/']) {
            let (c, after) = (rest.as_bytes()[at], &rest[at + 1..]);
            rest = after;
            match c {
                b'"' => {
                    let mut end = 0;
                    while let Some(n) = after[end..].find(['"', '\\']) {
                        end += n;
                        if after.as_bytes()[end] == b'"' { break }
                        end += 1 + after[end + 1..].chars().next().map_or(0, char::len_utf8); // \" does not end it
                    }
                    let word = &after[..end];
                    rest = after.get(end + 1..).unwrap_or_default();
                    match key.take() {
                        Some(k) => stack.last_mut().unwrap().1.kids.push((k, Node { text: word, kids: vec![] })),
                        None => key = Some(word),
                    }
                }
                b'{' => stack.push((key.take().unwrap_or_default(), Node::default())),
                b'}' if stack.len() > 1 => {
                    let done = stack.pop().unwrap();
                    stack.last_mut().unwrap().1.kids.push(done);
                }
                b'/' if after.starts_with('/') => rest = after.find('\n').map_or("", |n| &after[n..]),
                _ => {}
            }
        }
        stack.swap_remove(0).1
    }

    fn get(&self, key: &str) -> Option<&Node<'a>> {
        self.kids.iter().find(|k| k.0.eq_ignore_ascii_case(key)).map(|k| &k.1)
    }

    /// Everything inside the blocks called `key`.
    fn all<'b>(&'b self, key: &'b str) -> impl Iterator<Item = &'b (&'a str, Node<'a>)> {
        self.kids.iter().filter(move |k| k.0 == key).flat_map(|k| &k.1.kids)
    }
}

/// Names by their key, in lower case.
fn names(pak: &Pak, lang: &str) -> Res<HashMap<String, String>> {
    let b = pak.read(&format!("resource/csgo_{lang}.txt"))?;
    let text = String::from_utf8_lossy(&b);
    let root = Node::parse(&text);
    let tokens = root.get("lang").and_then(|l| l.get("Tokens")).ok_or(tr!("Could not find the names of the skins in CS2.", "Não achei os nomes das skins no CS2."))?;
    Ok(tokens.kids.iter().map(|(k, v)| (k.to_lowercase(), v.text.replace("\\\"", "\""))).collect())
}

fn catalog(pak: &Pak) -> Res<Catalog> {
    let (mine, en) = (names(pak, if crate::lang::pt() { "brazilian" } else { "english" })?, names(pak, "english")?);
    let b = pak.read("scripts/items/items_game.txt")?;
    let text = String::from_utf8_lossy(&b);
    let root = Node::parse(&text);
    let game = root.get("items_game").ok_or(tr!("Could not find the list of skins in CS2.", "Não achei a lista de skins no CS2."))?;
    let name = |from: &HashMap<String, String>, key: &str| from.get(&key.trim_start_matches('#').to_lowercase()).cloned().unwrap_or_default();

    let prefabs: HashMap<&str, &Node> = game.all("prefabs").map(|(k, v)| (*k, v)).collect();
    fn inherited<'a>(n: &Node<'a>, key: &str, prefabs: &HashMap<&str, &Node<'a>>) -> &'a str {
        match n.get(key) {
            Some(v) => v.text,
            None => n.get("prefab").map_or("", |p| p.text).split(' ').filter_map(|p| prefabs.get(p))
                .map(|p| inherited(p, key, prefabs)).find(|v| !v.is_empty()).unwrap_or(""),
        }
    }
    // the files' names are in lower case
    let rarity: HashMap<String, &str> = game.all("paint_kits_rarity").map(|(k, v)| (k.to_lowercase(), v.text)).collect();
    let paints: HashMap<String, (u32, &Node)> = game.all("paint_kits")
        .filter_map(|(id, v)| Some((v.get("name")?.text.to_lowercase(), (id.parse().ok()?, v)))).collect();

    let (mut items, mut agents) = (vec![], vec![]);
    for (def, n) in game.all("items") {
        let (Ok(def), file) = (def.parse::<u32>(), n.get("name").map_or("", |x| x.text)) else { continue };
        if file.starts_with("customplayer_") {
            let model = inherited(n, "model_player", &prefabs);
            let path = format!("{}_png", inherited(n, "image_inventory", &prefabs).trim_start_matches("econ/"));
            let name = name(&mine, inherited(n, "item_name", &prefabs));
            if n.get("prefab").is_some_and(|p| p.text == "customplayertradable") && !name.is_empty() && pak.files.contains_key(&format!("{IMAGES}{path}.vtex_c")) {
                let rarity = inherited(n, "item_rarity", &prefabs).into();
                agents.push(Agent { model: model.into(), name, rarity, image: path, ct: file.starts_with("customplayer_ctm") });
            }
            continue;
        }
        let kind = inherited(n, "item_type_name", &prefabs).to_lowercase();
        let (kind, group) = match kind.trim_start_matches("#csgo_type_") {
            "knife" => ("knife", "knife"),
            "hands" | "#type_hands" => ("gloves", "gloves"),
            g @ ("pistol" | "rifle" | "sniperrifle" | "smg" | "shotgun" | "machinegun") => ("gun", g),
            _ => continue,
        };
        let image = match kind { "gloves" => String::new(), _ => format!("weapons/base_weapons/{file}_png") };
        items.push((file.to_string(), Item { def, kind, group: group.into(), name: name(&mine, inherited(n, "item_name", &prefabs)), image, skins: vec![] }));
    }
    items.sort_by_key(|i| std::cmp::Reverse(i.0.len())); // weapon_m4a1_silencer before weapon_m4a1
    let folder = format!("{IMAGES}default_generated/");
    for path in pak.files.keys() {
        let Some(file) = path.strip_prefix(&folder).and_then(|p| p.strip_suffix("_light_png.vtex_c")) else { continue };
        let Some((paint, item)) = items.iter_mut().find_map(|(n, i)| Some((file.strip_prefix(n.as_str())?.strip_prefix('_')?, i))) else { continue };
        let Some((id, kit)) = paints.get(paint) else { continue };
        let tag = kit.get("description_tag").map_or("", |t| t.text);
        let number = |key: &str, or: f64| kit.get(key).and_then(|v| v.text.parse().ok()).unwrap_or(or);
        let (least, most) = (number("wear_remap_min", 0.06), number("wear_remap_max", 0.8));
        item.skins.push(Skin {
            paint: *id, name: name(&mine, tag), en: name(&en, tag), rarity: rarity.get(paint).copied().unwrap_or("common").into(),
            wear: (least + 0.01).min(most), image: format!("default_generated/{file}_light_png"),
        });
    }
    let worth = |r: &str| ["contraband", "immortal", "ancient", "legendary", "mythical", "rare", "uncommon"].iter().position(|x| *x == r).unwrap_or(9);
    let mut items: Vec<Item> = items.into_iter().map(|i| i.1).filter(|i| !i.skins.is_empty()).collect();
    for i in &mut items {
        i.skins.sort_by(|a, b| (worth(&a.rarity), &a.name, a.paint).cmp(&(worth(&b.rarity), &b.name, b.paint)));
    }
    items.sort_by_key(|i| i.def);
    agents.sort_by(|a, b| (worth(&a.rarity), &a.name).cmp(&(worth(&b.rarity), &b.name)));
    if items.is_empty() {
        return Err(tr!("Could not find the skins in this version of CS2.", "Não achei as skins nesta versão do CS2.").into());
    }
    Ok(Catalog { items, agents })
}

// ---------- pictures ----------

/// One block of LZ4.
fn lz4(b: &[u8], size: usize) -> Option<Vec<u8>> {
    let (mut out, mut at) = (Vec::with_capacity(size), 0);
    let long = |first: usize, at: &mut usize| {
        let mut n = first;
        while n >= 15 {
            let x = *b.get(*at)?;
            *at += 1;
            n += x as usize;
            if x != 255 { break }
        }
        Some(n)
    };
    while at < b.len() {
        let token = b[at] as usize;
        at += 1;
        let n = long(token >> 4, &mut at)?;
        out.extend(b.get(at..at + n)?);
        at += n;
        if at >= b.len() { break }
        let back = u16(b, at)?;
        at += 2;
        let n = long(token & 15, &mut at)? + 4;
        let from = out.len().checked_sub(back).filter(|_| back > 0)?;
        if out.len() + n > size { return None }
        (from..from + n).for_each(|i| out.push(out[i]));
    }
    (out.len() == size).then_some(out)
}

/// The pictures of skins are compiled textures: BGRA, packed, the full size last.
fn decode(b: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let mut entry = 8 + u32(b, 8)?;
    let data = loop {
        if b.get(entry..entry + 4)? == b"DATA" { break entry + 4 + u32(b, entry + 4)? }
        entry += 12;
    };
    let (w, h, format) = (u16(b, data + 20)?, u16(b, data + 22)?, b.get(data + 26)?);
    let mut extra = data + 32 + u32(b, data + 28 + 4)?;
    let size = w * h * 4;
    if *format != 28 { return None }
    let mut packed = b.len().checked_sub(size).and_then(|at| b.get(at..));
    for _ in 0..u32(b, data + 36)? {
        if u32(b, extra)? == 4 {
            let at = extra + 4 + u32(b, extra + 4)?;
            let largest = u32(b, at + 4 + u32(b, at + 4)?)?; // the sizes, the full picture first
            packed = b.get(b.len().checked_sub(largest)?..);
        }
        extra += 12;
    }
    let packed = packed?;
    let mut px = if packed.len() == size { packed.to_vec() } else { lz4(packed, size)? };
    px.chunks_exact_mut(4).for_each(|p| p.swap(0, 2));
    Some((w as u32, h as u32, px))
}

fn png(b: &[u8]) -> Option<Vec<u8>> {
    let (w, h, px) = decode(b)?;
    let mut out = vec![];
    let mut e = png::Encoder::new(&mut out, w, h);
    e.set_color(png::ColorType::Rgba);
    e.set_compression(png::Compression::Fast);
    e.write_header().ok()?.write_image_data(&px).ok()?;
    Some(out)
}

/// The game's files, opened once.
#[derive(Default)]
pub struct Skins(Mutex<Option<Arc<(Pak, Catalog)>>>);

impl Skins {
    fn open(&self) -> Res<Arc<(Pak, Catalog)>> {
        let mut me = self.0.lock().unwrap();
        if me.is_none() {
            let pak = Pak::open(&crate::steam::find_cs2(&Settings::load().cs2_dir)?)?;
            let catalog = catalog(&pak)?;
            *me = Some(Arc::new((pak, catalog)));
        }
        Ok(me.clone().unwrap())
    }

    /// The names are read again, in the language of now.
    pub fn forget(&self) {
        *self.0.lock().unwrap() = None;
    }

    pub fn catalog(&self) -> Res<serde_json::Value> {
        serde_json::to_value(&self.open()?.1).map_err(err)
    }

    /// The map seen from above. `map`: its name as the app shows it. None: CS2 has no picture of it.
    pub fn radar(&self, map: &str) -> Res<Option<Radar>> {
        Ok(radar(&self.open()?.0, map))
    }

    pub fn image(&self, path: &str) -> Res<Vec<u8>> {
        let game = self.open()?;
        let file = path.strip_prefix("radar/").map_or_else(|| format!("{IMAGES}{path}.vtex_c"), |m| format!("{RADARS}{m}_radar_psd.vtex_c"));
        png(&game.0.read(&file)?).ok_or_else(|| t!("Could not understand the image {path}.", "Não entendi a imagem {path}."))
    }
}

// ---------- the choices ----------

fn cfg() -> Option<PathBuf> {
    skins_dll().map(|d| d.with_file_name("DemoTools2.cfg"))
}

fn parse(text: &str) -> Picks {
    text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with(['#', '/'])).filter_map(|l| {
        let (what, rest) = l.split_once(' ')?;
        match what.rsplit('.').next()? {
            "gun" => rest.split_once(' ').map(|(def, rest)| (format!("{what} {def}"), rest.to_string())),
            "knife" | "gloves" | "agent" => Some((what.to_string(), rest.to_string())),
            _ => None,
        }
    }).collect()
}

/// The user's choices; until the first one, those that came with the app.
pub fn picks(s: &Settings) -> Picks {
    s.skins.clone().unwrap_or_else(|| cfg().and_then(|f| std::fs::read_to_string(f).ok()).map(|t| parse(&t)).unwrap_or_default())
}

/// Part of the name of a clip: one recorded with other skins is not used again.
pub fn tag(s: &Settings) -> String {
    let Some(p) = &s.skins else { return String::new() };
    let mut h = DefaultHasher::new();
    p.hash(&mut h);
    format!("_s{:04x}", h.finish() as u16)
}

/// Gives the choices to DemoTools2, for `steamid`.
pub fn write(s: &Settings, steamid: &str, name: &str) -> Res<()> {
    let (Some(p), Some(file)) = (&s.skins, cfg()) else { return Ok(()) };
    let lines: String = p.iter().map(|(k, v)| format!("{k} {v}\n")).collect();
    crate::config::write_atomic(&file, &format!("player {steamid} {}\n{lines}", name.replace(['\r', '\n'], " ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choices() {
        let p = parse("# x\nplayer 76561190000000000 Me\nknife 515 paint=619 wear=0.01\ngun 7 paint=675 wear=0.01\nct.agent agents/a.vmdl\n");
        assert_eq!((p["gun 7"].as_str(), p["knife"].as_str(), p["ct.agent"].as_str(), p.len()), ("paint=675 wear=0.01", "515 paint=619 wear=0.01", "agents/a.vmdl", 3));
        let (none, one) = (Settings::default(), Settings { skins: Some(p), ..Default::default() });
        assert!(tag(&none).is_empty() && tag(&one).len() == 6 && tag(&one) != tag(&Settings { skins: Some(Picks::new()), ..Default::default() }));
        assert_eq!(lz4(&[0x21, b'a', b'b', 2, 0, 0x10, b'c'], 8).unwrap(), b"abababac"[..7].iter().chain(b"c").copied().collect::<Vec<_>>());
        assert!(lz4(&[0x21, b'a', b'b', 9, 0], 8).is_none());
        let n = Node::parse("\"a\" // c\n{ \"b\" \"x \\\"y\\\"\" \"c\" { \"d\" \"1\" } }");
        assert_eq!((n.get("a").unwrap().get("B").unwrap().text, n.get("a").unwrap().get("c").unwrap().get("d").unwrap().text), ("x \\\"y\\\"", "1"));
    }

    /// Against the CS2 installed here.
    #[test]
    fn reads_the_game() {
        let Ok(cs2) = crate::steam::find_cs2("") else { return };
        let pak = Pak::open(&cs2).unwrap();
        let c = catalog(&pak).unwrap();
        let ak = c.items.iter().find(|i| i.def == 7).unwrap();
        let skin = ak.skins.iter().find(|s| s.paint == 675).unwrap();
        assert_eq!((ak.name.as_str(), ak.group.as_str(), skin.en.as_str()), ("AK-47", "rifle", "The Empress"));
        assert!(png(&pak.read(&format!("{IMAGES}{}.vtex_c", skin.image)).unwrap()).is_some());
        for map in ["Mirage", "Dust2", "Inferno", "Nuke", "Ancient", "Anubis", "Overpass", "Train", "Vertigo", "Cache", "Office"] {
            let r = radar(&pak, map).unwrap();
            let file = r.image.rsplit('/').next().unwrap();
            let (w, h, _) = decode(&pak.read(&format!("{RADARS}{file}_radar_psd.vtex_c")).unwrap()).unwrap();
            assert!((w, h) == (1024, 1024) && (1.0..15.0).contains(&r.scale) && r.x < 0.0 && r.y > 0.0, "{map} {r:?}");
        }
        assert!(radar(&pak, "Some Workshop Map").is_none());
        for (kind, n) in [("gun", 33), ("knife", 19), ("gloves", 7)] {
            let all: Vec<_> = c.items.iter().filter(|i| i.kind == kind).collect();
            eprintln!("{kind}: {:?}", all.iter().map(|i| (&i.name, i.def, i.skins.len())).collect::<Vec<_>>());
            assert!(all.len() >= n && all.iter().all(|i| !i.name.is_empty() && i.skins.iter().all(|s| !s.name.is_empty())), "{kind}");
        }
        assert!(c.agents.iter().filter(|a| a.ct).count() > 20 && c.agents.iter().filter(|a| !a.ct).count() > 20);
    }
}

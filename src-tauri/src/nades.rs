//! Public lineup index. Only the user's cache contains third-party data.
use crate::config::{app_dir, err, write_atomic, Res};
use serde_json::{json, Value};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU32, Ordering},
        Mutex, MutexGuard, TryLockError,
    },
    time::{Duration, Instant},
};

const SITE: &str = "https://csnades.gg/";
const MEDIA: &str = "https://assets.csnades.gg/nades/";
static NETWORK: Mutex<Net> = Mutex::new(Net { last: None, refused: None });
static STOP: AtomicU32 = AtomicU32::new(0);

/// When the last request ended, and when the site last said no: nothing is asked for a while after that.
struct Net { last: Option<Instant>, refused: Option<Instant> }
const REST: Duration = Duration::from_secs(300);

fn folder() -> Res<PathBuf> {
    let dir = app_dir().join("nades");
    fs::create_dir_all(&dir).map_err(err)?;
    Ok(dir)
}

#[tauri::command]
pub fn nade_cancel(token: u32) {
    if token != 0 {
        STOP.store(token, Ordering::Relaxed);
    }
}

fn check(token: u32) -> Res<()> {
    if token != 0 && STOP.load(Ordering::Relaxed) == token {
        return Err(tr!("Download stopped.", "Download interrompido.").into());
    }
    Ok(())
}

// Only network misses wait in line. Check the cache again inside the lock:
// another caller might have completed this exact download in the meantime.
fn network(token: u32) -> Res<MutexGuard<'static, Net>> {
    loop {
        check(token)?;
        match NETWORK.try_lock() {
            Ok(guard) => return Ok(guard),
            Err(TryLockError::Poisoned(e)) => return Ok(e.into_inner()),
            Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(50)),
        }
    }
}

fn url_ok(url: &str) -> bool {
    (url.starts_with(SITE) || url.starts_with(MEDIA))
        && !url.contains("..")
        && url
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b":/_.-()".contains(&c))
}

// Stream to a temporary file in the destination directory. A curl failure,
// disk error or cancellation can never leave a partial file under its final name.
fn request(
    net: &mut Net,
    url: &str,
    limit: u64,
    token: u32,
) -> Res<tempfile::NamedTempFile> {
    if !url_ok(url) {
        return Err(tr!("Invalid lineup URL", "Link de jogada inválido").into());
    }
    if net.refused.is_some_and(|t| t.elapsed() < REST) {
        return Err(refusal());
    }
    while net.last.is_some_and(|t| t.elapsed() < Duration::from_secs(1)) {
        check(token)?;
        std::thread::sleep(Duration::from_millis(50));
    }
    check(token)?;
    let file = tempfile::NamedTempFile::new_in(folder()?).map_err(err)?;
    let mut child = crate::post::command(Path::new("curl.exe"))
        .args([
            "-q",
            "-fs",
            "-w",
            "%{stderr}%{http_code}",
            "--connect-timeout",
            "12",
            "--max-time",
            "60",
            "--max-filesize",
            &limit.to_string(),
            url,
        ])
        .stdout(file.reopen().map_err(err)?)
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(err)?;
    let result = loop {
        if let Err(e) = check(token) {
            break Err(e);
        }
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Err(e) => break Err(err(e)),
            Ok(None) => std::thread::sleep(Duration::from_millis(60)),
        }
    };
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    net.last = Some(Instant::now());
    let status = result?;
    let mut code = String::new();
    let _ = child.stderr.take().map(|mut e| e.read_to_string(&mut code));
    if matches!(code.as_str(), "403" | "429") {
        net.refused = net.last;
        return Err(refusal());
    }
    if status.code() == Some(23) {
        return Err(tr!(
            "Could not save the download. Check your free disk space.",
            "Falha ao salvar o download. Confira o espaço em disco."
        )
        .into());
    }
    let size = file.as_file().metadata().map_err(err)?.len();
    if !status.success() || size == 0 || size > limit {
        return Err(tr!(
            "Could not download from CSNADES.gg.",
            "Falha no download do CSNADES.gg."
        )
        .into());
    }
    Ok(file)
}

fn refusal() -> String {
    tr!("CSNADES.gg refused the request. Try again in a few minutes.", "O CSNADES.gg recusou o pedido. Tente de novo em alguns minutos.").into()
}

fn page(net: &mut Net, url: &str, token: u32) -> Res<String> {
    let file = request(net, url, 8_000_000, token)?;
    let text = fs::read_to_string(file.path()).map_err(err)?;
    if text.contains("Just a moment...") || text.contains("cf-chl-") {
        net.refused = net.last;
        return Err(refusal());
    }
    Ok(text)
}

fn read_text(path: &Path, limit: u64) -> Option<String> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() > limit {
        return None;
    }
    fs::read_to_string(path).ok()
}

fn cached_catalog<T>(
    path: &Path,
    refresh: bool,
    parse: impl Fn(&str) -> Option<T>,
    fetch: impl FnOnce(&mut Net) -> Res<String>,
) -> Res<T> {
    let cached = || read_text(path, 8_000_000).and_then(|s| parse(&s));
    if !refresh {
        if let Some(data) = cached() {
            return Ok(data);
        }
    }
    let mut lock = network(0)?;
    if !refresh {
        if let Some(data) = cached() {
            return Ok(data);
        }
    }
    let text = fetch(&mut lock)?;
    let parsed = parse(&text).ok_or(tr!(
        "Invalid CSNADES.gg catalog",
        "Catálogo do CSNADES.gg inválido"
    ))?;
    write_atomic(path, text)?;
    Ok(parsed)
}

// Accept only the lineup paths in the public sitemap, including community embeds.
fn index(xml: &str) -> Vec<(&str, &str, &str, bool)> {
    xml.split("<loc>https://csnades.gg/")
        .skip(1)
        .filter_map(|part| {
            let path = part.split_once("</loc>")?.0;
            let (map, tail) = path.split_once('/')?;
            if matches!(map, "thera" | "mills" | "jura" | "grail" | "italy" | "contact" | "office") {
                return None;
            }
            let (tail, community) = tail
                .strip_prefix("community/")
                .map_or((tail, false), |s| (s, true));
            let (group, slug) = tail.split_once('/')?;
            if !matches!(
                group,
                "smokes" | "molotovs" | "flashbangs" | "hegrenades" | "combinations"
            ) || map.is_empty()
                || !map.bytes().all(|b| b.is_ascii_alphanumeric())
                || slug.is_empty()
                || slug.contains("..")
                || !slug
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.()".contains(&b))
            {
                return None;
            }
            Some((map, group, slug, community))
        })
        .collect()
}

fn sitemap(dir: &Path, refresh: bool) -> Res<String> {
    cached_catalog(
        &dir.join("site.xml"),
        refresh,
        |s| (s.contains("</urlset>") && !index(s).is_empty()).then(|| s.to_string()),
        |net| page(net, &format!("{SITE}sitemap.xml"), 0),
    )
}

#[tauri::command]
pub async fn nade_maps(refresh: bool) -> Res<Vec<Value>> {
    tauri::async_runtime::spawn_blocking(move || {
        let text = sitemap(&folder()?, refresh)?;
        let mut maps = std::collections::BTreeMap::<&str, usize>::new();
        for r in index(&text) {
            *maps.entry(r.0).or_default() += 1;
        }
        Ok(maps.into_iter().map(|(name, count)| json!({"name":name, "count":count})).collect())
    })
    .await
    .map_err(err)?
}

/// The texts the page of the site carries its data in.
fn chunks(html: &str) -> impl Iterator<Item = String> + '_ {
    html.split("self.__next_f.push([1,").skip(1).filter_map(|part| {
        serde_json::Deserializer::from_str(part)
            .into_iter::<String>()
            .next()?
            .ok()
    })
}

/// The radar of each floor of a map, where the places of the lineups are thousandths of the picture.
fn parse_radars(html: &str) -> Option<Vec<Value>> {
    let own = |url: &&str| {
        url.strip_prefix("https://assets.csnades.gg/").is_some_and(|file| {
            file.ends_with(".webp") && file.split('/').all(|part| slug_ok(part.trim_end_matches(".webp")))
        })
    };
    let all = chunks(html).find_map(|data| {
        let (_, list) = data.split_once("\"radars\":")?;
        serde_json::Deserializer::from_str(list).into_iter::<Vec<Value>>().next()?.ok()
    })?;
    let radars: Vec<_> = all.iter().filter(|r| r["type"] == "game").filter_map(|r| {
        let (url, w, h) = (r["image"]["url"].as_str().filter(own)?, r["image"]["width"].as_f64()?, r["image"]["height"].as_f64()?);
        (w > 0.0 && h > 0.0).then(|| json!({"image":url, "ratio":w / h, "level":r["level"].as_u64().unwrap_or(1)}))
    }).collect();
    (!radars.is_empty()).then_some(radars)
}

#[tauri::command]
pub async fn nade_radars(map: String) -> Res<Vec<Value>> {
    tauri::async_runtime::spawn_blocking(move || {
        let dir = folder()?;
        if !index(&sitemap(&dir, false)?).iter().any(|r| r.0 == map) {
            return Err(tr!("Unknown map", "Mapa desconhecido").into());
        }
        cached_catalog(
            &dir.join(format!("{map}-radar.json")),
            false,
            |s| serde_json::from_str::<Vec<Value>>(s).ok().filter(|r| !r.is_empty()),
            |net| {
                let radars = map_page(net, &dir, &map)?.0
                    .ok_or(tr!("This map has no radar on the site.", "Este mapa não tem radar no site."))?;
                serde_json::to_string(&radars).map_err(err)
            },
        )
    })
    .await
    .map_err(err)?
}

fn parse_group(html: &str) -> Res<Vec<Value>> {
    for data in chunks(html) {
        if let Some((_, list)) = data.split_once("\"nades\":[{\"id\":") {
            let json = format!("[{{\"id\":{list}");
            return serde_json::Deserializer::from_str(&json)
                .into_iter::<Vec<Value>>()
                .next()
                .ok_or(tr!("Empty list", "Lista vazia"))?
                .map_err(err);
        }
    }
    Err(tr!(
        "Missing CSNADES.gg list",
        "Lista do CSNADES.gg não encontrada"
    )
    .into())
}

/// The page of a map has its radars and its smokes: one request keeps both.
fn map_page(net: &mut Net, dir: &Path, map: &str) -> Res<(Option<Vec<Value>>, Res<Vec<Value>>)> {
    let html = page(net, &format!("{SITE}{map}"), 0)?;
    keep_page(dir, map, &html)
}

fn keep_page(dir: &Path, map: &str, html: &str) -> Res<(Option<Vec<Value>>, Res<Vec<Value>>)> {
    let (radars, smokes) = (parse_radars(html), parse_group(html));
    let keep = |name: &str, list: &Vec<Value>| write_atomic(&dir.join(format!("{map}-{name}.json")), serde_json::to_vec(list).map_err(err)?);
    if let Some(r) = &radars { keep("radar", r)? }
    if let Some(s) = smokes.as_ref().ok().filter(|s| lineups(s)) { keep("smokes", s)? }
    Ok((radars, smokes))
}

fn lineups(rows: &[Value]) -> bool {
    !rows.is_empty() && rows.iter().all(|r| ["id", "slug"].iter().all(|&k| r[k].as_str().is_some_and(slug_ok)))
}

fn read_group(s: &str) -> Option<Vec<Value>> {
    serde_json::from_str(s).ok().filter(|rows: &Vec<Value>| lineups(rows))
}

fn kept(dir: &Path, map: &str, kind: &str) -> Vec<Value> {
    read_text(&dir.join(format!("{map}-{kind}.json")), 8_000_000).and_then(|s| read_group(&s)).unwrap_or_default()
}

fn group(dir: &Path, map: &str, kind: &str, refresh: bool) -> Res<Vec<Value>> {
    let path = dir.join(format!("{map}-{kind}.json"));
    cached_catalog(
        &path,
        refresh,
        read_group,
        |net| {
            let rows = if kind == "smokes" { map_page(net, dir, map)?.1? } else { parse_group(&page(net, &format!("{SITE}{map}/{kind}"), 0)?)? };
            serde_json::to_string(&rows).map_err(err)
        },
    )
}

fn slug_ok(s: &str) -> bool {
    !s.is_empty()
        && s.len() < 140
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
}

/// `quality`: hq is 1440p, lq 1080p.
fn media_urls<'a>(row: &'a Value, quality: &str) -> Vec<&'a str> {
    ["webm", "mp4"]
        .into_iter()
        .filter_map(|format| {
            let field = if quality == "hq" { "videoHq" } else { "videoLq" };
            let url = row["assets"][field][format].as_str()?;
            let (asset, file) = url.strip_prefix(MEDIA)?.split_once('/')?;
            (slug_ok(asset) && file == format!("{quality}.{format}")).then_some(url)
        })
        .collect()
}

#[tauri::command]
pub async fn nade_list(map: String, refresh: bool) -> Res<Value> {
    tauri::async_runtime::spawn_blocking(move || load_list(&folder()?, &map, refresh).map(|(list, problem)| json!({"list":list, "problem":problem})))
        .await
        .map_err(err)?
}

/// What there is of a map and, if a part of it did not come, why: that part is the one from before, or left out.
fn load_list(dir: &Path, map: &str, refresh: bool) -> Res<(Vec<Value>, Option<String>)> {
    let mut problem = None;
    let text = match sitemap(dir, refresh) {
        Err(e) if refresh => { problem = Some(e); sitemap(dir, false)? }
        text => text?,
    };
    // After the first failure nothing else is asked of the site.
    let result = lineups_of(&text, map, |k| match if problem.is_none() { group(dir, map, k, refresh) } else { Err(String::new()) } {
        Ok(rows) => rows,
        Err(e) => {
            problem.get_or_insert(e);
            kept(dir, map, k)
        }
    })?;
    match problem {
        Some(e) if result.is_empty() => Err(e),
        problem => Ok((result, problem)),
    }
}

fn lineups_of(text: &str, map: &str, mut rows: impl FnMut(&str) -> Vec<Value>) -> Res<Vec<Value>> {
    let mut result = vec![];
    let mut groups = std::collections::HashSet::new();
    for (m, k, s, online) in index(text).into_iter().filter(|r| r.0 == map) {
        let kind = k.trim_end_matches('s');
        if online {
            let (id, label) = s.split_once('-').unwrap_or((s, s));
            let id = format!("community_{id}");
            result.push(json!({
                "id":id, "map":map, "name":label.replace('-', " "), "kind":kind,
                "side":"unknown", "technique":"", "movement":"",
                "videos":[],
                "source":format!("{SITE}{m}/community/{k}/{s}")
            }));
        } else if groups.insert(k) {
            for row in rows(k) {
                let id = row["id"]
                    .as_str()
                    .ok_or(tr!("Missing ID", "Identificador ausente"))?;
                let slug = row["slug"]
                    .as_str()
                    .ok_or(tr!("Missing slug", "Endereço ausente"))?;
                if !slug_ok(id) || !slug_ok(slug) {
                    return Err(tr!("Invalid lineup", "Jogada inválida").into());
                }
                let name = match (row["titleTo"].as_str(), row["titleFrom"].as_str()) {
                    (Some(to), Some(from)) => format!("{from} → {to}"),
                    _ => slug.replace('-', " "),
                };
                let side = match row["team"].as_str() {
                    Some("any") => "both",
                    Some(v) => v,
                    None => "unknown",
                };
                result.push(json!({
                    "id":id, "map":map, "kind":kind, "name":name, "side":side,
                    "technique":row["technique"].as_str().unwrap_or(""),
                    "movement":row["movement"].as_str().unwrap_or(""),
                    "from":row["throwFrom"], "to":row["throwTo"],
                    "targets":row["subNades"].as_array().map(|parts| parts.iter()
                        .filter_map(|part| part.get("throwTo").filter(|p| p.is_object())).collect::<Vec<_>>()),
                    "from_name":row["titleFrom"], "to_name":row["titleTo"],
                    "source":format!("{SITE}{m}/{k}/{slug}"),
                    "videos":media_urls(&row, "hq"), "light":media_urls(&row, "lq")
                }));
            }
        }
    }
    Ok(result)
}

/// Of the list on screen, so only what is kept: a kind that did not come is not asked for again at each click.
fn find(dir: &Path, map: &str, id: &str) -> Res<Value> {
    lineups_of(&sitemap(dir, false)?, map, |k| kept(dir, map, k))?
        .into_iter()
        .find(|n| n["id"] == id)
        .ok_or_else(|| tr!("Unknown lineup", "Jogada desconhecida").into())
}

#[tauri::command]
pub async fn nade_source(map: String, id: String) -> Res<()> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::win::browse(
            find(&folder()?, &map, &id)?["source"]
                .as_str()
                .ok_or(tr!("Unknown page", "Página desconhecida"))?,
        )
    })
    .await
    .map_err(err)?
}

fn cached_details(info: &Path) -> Option<Value> {
    let json: Value = serde_json::from_str(&read_text(info, 64_000)?).ok()?;
    let pos = json.get("position")?;
    let flight = json.get("flight")?;
    if !pos.is_null() {
        let cmd = pos.as_str()?;
        if !valid_cmd(cmd) {
            return None;
        }
    }
    if !flight.is_null() && !(0.0..=300.0).contains(&flight.as_f64()?) {
        return None;
    }
    Some(json!({"position":pos,"flight":flight}))
}

fn valid_cmd(cmd: &str) -> bool {
    let Some((pos, ang)) = cmd.strip_prefix("setpos ").and_then(|s| s.split_once(';')) else {
        return false;
    };
    let Some(ang) = ang.trim_start_matches(' ').strip_prefix("setang ") else {
        return false;
    };
    let xyz = |s: &str| {
        s.split(' ').filter(|v| !v.is_empty()).count() == 3
            && s.split(' ')
                .filter(|v| !v.is_empty())
                .all(|v| v.parse::<f32>().is_ok_and(f32::is_finite))
    };
    xyz(pos) && xyz(ang)
}

fn position(html: &str) -> Option<&str> {
    let cmd = html
        .split_once("data-tooltip-content=\"setpos ")?
        .1
        .split_once('"')?
        .0;
    valid_cmd(&format!("setpos {cmd}")).then_some(cmd)
}

fn parse_details(html: &str) -> Res<Value> {
    if !html.contains("videoHq") {
        return Err(tr!("Missing lineup details", "Dados da jogada ausentes").into());
    }
    let flight = html
        .split_once("\\\"airTime\\\":")
        .and_then(|(_, rest)| rest.split([',', '}']).next()?.parse::<f64>().ok())
        .filter(|n| (0.0..=300.0).contains(n));
    Ok(json!({"position":position(html).map(|cmd|format!("setpos {cmd}")),"flight":flight}))
}

fn community_details(text: &str, id: &str) -> Res<Value> {
    let row: Value = serde_json::from_str(text).map_err(err)?;
    if row["id"] != id {
        return Err(tr!("Invalid lineup", "Jogada inválida").into());
    }
    let videos: Vec<_> = row["videos"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let video = item["youtubeId"].as_str()?;
            if video.len() != 11 || !slug_ok(video) {
                return None;
            }
            let start = item["start"].as_u64().unwrap_or(0);
            let end = item["end"].as_u64().filter(|&s| s > start);
            Some(json!({"id":video,"start":start,"end":end}))
        })
        .collect();
    Ok(
        json!({"youtube":videos, "side":row["team"], "technique":row["technique"], "movement":row["movement"]}),
    )
}

// The player streams the media URL from the catalog. Only practice metadata is persisted.
#[tauri::command]
pub async fn nade_details(map: String, id: String, token: u32) -> Res<Value> {
    tauri::async_runtime::spawn_blocking(move || {
        if !slug_ok(&id) {
            return Err(tr!("Invalid lineup", "Jogada inválida").into());
        }
        if id.starts_with("community_") {
            let row = find(&folder()?, &map, &id)?;
            let (map, tail) = row["source"]
                .as_str()
                .and_then(|s| s.strip_prefix(SITE))
                .and_then(|s| s.split_once("/community/"))
                .ok_or(tr!("Unknown lineup", "Jogada desconhecida"))?;
            let url = format!("{SITE}api/server/community/{map}/{tail}");
            let mut lock = network(token)?;
            return community_details(&page(&mut lock, &url, token)?, &id);
        }
        let info = folder()?.join(format!("detail_{id}.json"));
        check(token)?;
        if let Some(data) = cached_details(&info) {
            return Ok(data);
        }
        let row = find(&folder()?, &map, &id)?;
        let mut lock = network(token)?;
        if let Some(data) = cached_details(&info) {
            return Ok(data);
        }
        let html = page(
            &mut lock,
            row["source"]
                .as_str()
                .ok_or(tr!("Missing link", "Link ausente"))?,
            token,
        )?;
        let details = parse_details(&html)?;
        check(token)?;
        write_atomic(&info, serde_json::to_vec(&details).map_err(err)?)?;
        Ok(details)
    })
    .await
    .map_err(err)?
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn community_uses_only_video_ids_and_valid_intervals() {
        let row = json!({"id":"community_abc","videos":[
            {"youtubeId":"abc_def-123","start":8,"end":15},
            {"youtubeId":"abc/def-123"},
            {"youtubeId":"abc_def-456","start":9,"end":2}
        ]})
        .to_string();
        assert!(community_details(&row, "community_other").is_err());
        assert_eq!(
            community_details(&row, "community_abc").unwrap()["youtube"],
            json!([{"id":"abc_def-123","start":8,"end":15},{"id":"abc_def-456","start":9,"end":null}])
        );
    }
    #[test]
    fn no_video_still_leaves_a_source_link() {
        assert!(media_urls(&json!({"assets":null}), "hq").is_empty());
        let mp4 = format!("{MEDIA}example/hq.mp4");
        let webm = format!("{MEDIA}example/hq.webm");
        let mut row = json!({"assets":{"videoHq":{"webm":webm,"mp4":mp4}}});
        assert_eq!(media_urls(&row, "hq"), [webm.as_str(), mp4.as_str()]);
        row["assets"]["videoHq"]["webm"] = json!("https://example.org/hq.webm");
        assert_eq!(media_urls(&row, "hq"), [mp4.as_str()]);
        row["assets"]["videoHq"]["mp4"] = json!(format!("{MEDIA}../hq.mp4"));
        assert!(media_urls(&row, "hq").is_empty());
    }
    #[test]
    fn excluded_maps_have_no_official_or_community_lineups() {
        for map in ["thera", "mills", "jura", "grail", "italy", "contact", "office"] {
            let xml = format!("<loc>{SITE}{map}/smokes/a</loc><loc>{SITE}{map}/community/flashbangs/b</loc><loc>{SITE}mirage/smokes/c</loc>");
            assert_eq!(index(&xml), vec![("mirage", "smokes", "c", false)]);
        }
    }

    #[test]
    fn only_lineup_urls_and_numeric_positions() {
        assert_eq!(index("<loc>https://csnades.gg/test/smokes/example</loc><loc>https://csnades.gg/test/community/molotovs/id-fake</loc><loc>https://csnades.gg/../smokes/evil</loc>").len(),2);
        assert_eq!(
            position("data-tooltip-content=\"setpos 1 -2 3;setang 4 5 6\""),
            Some("1 -2 3;setang 4 5 6")
        );
        assert!(position("data-tooltip-content=\"setpos 1 2 3;setang 4 5 6;quit\"").is_none());
        let data = serde_json::to_string(r#"{"nades":[{"id":"example"}]}"#).unwrap();
        assert_eq!(
            parse_group(&format!("self.__next_f.push([1,{data}])")).unwrap()[0]["id"],
            "example"
        );
    }

    #[test]
    fn a_radar_comes_only_from_the_site_itself() {
        let radar = |url: &str, kind: &str| json!({"type":kind, "level":2, "image":{"url":url, "width":1374, "height":1196}});
        let html = |radars: Value| format!("self.__next_f.push([1,{}])", serde_json::to_string(&format!("{{\"map\":{{\"radars\":{radars},\"x\":1}}}}")).unwrap());
        let good = "https://assets.csnades.gg/1/test_game_radar_ab12.webp";
        let got = parse_radars(&html(json!([radar(good, "game"), radar(good, "simpleRadar")]))).unwrap();
        assert_eq!((got.len(), got[0]["image"].as_str(), got[0]["level"].as_u64()), (1, Some(good), Some(2)));
        for bad in ["https://example.org/a.webp", "https://assets.csnades.gg/../a.webp", "https://assets.csnades.gg/a.svg"] {
            assert!(parse_radars(&html(json!([radar(bad, "game")]))).is_none());
        }
    }

    #[test]
    fn a_refusal_stops_the_requests_and_what_there_is_stays() {
        let dir = tempfile::tempdir().unwrap();
        let (root, list) = (dir.path(), r#"{"nades":[{"id":"a1","slug":"to-a"}],"radars":[{"type":"game","image":{"url":"https://assets.csnades.gg/1/r.webp","width":2,"height":1}}]}"#);
        keep_page(root, "test", &format!("self.__next_f.push([1,{}])", serde_json::to_string(list).unwrap())).unwrap().1.unwrap();
        assert!(root.join("test-radar.json").is_file()); // the same page has both
        let place = |tail: &str| format!("<loc>{SITE}test/{tail}</loc>");
        fs::write(root.join("site.xml"), place("smokes/to-a") + &place("molotovs/to-b") + "</urlset>").unwrap();
        let mut net = network(0).unwrap();
        assert_eq!(find(root, "test", "a1").unwrap()["id"], "a1"); // with the network taken: it does not ask for the molotovs
        net.refused = Some(Instant::now());
        assert_eq!(request(&mut net, SITE, 1, 0).unwrap_err(), refusal());
        drop(net);
        for refresh in [false, true] {
            let (list, problem) = load_list(root, "test", refresh).unwrap();
            assert_eq!((list.len(), list[0]["id"].as_str(), problem), (1, Some("a1"), Some(refusal())));
        }
        fs::remove_file(root.join("test-smokes.json")).unwrap();
        assert_eq!(load_list(root, "test", false).unwrap_err(), refusal());
        network(0).unwrap().refused = None;
    }

    #[test]
    fn corrupt_details_and_failed_refresh_leave_media_independent() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let info = root.join("detail_example.json");
        write_atomic(&info, "{").unwrap();
        assert!(cached_details(&info).is_none());
        write_atomic(&info, br#"{"position":null,"flight":2.4}"#).unwrap();
        assert_eq!(cached_details(&info).unwrap()["flight"], 2.4);
        let path = root.join("catalog.json");
        write_atomic(&path, b"old").unwrap();
        let parse = |s: &str| (s == "old").then_some(1);
        assert!(cached_catalog(&path, true, parse, |_| Err("connection lost".into())).is_err());
        assert!(cached_catalog(&path, true, parse, |_| Ok("broken".into())).is_err());
        assert_eq!(
            cached_catalog(&path, false, parse, |_| panic!()).unwrap(),
            1
        );
        write_atomic(&path, b"{").unwrap();
        assert_eq!(
            cached_catalog(&path, false, parse, |_| Ok("old".into())).unwrap(),
            1
        );
    }

    #[test]
    fn concurrent_misses_download_once_and_cancelled_request_does_not_block_the_player() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("catalog.json");
        let calls = AtomicU32::new(0);
        let load = || {
            cached_catalog(
                &path,
                false,
                |s| s.parse::<u32>().ok(),
                |_| {
                    calls.fetch_add(1, Ordering::Relaxed);
                    std::thread::sleep(Duration::from_millis(20));
                    Ok("42".into())
                },
            )
            .unwrap()
        };
        std::thread::scope(|threads| {
            let first = threads.spawn(load);
            assert_eq!(load(), 42);
            assert_eq!(first.join().unwrap(), 42);
        });
        assert_eq!(calls.load(Ordering::Relaxed), 1);
        let _lock = network(0).unwrap();
        nade_cancel(42);
        assert!(network(42).is_err());
        assert!(check(0).is_ok());
        assert!(check(43).is_ok());
    }
}

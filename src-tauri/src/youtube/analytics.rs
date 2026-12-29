//! Channel data uses the same desktop sign-in as publishing. Only reach needs daily CSV reports.
use super::*;
use chrono::{Days, Local};
use std::collections::{BTreeMap, BTreeSet};

fn valid(id: &str) -> bool {
    id.len() == 11 && id.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
}

pub fn video_id(link: &str) -> Res<String> {
    let link = link.trim();
    if valid(link) { return Ok(link.into()) }
    let id = Url::parse(link).ok().and_then(|u| {
        let path = u.path().trim_matches('/');
        match u.host_str()? {
            "youtu.be" => Some(path.into()),
            "youtube.com" | "www.youtube.com" | "m.youtube.com" => {
                if path == "watch" { u.query_pairs().find(|p| p.0 == "v").map(|p| p.1.into_owned()) }
                else { path.split_once('/').filter(|(prefix, _)| matches!(*prefix, "shorts" | "live" | "embed")).map(|p| p.1.into()) }
            }
            _ => None,
        }
    });
    id.filter(|id| valid(id)).ok_or_else(|| tr!("Paste a YouTube video link.", "Cole um link de vídeo do YouTube.").into())
}

pub fn visit(video: &str, studio: bool) -> Res<()> {
    if video.is_empty() && studio { return win::browse("https://studio.youtube.com/") }
    let id = video_id(video)?;
    win::browse(&if studio { format!("https://studio.youtube.com/video/{id}/analytics/tab-overview/period-default") }
        else { format!("https://www.youtube.com/watch?v={id}") })
}

fn period(days: u32) -> (String, String) {
    let end = Local::now().date_naive() - Days::new(1);
    ((end - Days::new(days.clamp(1, 90) as u64 - 1)).to_string(), end.to_string())
}

fn get(key: &str, url: &str) -> Res<Value> {
    let r = Youtube::default().ask(&[("url", url), ("header", &bearer(key)), ("header", "Accept-Encoding: identity")])?;
    if r.code == 403 && url.starts_with(REPORTING) {
        return Err(tr!("Check the YouTube Reporting API and the permissions of this account.", "Confira a YouTube Reporting API e as permissões dessa conta.").into());
    }
    if r.code != 200 { return Err(problem(&r)) }
    Ok(r.body)
}

fn rows(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

/// Match uploads made before we stored YouTube ids, or published via Studio.
/// Only the owner can read the original file details. Never guess by title alone.
pub fn sync_uploads() -> Res<(usize, usize)> {
    let pending: Vec<_> = library::published().filter(|e| e.youtube_id.is_empty()).collect();
    if pending.is_empty() { return Ok((0, 0)) }
    let key = access(&Youtube::default())?;
    let found = find_uploads(&pending, |path| get(&key, &format!("{API}/youtube/v3/{path}")))?;
    let linked = library::restore_uploads(&found)?;
    Ok((linked, pending.len() - linked))
}

fn find_uploads(pending: &[Entry], data: impl Fn(&str) -> Res<Value>) -> Res<Vec<(String, String)>> {
    let files: Vec<_> = pending.iter().filter_map(|e| {
        let size = std::fs::metadata(&e.video).ok()?.len();
        (size > 0).then_some((e.video.clone(), e.title.clone(), size))
    }).collect();
    if files.is_empty() { return Ok(vec![]) }
    match_uploads(&files, data)
}

fn match_uploads(pending: &[(String, String, u64)], data: impl Fn(&str) -> Res<Value>) -> Res<Vec<(String, String)>> {
    let mine = data("channels?mine=true&part=contentDetails")?;
    let list = mine["items"][0]["contentDetails"]["relatedPlaylists"]["uploads"].as_str().ok_or_else(no_channel)?;
    let mut pages = BTreeSet::new();
    let mut page = String::new();
    let mut found = BTreeSet::new();
    // A second copy can be on a later page, even after every file has a candidate.
    loop {
        let items = data(&format!("playlistItems?part=contentDetails&playlistId={list}&maxResults=50{page}"))?;
        let ids: Vec<_> = rows(&items["items"]).iter().filter_map(|i| i["contentDetails"]["videoId"].as_str()).filter(|v| valid(v)).collect();
        if !ids.is_empty() {
            let videos = data(&format!("videos?part=snippet,fileDetails&fields=items(id,snippet/title,fileDetails(fileName,fileSize))&id={}", ids.join(",")))?;
            for v in rows(&videos["items"]) {
                let Some(id) = v["id"].as_str().filter(|id| valid(id)) else { continue };
                let Some(size) = v["fileDetails"]["fileSize"].as_str().and_then(|s| s.parse::<u64>().ok()) else { continue };
                for (path, title, bytes) in pending {
                    if *bytes != size { continue }
                    let same_name = Path::new(path).file_name().and_then(|n| n.to_str()).is_some_and(|n| v["fileDetails"]["fileName"] == n);
                    if same_name || (!title.is_empty() && v["snippet"]["title"] == title.as_str()) {
                        found.insert((path.clone(), id.to_string()));
                    }
                }
            }
        }
        let Some(token) = items["nextPageToken"].as_str().filter(|t| !t.is_empty()) else { break };
        if !pages.insert(token.to_owned()) {
            return Err(tr!("YouTube returned the same page twice.", "O YouTube retornou a mesma página duas vezes.").into());
        }
        page = format!("&pageToken={token}");
    }
    let mut files = BTreeMap::new();
    let mut uploads = BTreeMap::new();
    for (path, id) in &found {
        *files.entry(path).or_insert(0) += 1;
        *uploads.entry(id).or_insert(0) += 1;
    }
    Ok(found.iter().filter(|(path, id)| files[path] == 1 && uploads[id] == 1).cloned().collect())
}

pub fn dashboard(days: u32, video: &str) -> Res<Value> {
    let (start, end) = period(days);
    if !video.is_empty() && !valid(video) { return Err(tr!("Invalid video.", "Vídeo inválido.").into()) }
    let filter = if video.is_empty() { String::new() } else { format!("&filters=video=={video}") };
    let key = access(&Youtube::default())?;
    let data = |path: &str| get(&key, &format!("{API}/youtube/v3/{path}"));
    let mine = data("channels?mine=true&part=snippet,statistics,contentDetails")?;
    let channel = &mine["items"][0];
    let id = channel["id"].as_str().ok_or_else(no_channel)?;
    let query = |params: &str| get(&key, &format!("https://youtubeanalytics.googleapis.com/v2/reports?ids=channel==MINE&startDate={start}&endDate={end}&{params}"));
    let metrics = "views,estimatedMinutesWatched,averageViewPercentage,likes,comments,subscribersGained,subscribersLost,averageViewDuration,shares,engagedViews";
    let total = query(&format!("metrics={metrics}{filter}"));
    let daily = query(&format!("dimensions=day&metrics=views&sort=day{filter}"));
    let top = query("dimensions=video&metrics=views,averageViewPercentage&sort=-views&maxResults=50");
    let retention = if video.is_empty() { None } else {
        Some(query(&format!("dimensions=elapsedVideoTimeRatio&metrics=audienceWatchRatio{filter}")))
    };
    // Independent breakdowns can be withheld separately by YouTube.
    let breakdown = |dimension: &str, metric: &str| {
        query(&format!("dimensions={dimension}&metrics={metric}&sort=-{metric}{filter}"))
            .ok().and_then(|v| v["rows"].as_array().cloned()).unwrap_or_default()
    };
    let (traffic, devices, formats, audience) = std::thread::scope(|scope| {
        let traffic = scope.spawn(|| breakdown("insightTrafficSourceType", "views"));
        let devices = scope.spawn(|| breakdown("deviceType", "estimatedMinutesWatched"));
        let formats = scope.spawn(|| breakdown("creatorContentType", "views"));
        let audience = breakdown("subscribedStatus", "estimatedMinutesWatched");
        (traffic.join().unwrap(), devices.join().unwrap(), formats.join().unwrap(), audience)
    });
    let mut titles = BTreeMap::new();
    let mut uploads = vec![];
    if let Some(list) = channel["contentDetails"]["relatedPlaylists"]["uploads"].as_str() {
        if let Ok(recent) = data(&format!("playlistItems?part=snippet&playlistId={list}&maxResults=50")) {
            for item in rows(&recent["items"]) {
                let sn = &item["snippet"];
                if let Some(v) = sn["resourceId"]["videoId"].as_str().filter(|v| valid(v)) {
                    uploads.push(v.to_string());
                    titles.insert(v.to_string(), sn["title"].clone());
                }
            }
        }
    }
    let top_rows = top.as_ref().ok().map(|t| rows(&t["rows"])).unwrap_or_default();
    let missing: Vec<_> = top_rows.iter().filter_map(|r| r[0].as_str()).filter(|v| valid(v) && !titles.contains_key(*v)).collect();
    if !missing.is_empty() {
        if let Ok(names) = data(&format!("videos?part=snippet&id={}", missing.join(","))) {
            for item in rows(&names["items"]) {
                if let Some(v) = item["id"].as_str() { titles.insert(v.into(), item["snippet"]["title"].clone()); }
            }
        }
    }
    // Data API counters include recent uploads still missing from the daily reports.
    let mut lifetime = vec![];
    if !video.is_empty() { uploads = vec![video.to_string()] }
    if !uploads.is_empty() {
        let ids = uploads.join(",");
        if let Ok(stats) = data(&format!("videos?part=statistics&id={ids}")) {
            for v in &uploads {
                let Some(item) = rows(&stats["items"]).iter().find(|i| i["id"] == *v) else { continue };
                let s = &item["statistics"];
                lifetime.push(json!([item["id"], s["viewCount"], s["likeCount"], s["commentCount"]]));
            }
        }
    }
    let which = if video.is_empty() { format!("allThreadsRelatedToChannelId={id}") } else { format!("videoId={video}") };
    let threads = data(&format!("commentThreads?part=snippet&{which}&order=time&textFormat=plainText&maxResults=20"));
    let comments = threads.as_ref().ok().map(|v| rows(&v["items"]).iter().map(|item| {
        let sn = &item["snippet"]["topLevelComment"]["snippet"];
        json!({"video": sn["videoId"], "author": sn["authorDisplayName"], "text": sn["textDisplay"], "at": sn["publishedAt"]})
    }).collect::<Vec<_>>());
    let issue = total.as_ref().err().or(daily.as_ref().err()).or(top.as_ref().err()).or_else(|| retention.as_ref()?.as_ref().err());
    Ok(json!({
        "traffic": traffic, "devices": devices, "formats": formats, "audience": audience,
        "channelId": id, "channel": channel["snippet"]["title"], "subscribers": channel["statistics"]["subscriberCount"],
        "start": start, "end": end, "titles": titles, "lifetime": lifetime, "top": top_rows, "comments": comments,
        "total": total.as_ref().ok().and_then(|v| rows(&v["rows"]).first()), "issue": issue,
        "daily": daily.as_ref().ok().map(|v| rows(&v["rows"])).unwrap_or_default(),
        "retention": retention.as_ref().and_then(|r| r.as_ref().ok()).map(|v| rows(&v["rows"])).unwrap_or_default()
    }))
}

/// Studio shares the app's YouTube sign-in. Only read the requested channel or video.
pub fn studio(handle: AppHandle, channel: String, video: String, days: u32, page: String) -> Res<Value> {
    use tauri::{WebviewUrl, WebviewWindowBuilder};
    let target = if valid(&video) { format!("video/{video}") }
        else if video.is_empty() && channel.starts_with("UC") && channel.len() == 24 && channel.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') { format!("channel/{channel}") }
        else { return Err(no_channel()) };
    let tab = match page.as_str() {
        "comments" if video.is_empty() => "comments/inbox".to_string(),
        "comments" => "comments".to_string(),
        "hours" => "analytics/tab-overview/period-default".to_string(),
        "reach" => {
            let content = if video.is_empty() { "content" } else { "reach_viewers" };
            format!("analytics/tab-{content}/period-{}_days", days.clamp(1, 90))
        }
        _ => return Err(no_channel()),
    };
    let url = format!("https://studio.youtube.com/{target}/{tab}").parse().map_err(err)?;
    let label = format!("studio-{}", random()?);
    let w = WebviewWindowBuilder::new(&handle, label, WebviewUrl::External(url))
        .inner_size(1380.0, 960.0).visible(false).focused(false).skip_taskbar(true).build().map_err(err)?;
    let script = include_str!("studio.js").replace("TARGET", &target);
    let mut result = Value::Null;
    for _ in 0..24 {
        std::thread::sleep(Duration::from_millis(500));
        let Ok(url) = w.url() else { break };
        if url.host_str() == Some("accounts.google.com") { result = json!({"login":true}); break }
        if url.host_str() != Some("studio.youtube.com") { continue }
        let (tx, rx) = std::sync::mpsc::channel();
        if w.eval_with_callback(&script, move |reply| drop(tx.send(reply))).is_err() { break }
        if let Ok(reply) = rx.recv_timeout(Duration::from_secs(2)) {
            result = serde_json::from_str(&reply).unwrap_or_default();
            if result.is_object() { break }
        }
    }
    let _ = w.destroy();
    Ok(result)
}

const REPORTING: &str = "https://youtubereporting.googleapis.com/v1/jobs";
const KIND: &str = "channel_reach_basic_a1";

fn reports(key: &str, url: &str, field: &str) -> Res<Vec<Value>> {
    let mut items = vec![];
    let mut page = url.to_string();
    loop {
        let v = get(key, &page)?;
        items.extend_from_slice(rows(&v[field]));
        let Some(next) = v["nextPageToken"].as_str().filter(|s| !s.is_empty()) else { return Ok(items) };
        let mut u = Url::parse(url).map_err(err)?;
        u.query_pairs_mut().append_pair("pageToken", next);
        page = u.into();
    }
}

// The basic report contains only dates, IDs and numbers. Combine rates by impressions, never by day.
fn add_csv(csv: &str, totals: &mut BTreeMap<String, (u64, f64)>) -> Option<()> {
    let mut lines = csv.trim_start_matches('\u{feff}').lines();
    let header: Vec<_> = lines.next()?.split(',').map(|s| s.trim_matches('"')).collect();
    let col = |name| header.iter().position(|&h| h == name);
    let (video, count, ctr) = (col("video_id")?, col("video_thumbnail_impressions")?, col("video_thumbnail_impressions_ctr")?);
    for line in lines.filter(|s| !s.is_empty()) {
        let r: Vec<_> = line.split(',').map(|s| s.trim_matches('"')).collect();
        let n = r.get(count)?.parse::<u64>().ok()?;
        if n == 0 { continue }
        let clicks = n as f64 * r.get(ctr)?.parse::<f64>().ok()?;
        for id in ["all", *r.get(video)?] {
            let entry = totals.entry(id.into()).or_default();
            entry.0 += n;
            entry.1 += clicks;
        }
    }
    Some(())
}

pub fn reach(days: u32, enable: bool) -> Res<Value> {
    let key = access(&Youtube::default())?;
    let jobs = reports(&key, REPORTING, "jobs")?;
    let Some(job) = jobs.iter().find(|j| j["reportTypeId"] == KIND && j["expireTime"].is_null()) else {
        if !enable { return Ok(json!({"state":"off"})) }
        let payload = json!({"reportTypeId":KIND, "name":"CS2 Highlights reach"}).to_string();
        let r = Youtube::default().ask(&[("url", REPORTING), ("header", &bearer(&key)), ("header", "Content-Type: application/json"), ("data", &payload)])?;
        if !(200..300).contains(&r.code) { return Err(problem(&r)) }
        return Ok(json!({"state":"pending"}))
    };
    let (start, end) = period(days);
    let url = format!("{REPORTING}/{}/reports", job["id"].as_str().unwrap_or_default());
    let mut list = reports(&key, &url, "reports")?;
    list.sort_by_key(|v| v["createTime"].as_str().unwrap_or_default().to_string());
    let mut files = BTreeMap::new();
    for v in &list {
        if let Some(date) = v["startTime"].as_str().and_then(|s| s.get(..10)).filter(|d| *d >= start.as_str() && *d <= end.as_str()) {
            files.insert(date, v);
        }
    }
    if files.is_empty() { return Ok(json!({"state":"pending"})) }
    let mut totals = BTreeMap::new();
    let problem = tr!("Could not read the reach report.", "Não foi possível ler o relatório de alcance.");
    for v in files.values() {
        let url = Url::parse(v["downloadUrl"].as_str().ok_or(problem)?).map_err(err)?;
        if url.scheme() != "https" || url.host_str() != Some("youtubereporting.googleapis.com") { return Err(problem.into()) }
        let csv = get(&key, url.as_str())?;
        add_csv(csv.as_str().ok_or(problem)?, &mut totals).ok_or(problem)?;
    }
    Ok(json!({"state":"ready", "days":files.len(), "totals":totals}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uploads_must_be_unique_in_both_directions() {
        let files = [("a/clip.mp4".into(), "A".into(), 10), ("b/clip.mp4".into(), "B".into(), 10),
            ("c.mp4".into(), "C".into(), 11), ("d.mp4".into(), "D".into(), 12)];
        let videos = json!({"items":[
            {"id":"00000000001","fileDetails":{"fileName":"clip.mp4","fileSize":"10"}},
            {"id":"00000000002","fileDetails":{"fileName":"c.mp4","fileSize":"11"}},
            {"id":"00000000003","snippet":{"title":"C"},"fileDetails":{"fileSize":"11"}},
            {"id":"00000000004","snippet":{"title":"D"},"fileDetails":{"fileSize":"13"}}
        ]});
        assert!(match_uploads(&files, |path| Ok(if path.starts_with("videos?") { videos.clone() }
            else { page(None, 1) })).unwrap().is_empty());
    }

    fn page(next: Option<usize>, id: usize) -> Value {
        json!({"items":[{"contentDetails":{"relatedPlaylists":{"uploads":"list"}, "videoId":format!("{id:011}")}}],
            "nextPageToken":next.map(|n| n.to_string())})
    }

    #[test]
    fn checks_later_pages_for_matches_and_duplicates() {
        let files = [("a.mp4".into(), "A".into(), 12), ("b.mp4".into(), "B".into(), 14)];
        let found = match_uploads(&files, |path| {
            if path.starts_with("videos?") {
                let items: Vec<_> = path.split_once("&id=").unwrap().1.split(',').map(|id| match id {
                    "00000000001" | "00000000501" => json!({"id":id,"fileDetails":{"fileSize":"12","fileName":"a.mp4"}}),
                    "00000000502" => json!({"id":id,"fileDetails":{"fileSize":"14"},"snippet":{"title":"B"}}),
                    _ => json!({"id":id}),
                }).collect();
                return Ok(json!({"items":items}));
            }
            if path.starts_with("channels?") { return Ok(page(None, 0)) }
            let start = path.split_once("&pageToken=").map_or(1, |(_, n)| n.parse::<usize>().unwrap());
            let items: Vec<_> = (start..start+50).map(|id| page(None, id)["items"][0].clone()).collect();
            Ok(json!({"items":items,"nextPageToken":(start < 501).then(|| (start+50).to_string())}))
        }).unwrap();
        assert_eq!(found, vec![("b.mp4".to_string(), "00000000502".to_string())]);
        assert!(match_uploads(&files, |_| Ok(page(Some(2), 1))).is_err());
        assert_eq!(match_uploads(&files, |_| Err("offline".into())).unwrap_err(), "offline");
    }

    #[test]
    #[ignore]
    fn real_sync_uploads() {
        let key = access(&Youtube::default()).unwrap();
        let published: Vec<_> = library::published().collect();
        let found = find_uploads(&published, |path| get(&key, &format!("{API}/youtube/v3/{path}"))).unwrap();
        eprintln!("{} unique matches for {} published videos", found.len(), published.len());
        for (path, id) in found {
            let entry = published.iter().find(|e| e.video == path).unwrap();
            assert!(entry.youtube_id.is_empty() || entry.youtube_id == id);
        }
    }

    /// Read only. A channel previously connected for uploads may lack Analytics permission.
    #[test]
    #[ignore]
    fn real_dashboard() {
        let data = dashboard(28, "").unwrap();
        assert!(data["channel"].is_string());
        eprintln!("videos: {}, comments available: {}, analytics: {}", data["titles"].as_object().unwrap().len(), data["comments"].is_array(), data["issue"].is_null());
        eprintln!("period available: {}, daily rows: {}", data["total"].is_array(), rows(&data["daily"]).len());
        for field in ["traffic", "devices", "formats", "audience", "lifetime"] {
            eprintln!("{field}: {}", rows(&data[field]).len());
        }
        if let Some(id) = data["top"][0][0].as_str() {
            let single = dashboard(7, id).unwrap();
            for field in ["traffic", "devices", "formats", "audience", "lifetime"] {
                eprintln!("video {field}: {}", rows(&single[field]).len());
            }
            eprintln!("video comments available: {}, retention: {}", single["comments"].is_array(), rows(&single["retention"]).len());
        }
        eprintln!("reach: {}", reach(28, false).map_or("unavailable".into(), |v| v["state"].to_string()));
    }

    #[test]
    fn links_are_only_video_ids() {
        for link in ["https://www.youtube.com/watch?v=ABC-123_xyz&t=1", "https://youtu.be/ABC-123_xyz", "https://youtube.com/shorts/ABC-123_xyz?si=123"] {
            assert_eq!(video_id(link).unwrap(), "ABC-123_xyz");
        }
        assert!(video_id("https://example.org/watch?v=ABC-123_xyz").is_err());
        assert!(video_id("https://youtu.be/abc?x=12345678").is_err());
    }

    #[test]
    fn impressions_weight_the_rate() {
        let mut totals = BTreeMap::new();
        add_csv("video_id,video_thumbnail_impressions_ctr,video_thumbnail_impressions\r\na,0.1,100\r\nb,0.2,20\na,0.3,10", &mut totals).unwrap();
        assert_eq!(totals["all"], (130, 17.0));
        assert_eq!(totals["a"], (110, 13.0));
        assert!(add_csv("views\n7", &mut totals).is_none());
    }
}

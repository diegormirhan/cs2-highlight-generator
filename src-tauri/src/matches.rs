//! The last matches of the account signed in to Steam, and the download of their demos.
//!
//! Steam's match service only answers who is "playing" CS2. A short-lived copy of this program (`--matches`) says so
//! through the steam_api64.dll of the installed game, asks for the list and leaves: CS2 itself is not opened.
//! Each match is kept as a `<demo>.info` file, the same format CS2 leaves next to the demos it downloads.
use crate::config::{app_dir, err, Res};
use crate::history::Past;
use crate::report::Player;
use crate::{plan, steam, win};
use csgoproto::*;
use prost::Message;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::ffi::{c_char, c_void, CStr};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Valve deletes the demos after about 30 days.
pub const KEPT_DAYS: i64 = 30;

/// The Premier rating of `account` now, as Valve last told it.
#[derive(Serialize, Deserialize, Debug)]
pub struct Premier {
    account: u32,
    pub rating: u32,
    pub wins: u32,
}

fn premier_file() -> PathBuf {
    folder().join("premier.json")
}

pub fn premier(account: u32) -> Option<Premier> {
    serde_json::from_str(&std::fs::read_to_string(premier_file()).ok()?).ok().filter(|p: &Premier| p.account == account)
}

pub fn folder() -> PathBuf {
    app_dir().join("historico")
}

/// Map of a matchmaking `game_type`: one bit per map above the game mode.
fn map_of(game_type: u32) -> String {
    let map = match (game_type >> 8).checked_ilog2() {
        Some(1) => "de_dust2",
        Some(2) => "de_train",
        Some(3) => "de_ancient",
        Some(4) => "de_inferno",
        Some(5) => "de_nuke",
        Some(6) => "de_vertigo",
        Some(7) if game_type & 0xff == 8 => "de_mirage", // another map in Wingman
        Some(8) => "cs_office",
        Some(12) => "de_cache",
        Some(15) => "de_anubis",
        Some(20) => "de_overpass",
        _ => return String::new(), // the interface only says "Match"
    };
    plan::map_name(map)
}

/// A match, and whether it is Premier or Competitive (not Wingman).
fn read(bytes: &[u8], account: u32) -> Option<(Past, bool)> {
    let m = CDataGccStrike15V2MatchInfo::decode(bytes).ok()?;
    let end = m.roundstatsall.last().or(m.roundstats_legacy.as_ref())?;
    let reservation = end.reservation.as_ref()?;
    let i = reservation.account_ids.iter().position(|a| *a == account)?;
    let team = |t: usize| end.team_scores.get(t).copied().unwrap_or(0);
    let mine = usize::from(i >= reservation.account_ids.len() / 2);
    let kills = *end.kills.get(i)?;
    let of = |numbers: &[i32]| numbers.get(i).copied().unwrap_or(0);
    Some((Past {
        date: m.matchtime() as i64 * 1000,
        premier: end.b_switched_teams.is_some(), // only Premier says it: so it was in 33 of 33 matches, against Steam's page
        map: map_of(reservation.game_type()),
        score: (team(mine), team(1 - mine)),
        kills,
        assists: of(&end.assists),
        deaths: *end.deaths.get(i)?,
        mvps: of(&end.mvps),
        hs: (100 * i64::from(of(&end.enemy_headshots)) / i64::from(kills.max(1))).clamp(0, 100) as i32,
        seconds: end.match_duration(),
    }, reservation.game_type() & 0xff == 8))
}

/// What is known about `demo`, from CS2's own file next to it or from the history.
pub fn info(demo: &Path, account: u32) -> Option<Past> {
    let name = format!("{}.info", demo.file_name()?.to_string_lossy());
    [demo.with_file_name(&name), folder().join(&name)].iter().find_map(|p| read(&std::fs::read(p).ok()?, account)).map(|m| m.0)
}

/// The match of the history with this date (ms), and the name of its demo.
pub fn find(date: i64, account: u32) -> Option<(String, Past)> {
    names().into_iter().find_map(|n| Some((n.clone(), read(&std::fs::read(folder().join(n + ".info")).ok()?, account)?.0)).filter(|m| m.1.date / 1000 == date / 1000))
}

/// The scoreboard of the ten, as Valve keeps it. It has no names.
pub fn board(date: i64, account: u32) -> Vec<Player> {
    let bytes = find(date, account).and_then(|m| std::fs::read(folder().join(m.0 + ".info")).ok());
    bytes.and_then(|b| everybody(&b, account)).unwrap_or_default()
}

fn everybody(bytes: &[u8], account: u32) -> Option<Vec<Player>> {
    let m = CDataGccStrike15V2MatchInfo::decode(bytes).ok()?;
    let end = m.roundstatsall.last().or(m.roundstats_legacy.as_ref())?;
    let ids = &end.reservation.as_ref()?.account_ids;
    let second = |i: usize| i >= ids.len() / 2;
    let mine = second(ids.iter().position(|a| *a == account)?);
    Some(ids.iter().enumerate().filter(|(_, a)| **a != 0).filter_map(|(i, a)| {
        let kills = *end.kills.get(i)?;
        Some(Player {
            id: steam::steamid64(*a), me: *a == account, mine: second(i) == mine, kills, deaths: *end.deaths.get(i)?, assists: end.assists.get(i).copied(),
            hs: end.enemy_headshots.get(i).map(|h| (100 * i64::from(*h) / i64::from(kills.max(1))).clamp(0, 100) as f64), ..Default::default()
        })
    }).collect())
}

/// The Premier and Competitive matches of the history: Steam's page takes a while to list the last ones.
pub fn recent(account: u32) -> Vec<Past> {
    std::fs::read_dir(folder()).into_iter().flatten().flatten().filter_map(|e| read(&std::fs::read(e.path()).ok()?, account)).filter(|m| m.1).map(|m| m.0).collect()
}

/// File name CS2 gives to the demo of a match.
fn demo_name(m: &CDataGccStrike15V2MatchInfo) -> Option<String> {
    let w = m.watchablematchinfo.as_ref()?;
    let id = m.roundstatsall.last().or(m.roundstats_legacy.as_ref())?.reservationid?;
    Some(format!("match730_{id:021}_{:010}_{}.dem", w.tv_port?, w.server_ip?))
}

/// Names of the demos in the history.
pub fn names() -> Vec<String> {
    std::fs::read_dir(folder()).into_iter().flatten().flatten()
        .filter_map(|e| Some(e.file_name().to_string_lossy().strip_suffix(".info")?.to_string())).collect()
}

/// Asks Steam for the last matches; they are added to the history.
pub fn refresh(cs2: &Path) -> Res<()> {
    if !win::is_running("steam.exe") {
        return Err(tr!("Open Steam to see your last matches.", "Abra a Steam para ver suas últimas partidas.").into());
    }
    if win::is_running("cs2.exe") {
        return Err(tr!("Close CS2 to update the last matches and the Premier rating.", "Feche o CS2 para atualizar as últimas partidas e o rating do Premier.").into());
    }
    let out = std::process::Command::new(std::env::current_exe().map_err(err)?).arg("--matches").arg(cs2)
        .env("SteamAppId", "730").env("SteamGameId", "730").output().map_err(err)?;
    if out.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&out.stdout).lines().last().unwrap_or_default().to_string()) }
}

/// The `--matches` process.
pub fn child(cs2: &Path) -> i32 {
    match ask(cs2).and_then(|(list, ranks)| save(&list.matches, &ranks)) {
        Ok(()) => 0,
        Err(e) => {
            print!("\n{e}"); // Steam writes there too
            1
        }
    }
}

fn save(matches: &[CDataGccStrike15V2MatchInfo], ranks: &[PlayerRankingInfo]) -> Res<()> {
    std::fs::create_dir_all(folder()).map_err(err)?;
    if let Some(r) = ranks.iter().find(|r| r.rank_type_id() == PREMIER && r.rank_id() > 0) {
        let p = Premier { account: steam::my_account(), rating: r.rank_id(), wins: r.wins() };
        std::fs::write(premier_file(), serde_json::to_string(&p).map_err(err)?).map_err(err)?;
    }
    for m in matches {
        let Some(name) = demo_name(m) else { continue };
        std::fs::write(folder().join(format!("{name}.info")), m.encode_to_vec()).map_err(err)?;
    }
    Ok(())
}

const PROTOBUF: u32 = 0x8000_0000;
const HELLO: u32 = 4006;
const WELCOME: u32 = 4004;
const RECENT_GAMES: u32 = 9141;
const MATCH_LIST: u32 = 9139;
const ASK_PROFILE: u32 = 9127;
const PROFILE: u32 = 9128;
pub const PREMIER: u32 = 11; // among the kinds of rank

/// ISteamGameCoordinator, which steam_api64.dll only exposes as a C++ object.
#[repr(C)]
struct Coordinator {
    calls: *const Calls,
}

#[repr(C)]
struct Calls {
    send: unsafe extern "system" fn(*mut Coordinator, u32, *const u8, u32) -> i32,
    available: unsafe extern "system" fn(*mut Coordinator, *mut u32) -> bool,
    retrieve: unsafe extern "system" fn(*mut Coordinator, *mut u32, *mut u8, u32, *mut u32) -> i32,
}

impl Coordinator {
    unsafe fn send(this: *mut Self, kind: u32, body: &impl Message) {
        let mut data = (kind | PROTOBUF).to_le_bytes().to_vec();
        data.extend([0; 4]); // no header
        data.extend(body.encode_to_vec());
        ((*(*this).calls).send)(this, kind | PROTOBUF, data.as_ptr(), data.len() as u32);
    }

    /// Next message waiting: its kind and body.
    unsafe fn next(this: *mut Self) -> Option<(u32, Vec<u8>)> {
        let (mut size, mut kind) = (0, 0);
        if !((*(*this).calls).available)(this, &mut size) {
            return None;
        }
        let mut data = vec![0; size as usize];
        if ((*(*this).calls).retrieve)(this, &mut kind, data.as_mut_ptr(), size, &mut size) != 0 {
            return None;
        }
        let header = u32::from_le_bytes(data.get(4..8)?.try_into().ok()?) as usize;
        Some((kind & !PROTOBUF, data.get(8 + header..)?.to_vec()))
    }
}

type Answer = (CMsgGccStrike15V2MatchList, Vec<PlayerRankingInfo>);

fn ask(cs2: &Path) -> Res<Answer> {
    use windows::core::{s, HSTRING, PCSTR};
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    let dll = cs2.join(r"game\bin\win64\steam_api64.dll");
    // the service ignores who doesn't say the version of the game
    let version = std::fs::read_to_string(cs2.join(r"game\csgo\steam.inf")).ok()
        .and_then(|t| t.lines().find_map(|l| l.strip_prefix("ClientVersion=")?.trim().parse().ok()));
    // SAFETY: the signatures are the ones of the Steamworks SDK (steam_api.h, isteamgamecoordinator.h).
    unsafe {
        let lib = LoadLibraryW(&HSTRING::from(dll.as_path())).map_err(|e| t!("Could not open the steam_api64.dll of CS2: {e}", "Não consegui abrir a steam_api64.dll do CS2: {e}"))?;
        let find = |name: PCSTR| GetProcAddress(lib, name).ok_or(tr!("The steam_api64.dll of CS2 changed, and the history does not work with it.", "A steam_api64.dll do CS2 mudou e o histórico não funciona com ela."));
        let init: extern "C" fn(*mut c_char) -> i32 = std::mem::transmute(find(s!("SteamAPI_InitFlat"))?);
        let user: extern "C" fn() -> i32 = std::mem::transmute(find(s!("SteamAPI_GetHSteamUser"))?);
        let pump: extern "C" fn() = std::mem::transmute(find(s!("SteamAPI_RunCallbacks"))?);
        let leave: extern "C" fn() = std::mem::transmute(find(s!("SteamAPI_Shutdown"))?);
        let interface: extern "C" fn(i32, *const c_char) -> *mut c_void = std::mem::transmute(find(s!("SteamInternal_FindOrCreateUserInterface"))?);
        let mut why = [0 as c_char; 1024];
        if init(why.as_mut_ptr()) != 0 {
            return Err(t!("Steam did not answer. Check that it is open with your account. ({})", "A Steam não respondeu. Veja se ela está aberta e com a sua conta. ({})", CStr::from_ptr(why.as_ptr()).to_string_lossy()));
        }
        let gc = interface(user(), c"SteamGameCoordinator001".as_ptr()) as *mut Coordinator;
        let list = if gc.is_null() { Err(tr!("Steam did not open the match service.", "A Steam não abriu o serviço de partidas.").into()) } else { talk(gc, pump, version) };
        leave();
        list
    }
}

unsafe fn talk(gc: *mut Coordinator, pump: extern "C" fn(), version: Option<u32>) -> Res<Answer> {
    let start = Instant::now();
    let (mut welcome, mut asked) = (false, None::<Instant>);
    let (mut list, mut ranks) = (None, None::<Vec<PlayerRankingInfo>>);
    while start.elapsed() < Duration::from_secs(30) {
        pump();
        while let Some((kind, body)) = Coordinator::next(gc) {
            match kind {
                WELCOME if !welcome => (welcome, asked) = (true, None),
                MATCH_LIST => list = Some((Instant::now(), CMsgGccStrike15V2MatchList::decode(&body[..]).map_err(err)?)),
                PROFILE => {
                    let found = CMsgGccStrike15V2PlayersProfile::decode(&body[..]).map_err(err)?;
                    ranks = Some(found.account_profiles.into_iter().flat_map(|p| p.rankings).collect());
                }
                _ => {}
            }
        }
        // The ranks are an extra: the list doesn't wait long for them.
        if list.as_ref().is_some_and(|(at, _)| ranks.is_some() || at.elapsed() > Duration::from_secs(4)) {
            return Ok((list.unwrap().1, ranks.unwrap_or_default()));
        }
        if asked.is_none_or(|t| t.elapsed() > Duration::from_secs(if welcome { 6 } else { 2 })) {
            if welcome {
                Coordinator::send(gc, RECENT_GAMES, &CMsgGccStrike15V2MatchListRequestRecentUserGames { accountid: Some(steam::my_account()) });
                let profile = CMsgGccStrike15V2ClientRequestPlayersProfile { account_id: Some(steam::my_account()), request_level: Some(32), ..Default::default() };
                Coordinator::send(gc, ASK_PROFILE, &profile);
            } else {
                Coordinator::send(gc, HELLO, &CMsgClientHello { version, client_session_need: Some(1), ..Default::default() });
            }
            asked = Some(Instant::now());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Err(tr!("Valve's match service did not answer. Try again in a little while.", "O serviço de partidas da Valve não respondeu. Tente de novo daqui a pouco.").into())
}

/// Address of a demo CS2 would call `name`. Only Valve's replay servers come out of it.
fn address(name: &str) -> Res<(String, String)> {
    let c = Regex::new(r"^match730_(\d{21}_\d{10})_(\d{1,4})\.dem$").unwrap().captures(name).ok_or(tr!("That match has no demo to download.", "Essa partida não tem demo para baixar."))?;
    Ok((format!("replay{}.valve.net", &c[2]), format!("/730/{}.dem.bz2", &c[1])))
}

struct Counted<'a, R> {
    from: R,
    done: u64,
    total: u64,
    progress: &'a dyn Fn(u64, u64),
}

impl<R: Read> Read for Counted<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.from.read(buf)?;
        self.done += n as u64;
        (self.progress)(self.done, self.total);
        Ok(n)
    }
}

/// Downloads and unpacks a demo to `to`. Written under another name first: a cut-off file is never listed.
pub fn download(to: &Path, progress: &dyn Fn(u64, u64)) -> Res<()> {
    let (host, path) = address(&to.file_name().unwrap_or_default().to_string_lossy())?;
    let offline = |e: std::io::Error| t!("Could not reach Valve's demo server: {e}", "Não consegui falar com o servidor de demos da Valve: {e}");
    let target = (host.as_str(), 80).to_socket_addrs().map_err(offline)?.next().ok_or(tr!("The demo server was not found.", "Servidor de demos não encontrado."))?;
    let stream = TcpStream::connect_timeout(&target, Duration::from_secs(15)).map_err(offline)?;
    stream.set_read_timeout(Some(Duration::from_secs(30))).map_err(err)?;
    std::fs::create_dir_all(to.parent().ok_or(tr!("Invalid folder.", "Pasta inválida."))?).map_err(err)?;
    fetch(stream, &host, &path, to, progress)
}

fn fetch(mut stream: impl Read + Write, host: &str, path: &str, to: &Path, progress: &dyn Fn(u64, u64)) -> Res<()> {
    write!(stream, "GET {path} HTTP/1.0\r\nHost: {host}\r\nConnection: close\r\n\r\n").map_err(err)?;
    let mut stream = BufReader::with_capacity(1 << 18, stream);
    let mut head = String::new();
    let mut headers = Read::by_ref(&mut stream).take(1 << 16);
    loop {
        let bytes = headers.read_line(&mut head).map_err(err)?;
        if bytes == 0 { return Err(tr!("Incomplete demo response.", "Resposta incompleta do servidor de demos.").into()) }
        if head.ends_with("\r\n\r\n") || head.ends_with("\n\n") { break }
    }
    head.make_ascii_lowercase();
    match head.split_whitespace().nth(1) {
        Some("200") => {}
        Some("404") => return Err(t!("Valve has already deleted that demo. It keeps each one for about {KEPT_DAYS} days.", "A Valve já apagou essa demo. Ela guarda cada uma por uns {KEPT_DAYS} dias.")),
        other => return Err(t!("Valve's demo server answered {}.", "O servidor de demos da Valve respondeu {}.", other.unwrap_or(tr!("something unexpected", "algo inesperado")))),
    }
    let length = head.lines().find_map(|l| l.strip_prefix("content-length:"))
        .map(|s| s.trim().parse::<u64>()).transpose().map_err(err)?;
    let mut from = bzip2::read::MultiBzDecoder::new(Counted { from: stream, done: 0, total: length.unwrap_or(0), progress });
    steam::save_demo(to, |f| {
        let size = std::io::copy(&mut from, f)?;
        if length.is_some_and(|expected| from.get_ref().done != expected) {
            return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "Content-Length"));
        }
        Ok(size)
    }).map_err(|e| t!("The download stopped halfway. Try again. ({e})", "O download parou no meio. Tente de novo. ({e})"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    /// Answers `reply` to whatever is written.
    struct Server(Cursor<Vec<u8>>, Vec<u8>);
    impl Read for Server {
        fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> { self.0.read(b) }
    }
    impl Write for Server {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> { self.1.write(b) }
        fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
    }

    #[test]
    fn downloads() {
        let dir = tempfile::tempdir().unwrap();
        let to = dir.path().join("a.dem");
        let mut packed = vec![];
        let demo: Vec<u8> = (0..300_000u32).map(|i| (i.wrapping_mul(i) >> 7) as u8).collect();
        bzip2::read::BzEncoder::new(&demo[..], bzip2::Compression::best()).read_to_end(&mut packed).unwrap();
        let reply = |status: &str, body: &[u8]| {
            let mut r = format!("HTTP/1.0 {status}\r\nContent-Length: {}\r\n\r\n", packed.len()).into_bytes();
            r.extend(body);
            Server(Cursor::new(r), vec![])
        };
        let get = |s| fetch(s, "h", "/p", &to, &|_, _| {});
        assert!(get(reply("404 Not Found", b"")).unwrap_err().contains("deleted"));
        assert!(get(reply("200 OK", &packed[..packed.len() / 2])).unwrap_err().contains("stopped"));
        for size in [packed.len() - 1, packed.len() + 1] {
            let mut response = format!("HTTP/1.0 200 OK\r\nContent-Length: {size}\r\n\r\n").into_bytes();
            response.extend_from_slice(&packed);
            assert!(get(Server(Cursor::new(response), vec![])).is_err());
        }
        let mut invalid = packed.clone();
        invalid[0] = 0;
        assert!(get(reply("200 OK", &invalid)).is_err());
        let head = format!("HTTP/1.0 200 OK\r\nX: {}\r\n\r\n", "x".repeat(70000));
        assert!(get(Server(Cursor::new(head.into_bytes()), vec![])).is_err());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0); // nothing left behind
        get(reply("200 OK", &packed)).unwrap();
        assert!(std::fs::read(&to).unwrap() == demo);
    }

    #[test]
    fn premier_and_wingman_are_told_apart() {
        let file = |game_type, b_switched_teams| {
            let reservation = Some(CMsgGccStrike15V2MatchmakingGc2ServerReserve { account_ids: vec![5, 6], game_type: Some(game_type), ..Default::default() });
            let end = CMsgGccStrike15V2MatchmakingServerRoundStats { reservation, b_switched_teams, team_scores: vec![7, 13], kills: vec![1, 20], deaths: vec![2, 10], assists: vec![3, 4], enemy_headshots: vec![0, 13], ..Default::default() };
            CDataGccStrike15V2MatchInfo { matchtime: Some(9), roundstatsall: vec![end], ..Default::default() }.encode_to_vec()
        };
        let m = Past { date: 9000, premier: true, map: "Mirage".into(), score: (13, 7), kills: 20, assists: 4, deaths: 10, mvps: 0, hs: 65, seconds: 0 };
        assert_eq!(read(&file(32776, Some(false)), 6), Some((m.clone(), true)));
        assert_eq!(read(&file(32776, None), 6), Some((Past { premier: false, ..m }, true)));
        assert!(!read(&file(0x100a, None), 6).unwrap().1);
        let both = everybody(&file(32776, None), 6).unwrap();
        assert_eq!(both.iter().map(|p| (p.id.as_str(), p.mine, p.me, p.kills, p.deaths, p.assists, p.hs, p.adr)).collect::<Vec<_>>(),
            [("76561197960265733", false, false, 1, 2, Some(3), Some(0.0), None), ("76561197960265734", true, true, 20, 10, Some(4), Some(65.0), None)]);
        let mut partial = CDataGccStrike15V2MatchInfo::decode(file(32776, None).as_slice()).unwrap();
        partial.roundstatsall[0].assists.pop();
        partial.roundstatsall[0].enemy_headshots.clear();
        let players = everybody(&partial.encode_to_vec(), 6).unwrap();
        assert_eq!((players.len(), players[1].assists, players[0].hs), (2, None, None));
    }

    #[test]
    fn addresses() {
        let (host, path) = address("match730_001234567890123456789_0123456789_202.dem").unwrap();
        assert_eq!((host.as_str(), path.as_str()), ("replay202.valve.net", "/730/001234567890123456789_0123456789.dem.bz2"));
        assert!(address("match730_001234567890123456789_0123456789_202.evil.com/.dem").is_err() && address(r"..\a.dem").is_err());
        assert_eq!((map_of(32776).as_str(), map_of(268435464).as_str(), map_of(0).as_str()), ("Mirage", "Overpass", ""));
    }
}

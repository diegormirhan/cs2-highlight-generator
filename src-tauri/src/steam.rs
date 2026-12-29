//! Steam / CS2 / demo discovery and share-code decoding.
use crate::config::{err, Res};
use regex::Regex;
use std::path::{Path, PathBuf};
use winreg::{enums::*, RegKey};

const STEAMID64_BASE: u64 = 76561197960265728;
const ALPHABET: &str = "ABCDEFGHJKLMNOPQRSTUVWXYZabcdefhijkmnopqrstuvwxyz23456789";

pub fn find_steam() -> Res<PathBuf> {
    let get = |hive, key: &str, value: &str| -> Option<String> {
        RegKey::predef(hive).open_subkey(key).ok()?.get_value(value).ok()
    };
    get(HKEY_CURRENT_USER, r"Software\Valve\Steam", "SteamPath")
        .or_else(|| get(HKEY_LOCAL_MACHINE, r"SOFTWARE\WOW6432Node\Valve\Steam", "InstallPath"))
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .ok_or(tr!("Steam was not found on this PC.", "Steam não encontrada neste PC.").into())
}

/// CS2 install dir (…/Counter-Strike Global Offensive) across all Steam libraries.
pub fn find_cs2(configured: &str) -> Res<PathBuf> {
    if !configured.is_empty() {
        return Ok(PathBuf::from(configured));
    }
    let steam = find_steam()?;
    let vdf = std::fs::read(steam.join("steamapps").join("libraryfolders.vdf")).map_err(err)?;
    let vdf = String::from_utf8_lossy(&vdf).into_owned();
    let mut libs: Vec<PathBuf> = Regex::new(r#""path"\s+"([^"]+)""#).unwrap().captures_iter(&vdf)
        .map(|c| PathBuf::from(c[1].replace(r"\\", r"\"))).collect();
    if libs.is_empty() {
        libs.push(steam);
    }
    for lib in &libs {
        let Ok(acf) = std::fs::read_to_string(lib.join("steamapps").join("appmanifest_730.acf")) else { continue };
        let dir = Regex::new(r#""installdir"\s+"([^"]+)""#).unwrap().captures(&acf)
            .map_or("Counter-Strike Global Offensive".to_string(), |c| c[1].to_string());
        let install = lib.join("steamapps").join("common").join(dir);
        if install.join(r"game\bin\win64\cs2.exe").is_file() {
            return Ok(install);
        }
    }
    Err(tr!("CS2 was not found in the Steam libraries.", "CS2 não encontrado nas bibliotecas da Steam.").into())
}

pub fn replays_dir(cs2: &Path) -> PathBuf {
    cs2.join("game").join("csgo").join("replays")
}

const PART: (&str, &str) = ("cs2hl-", ".part"); // a demo still being written

/// Takes out the unfinished demos of a time when the app ended in the middle, not the one another copy of the app is writing.
pub fn drop_parts(folder: &Path) {
    use std::os::windows::fs::OpenOptionsExt;
    let free = |f: &Path| std::fs::OpenOptions::new().write(true).share_mode(0).open(f).is_ok();
    for f in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = f.file_name().to_string_lossy().into_owned();
        if name.starts_with(PART.0) && name.ends_with(PART.1) && free(&f.path()) { let _ = std::fs::remove_file(f.path()); }
    }
}

/// A download and a scan can both unpack the same replay. Each writes its own
/// temporary file in the destination folder; only the first complete one wins.
pub(crate) fn save_demo(out: &Path, write: impl FnOnce(&mut std::fs::File) -> std::io::Result<u64>) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind};
    let mut tmp = tempfile::Builder::new().prefix(PART.0).suffix(PART.1).tempfile_in(out.parent().unwrap_or(Path::new(".")))?;
    if write(tmp.as_file_mut())? == 0 {
        return Err(Error::new(ErrorKind::InvalidData, "Empty demo"));
    }
    tmp.as_file().sync_all()?;
    match tmp.persist_noclobber(out) {
        Ok(_) => Ok(()),
        Err(e) if e.error.kind() == ErrorKind::AlreadyExists && out.metadata().is_ok_and(|m| m.is_file() && m.len() > 0) => Ok(()),
        Err(e) => Err(e.error),
    }
}

/// foo.dem.bz2 -> foo.dem next to it (once).
pub fn unpack(z: &Path) -> Res<PathBuf> {
    let out = z.with_extension("");
    if !out.exists() {
        let mut src = bzip2::read::MultiBzDecoder::new(std::fs::File::open(z).map_err(err)?);
        if let Err(e) = save_demo(&out, |dst| std::io::copy(&mut src, dst)) {
            return Err(t!("Could not open {}: {e}", "Não consegui abrir {}: {e}", z.display()));
        }
    }
    Ok(out)
}

/// *.dem files, newest first; *.dem.bz2 are unpacked on first sight.
pub fn list_demos(folder: &Path) -> Vec<PathBuf> {
    let files = || std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path());
    for z in files().filter(|p| p.to_string_lossy().ends_with(".dem.bz2")) {
        let _ = unpack(&z);
    }
    let mut out: Vec<_> = files().filter(|p| p.extension().is_some_and(|e| e == "dem"))
        .filter_map(|p| {
            let m = p.metadata().ok()?;
            if !m.is_file() || m.len() == 0 { return None }
            Some((m.modified().ok()?, p))
        }).collect();
    out.sort_by(|a, b| b.cmp(a));
    out.into_iter().map(|(_, p)| p).collect()
}

fn active(value: &str) -> u32 {
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(r"Software\Valve\Steam\ActiveProcess")
        .and_then(|k| k.get_value(value))
        .unwrap_or(0)
}

/// Account id of the logged-in user (the last one, if Steam is closed).
pub fn active_user() -> u32 {
    active("ActiveUser")
}

/// Process id of the Steam that wrote `active_user`.
pub fn active_pid() -> u32 {
    active("pid")
}

/// Logged-in account: registry ActiveUser, else loginusers.vdf MostRecent / newest Timestamp.
pub fn my_steamid64() -> Option<String> {
    let user = active_user();
    if user != 0 {
        return Some((STEAMID64_BASE + user as u64).to_string());
    }
    let vdf = std::fs::read(find_steam().ok()?.join("config").join("loginusers.vdf")).ok()?;
    last_account(&String::from_utf8_lossy(&vdf))
}

/// Steam already wrote these names as `Timestamp` and as `timestamp`.
fn last_account(vdf: &str) -> Option<String> {
    let recent = Regex::new(r#"(?i)"MostRecent"\s+"1""#).unwrap();
    let stamp = Regex::new(r#"(?i)"Timestamp"\s+"(\d+)""#).unwrap();
    Regex::new(r#""(7656\d{13})"\s*\{([^}]*)\}"#).unwrap().captures_iter(vdf)
        .max_by_key(|c| {
            let ts = stamp.captures(&c[2]).and_then(|t| t[1].parse::<u64>().ok()).unwrap_or(0);
            (recent.is_match(&c[2]), ts)
        })
        .map(|c| c[1].to_string())
}

/// Account id of `my_steamid64` (0 if unknown).
pub fn my_account() -> u32 {
    my_steamid64().map_or(0, |id| account(&id))
}

pub fn steamid64(account: u32) -> String {
    (STEAMID64_BASE + account as u64).to_string()
}

pub fn account(steamid64: &str) -> u32 {
    steamid64.parse::<u64>().ok().and_then(|id| id.checked_sub(STEAMID64_BASE)).unwrap_or(0) as u32
}

/// CSGO-XXXXX-XXXXX-XXXXX-XXXXX-XXXXX -> (matchid, outcomeid, token).
pub fn decode_sharecode(code: &str) -> Res<(u64, u64, u16)> {
    let bad = || t!("Invalid share code: {code}", "Share code inválido: {code}");
    let body = code.trim().trim_start_matches("CSGO-").replace('-', "");
    if body.len() != 25 {
        return Err(bad());
    }
    let mut n = [0u8; 19]; // big-endian base-256 accumulator (144 bits + room for the carry)
    for c in body.chars().rev() {
        let mut carry = ALPHABET.find(c).ok_or_else(bad)? as u32;
        for b in n.iter_mut().rev() {
            carry += *b as u32 * ALPHABET.len() as u32;
            *b = carry as u8;
            carry >>= 8;
        }
    }
    let b = &n[1..];
    Ok((u64::from_le_bytes(b[..8].try_into().unwrap()), u64::from_le_bytes(b[8..16].try_into().unwrap()),
        u16::from_le_bytes(b[16..].try_into().unwrap())))
}

/// Valve names files match730_<outcomeid:021>_<…>.dem; matchid is also tried.
pub fn demo_for_sharecode<'a>(demos: &'a [PathBuf], code: &str) -> Res<Option<&'a PathBuf>> {
    let (matchid, outcome, _) = decode_sharecode(code)?;
    let keys = [format!("_{outcome:021}_"), format!("_{matchid:021}_")];
    Ok(demos.iter().find(|d| keys.iter().any(|k| d.to_string_lossy().contains(k.as_str()))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incomplete_replays_are_not_listed() {
        use std::io::{Error, ErrorKind, Write};
        let dir = tempfile::tempdir().unwrap();
        let to = dir.path().join("a.dem");
        for kind in [ErrorKind::StorageFull, ErrorKind::ConnectionReset] {
            let error = save_demo(&to, |f| {
                f.write_all(b"partial")?;
                Err(Error::from(kind))
            }).unwrap_err();
            assert_eq!(error.kind(), kind);
            assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
        }
        assert!(save_demo(&to, |_| Ok(0)).is_err());
        std::fs::write(dir.path().join("invalid.dem.bz2"), b"truncated").unwrap();
        std::fs::write(dir.path().join("empty.dem"), b"").unwrap();
        std::fs::create_dir(dir.path().join("folder.dem")).unwrap();
        assert!(list_demos(dir.path()).is_empty());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 3);
    }

    #[test]
    fn an_interrupted_demo_leaves_when_the_app_opens() {
        let dir = tempfile::tempdir().unwrap();
        let names = || { let mut n: Vec<_> = std::fs::read_dir(dir.path()).unwrap().flatten().map(|f| f.file_name().into_string().unwrap()).collect(); n.sort(); n };
        for other in ["a.dem", "b.part"] { std::fs::write(dir.path().join(other), "x").unwrap() }
        save_demo(&dir.path().join("c.dem"), |_| {
            let part = names().into_iter().find(|n| n.starts_with(PART.0)).unwrap();
            std::fs::write(dir.path().join(part.replace(PART.0, "cs2hl-old")), "x")?; // as one left by a crash
            Ok(0)
        }).unwrap_err();
        assert_eq!(names().len(), 3);
        save_demo(&dir.path().join("d.dem"), |f| { // another copy of the app opens in the middle of this one
            drop_parts(dir.path());
            std::io::Write::write_all(f, b"demo").map(|_| 4)
        }).unwrap();
        assert_eq!(names(), ["a.dem", "b.part", "d.dem"]);
    }

    #[test]
    fn concurrent_replay_writers_keep_the_first_complete_file() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let to = dir.path().join("a.dem");
        save_demo(&to, |later| {
            later.write_all(b"part")?;
            assert!(!to.exists());
            save_demo(&to, |first| { first.write_all(b"winner")?; Ok(6) })?;
            later.write_all(b"two")?;
            Ok(7)
        }).unwrap();
        let cancelled = save_demo(&to, |f| {
            f.write_all(b"cancelled")?;
            Err(std::io::ErrorKind::Interrupted.into())
        });
        assert_eq!(cancelled.unwrap_err().kind(), std::io::ErrorKind::Interrupted);
        assert_eq!(std::fs::read(to).unwrap(), b"winner");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn the_last_account() {
        let file = |name: &str| format!("\"users\" {{ \"76561190000000001\" {{ \"{name}\" \"900\" }} \"76561190000000002\" {{ \"{name}\" \"800\" }} }}");
        for name in ["Timestamp", "timestamp"] { assert_eq!(last_account(&file(name)).unwrap(), "76561190000000001") }
        assert_eq!(last_account(&file("timestamp").replace("\"800\"", "\"800\" \"mostrecent\" \"1\"")).unwrap(), "76561190000000002");
    }

    #[test]
    fn sharecode() {
        let code = "CSGO-8pHfp-J4aSD-DqENc-2WUVd-SbvhN";
        assert_eq!(decode_sharecode(code).unwrap(), (1111111111111111111, 1234567890123456789, 12345));
        assert!(decode_sharecode("CSGO-nope").is_err() && decode_sharecode(&"0".repeat(25)).is_err());
        let demos = [PathBuf::from("match730_001234567890123456789_0123456789_202.dem"), PathBuf::from("match730_1_1_1.dem")];
        assert_eq!(demo_for_sharecode(&demos, code).unwrap(), Some(&demos[0]));
        assert_eq!(demo_for_sharecode(&demos[1..], code).unwrap(), None);
    }
}

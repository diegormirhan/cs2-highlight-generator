//! The programs the app works with: which ones this PC has, and how to get the others from where they are published.
use crate::config::{app_dir, base, err, installed, skins_dll, Res, Settings};
use crate::post::command;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// What can be downloaded: id, GitHub project, the file of its last release (start, end), and the program in it.
const GET: [(&str, &str, (&str, &str), &str); 4] = [
    ("ffmpeg", "GyanD/codexffmpeg", ("ffmpeg-", "-full_build.zip"), "ffmpeg.exe"),
    ("hlae", "advancedfx/advancedfx", ("hlae_", ".zip"), "HLAE.exe"),
    ("ytdlp", "yt-dlp/yt-dlp", ("yt-dlp.exe", ""), "yt-dlp.exe"),
    ("deno", "denoland/deno", ("deno-x86_64-pc-windows-msvc", ".zip"), "deno.exe"),
];

/// One that Settings installed, or that is in the PATH.
pub fn program(id: &str, file: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::iter::once(installed(id)).chain(std::env::split_paths(&path)).map(|d| d.join(file)).find(|p| p.is_file())
}

pub fn list(s: &Settings) -> Vec<Value> {
    let one = |id: &str, name: &str, why: &str, path: Option<PathBuf>, bundled: bool| {
        json!({ "id": id, "name": name, "why": why, "path": path, "bundled": bundled })
    };
    vec![
        one("ffmpeg", "FFmpeg", tr!("Puts the videos together, records clips and converts music", "Montar os vídeos, gravar clipes e converter músicas"), s.ffmpeg_path().ok(), false),
        one("hlae", "HLAE", tr!("Records CS2 in the background", "Gravar o CS2 em segundo plano"), s.hlae().ok(), false),
        // comes with the app: without it, its folder was changed
        one("demotools2", "DemoTools2", tr!("Skins and HUD in the videos", "Skins e HUD nos vídeos"), skins_dll(), true),
        one("ytdlp", "yt-dlp", tr!("Downloads music and videos", "Baixar músicas e vídeos"), program("ytdlp", "yt-dlp.exe"), false),
        one("deno", "Deno", tr!("yt-dlp needs it for YouTube", "O yt-dlp precisa dele no YouTube"), program("deno", "deno.exe"), false),
    ]
}

/// (address, size, SHA-256) of the file of the last release.
fn release(project: &str, (start, end): (&str, &str)) -> Res<(String, u64, String)> {
    pick(&latest(project)?, start, end).ok_or_else(|| t!("Could not find the file of {project} on GitHub.", "Não achei o arquivo de {project} no GitHub."))
}

/// What GitHub says about the last release.
pub fn latest(project: &str) -> Res<Value> {
    let out = curl(&["--max-time", "30", "-H", "Accept: application/vnd.github+json", &format!("https://api.github.com/repos/{project}/releases/latest")])?;
    serde_json::from_slice(&out).map_err(err)
}

pub fn pick(release: &Value, start: &str, end: &str) -> Option<(String, u64, String)> {
    release["assets"].as_array()?.iter().find_map(|a| {
        a["name"].as_str().filter(|n| n.starts_with(start) && n.ends_with(end))?;
        let url = a["browser_download_url"].as_str().filter(|u| u.starts_with("https://github.com/"))?;
        Some((url.into(), a["size"].as_u64()?, a["digest"].as_str()?.strip_prefix("sha256:")?.to_lowercase()))
    })
}

/// The one that comes with Windows 10 and 11.
pub fn system(exe: &str) -> PathBuf {
    PathBuf::from(std::env::var_os("SystemRoot").unwrap_or(r"C:\Windows".into())).join("System32").join(exe)
}

pub fn curl(args: &[&str]) -> Res<Vec<u8>> {
    let o = command(&system("curl.exe")).args(["-sSfL", "--proto", "=https", "--retry", "2", "-A", "CS2-Highlights"]).args(args).output().map_err(err)?;
    if o.status.success() { Ok(o.stdout) } else { Err(t!("The download failed. Check your internet and try again. ({})", "O download falhou. Confira a internet e tente de novo. ({})", String::from_utf8_lossy(&o.stderr).trim())) }
}

pub fn sha256(file: &Path) -> Res<String> {
    let (mut hash, mut f) = (Sha256::new(), std::fs::File::open(file).map_err(err)?);
    let mut part = vec![0; 1 << 20];
    loop {
        match std::io::Read::read(&mut f, &mut part).map_err(err)? {
            0 => return Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect()),
            n => hash.update(&part[..n]),
        }
    }
}

/// Downloads `url` to `file`, which stays only if it is what was published. `progress(done)`, in bytes.
pub fn fetch(url: &str, size: u64, hash: &str, file: &Path, progress: &(dyn Fn(u64) + Sync)) -> Res<()> {
    std::thread::scope(|s| {
        let get = s.spawn(|| curl(&["-o", &file.to_string_lossy(), url]));
        while !get.is_finished() {
            progress(file.metadata().map_or(0, |m| m.len()).min(size));
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
        get.join().unwrap()
    })?;
    if sha256(file)? != hash {
        let _ = std::fs::remove_file(file);
        return Err(tr!("The file that arrived is not the one published, so it was not installed. Try again.", "O arquivo chegou diferente do publicado, então não instalei. Tente de novo.").into());
    }
    Ok(())
}

/// The folder that has `file`, in `dir` or below.
fn holder(dir: &Path, file: &str) -> Option<PathBuf> {
    if dir.join(file).is_file() {
        return Some(dir.into());
    }
    std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).filter(|p| p.is_dir()).find_map(|d| holder(&d, file))
}

/// Downloads and puts in place each of `ids`, one by one. `progress(id, done, total)`, in bytes; (id, 0, 0) = finished.
pub fn install(ids: &[String], progress: &(dyn Fn(&str, u64, u64) + Sync)) -> Res<()> {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.try_lock().map_err(|_| tr!("An installation is already running. Wait for it to finish.", "Já estou instalando. Espere terminar."))?;
    for &(id, project, name, exe) in GET.iter().filter(|g| ids.iter().any(|i| i == g.0)) {
        let (url, size, hash) = release(project, name)?;
        std::fs::create_dir_all(app_dir().join("tools")).map_err(err)?;
        let tmp = tempfile::tempdir_in(app_dir().join("tools")).map_err(err)?; // same disk, to be moved at once
        let file = tmp.path().join(url.rsplit('/').next().unwrap_or("file"));
        fetch(&url, size, &hash, &file, &|done| progress(id, done, size))?;
        let from = tmp.path().join("new");
        std::fs::create_dir(&from).map_err(err)?;
        if file.extension().is_some_and(|e| e == "zip") {
            let o = command(&system("tar.exe")).arg("-xf").arg(&file).arg("-C").arg(&from).output().map_err(err)?;
            if !o.status.success() {
                return Err(t!("Could not open the downloaded file: {}", "Não consegui abrir o arquivo baixado: {}", String::from_utf8_lossy(&o.stderr).trim()));
            }
        } else {
            std::fs::rename(&file, from.join(exe)).map_err(err)?;
        }
        let from = holder(&from, exe).ok_or_else(|| t!("{exe} was not in the downloaded file.", "{exe} não veio no arquivo baixado."))?;
        let to = installed(id);
        if to.exists() {
            std::fs::remove_dir_all(&to).map_err(|e| t!("Close what is using {exe} and try again. ({e})", "Feche o que está usando {exe} e tente de novo. ({e})"))?;
        }
        std::fs::rename(&from, &to).map_err(err)?;
        progress(id, 0, 0);
    }
    Ok(())
}

/// Puts what was installed, and what came with the app, in front of the PATH of a program that calls them by name.
pub fn path_for(c: &mut std::process::Command) {
    let old = std::env::var_os("PATH").unwrap_or_default();
    let own = [installed("deno"), installed("ffmpeg"), base().join("ffmpeg")];
    if let Ok(all) = std::env::join_paths(own.into_iter().chain(std::env::split_paths(&old))) {
        c.env("PATH", all);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_published_file() {
        let asset = |n: &str, url: &str| json!({ "name": n, "size": 7, "digest": "sha256:AB12", "browser_download_url": format!("{url}/{n}") });
        let r = json!({ "assets": [asset("ffmpeg-9.1-full_build-shared.zip", "https://github.com/x"), asset("ffmpeg-9.1-full_build.zip", "https://github.com/x"), asset("yt-dlp.exe", "https://example.com")] });
        assert_eq!(pick(&r, "ffmpeg-", "-full_build.zip"), Some(("https://github.com/x/ffmpeg-9.1-full_build.zip".into(), 7, "ab12".into())));
        assert_eq!((pick(&r, "yt-dlp.exe", ""), pick(&r, "hlae_", ".zip")), (None, None)); // from elsewhere; not there
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("a/bin")).unwrap();
        std::fs::write(d.path().join("a/bin/x.exe"), "abc").unwrap();
        let found = holder(d.path(), "x.exe").unwrap();
        assert_eq!(sha256(&found.join("x.exe")).unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }
}

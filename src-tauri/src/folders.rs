//! Changing a folder in the settings takes along what the app keeps in it: videos, clips, replays, recordings and songs. Other files stay.
use crate::config::{err, Res, Settings};
use crate::{clips, library, replay, songs};
use std::fs;
use std::io::{self, Read, Write};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};
use std::path::{Path, PathBuf};

type List = fn(&Path) -> Vec<PathBuf>;

/// The folders of `s`, and what the app keeps in each.
fn homes(s: &Settings) -> [(PathBuf, List); 5] {
    [
        (PathBuf::from(&s.output_dir), library::matches),
        (clips::folder(s), |d| clips::saved(d).into_iter().map(|c| c.path).collect()),
        (replay::folder(s), |d| replay::list(d, replay::REPLAY).into_iter().map(|r| r.path).collect()),
        (PathBuf::from(&s.download_dir), songs::all),
        (replay::recordings(s), |d| replay::list(d, replay::RECORDING).into_iter().map(|r| r.path).collect()),
    ]
}

/// The part of the settings that says where things are, for the interface.
pub fn chosen(s: &Settings) -> serde_json::Value {
    serde_json::json!({ "output_dir": s.output_dir, "download_dir": s.download_dir, "clips": s.clips, "replay": s.replay, "record": s.record })
}

fn same(a: &Path, b: &Path) -> bool {
    a == b || a.canonicalize().ok().zip(b.canonicalize().ok()).is_some_and(|(a, b)| a == b)
}

#[derive(Default)]
struct Size {
    files: usize,
    bytes: u64,
}

impl Size {
    fn add(&mut self, path: &Path) {
        if path.is_dir() {
            for entry in fs::read_dir(path).into_iter().flatten().flatten() {
                self.add(&entry.path());
            }
        } else {
            self.files += 1;
            self.bytes += path.metadata().map_or(0, |m| m.len());
        }
    }
}

fn size(old: &Settings, new: &Settings) -> Size {
    let mut size = Size::default();
    for ((from, list), (to, _)) in homes(old).into_iter().zip(homes(new)) {
        if !same(&from, &to) {
            for path in list(&from) { size.add(&path) }
        }
    }
    size
}

pub fn count(old: &Settings, new: &Settings) -> usize {
    size(old, new).files
}

#[derive(serde::Serialize)]
pub struct Progress {
    pub percent: u64,
    pub moved: usize,
    pub total: usize,
    pub file: String,
}

#[derive(Default)]
pub struct Transfer<'a> {
    pub problems: Vec<String>,
    total: Size,
    done: Size,
    report: Option<&'a mut dyn FnMut(Progress)>,
    last: Option<Instant>,
    stop: Option<&'a AtomicBool>, // the app is closing: what did not move yet stays where it is, whole
}

impl Transfer<'_> {
    fn update(&mut self, path: &Path, copying: u64) {
        let Some(report) = &mut self.report else { return };
        if self.last.is_some_and(|t| t.elapsed() < Duration::from_millis(100)) { return }
        self.last = Some(Instant::now());
        let (at, end) = if self.total.bytes > 0 {
            (self.done.bytes + copying, self.total.bytes)
        } else {
            (self.done.files as u64, self.total.files.max(1) as u64)
        };
        // 100% belongs to the command result, after the file and settings are committed.
        report(Progress {
            percent: (at.saturating_mul(100) / end).min(99),
            moved: self.done.files,
            total: self.total.files,
            file: path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
        });
    }

    pub fn take(&mut self, from: &Path, to: &Path) -> bool {
        let stop = self.stop;
        let go_on = || !stop.is_some_and(|s| s.load(Relaxed));
        if !go_on() { return false }
        self.update(from, 0);
        match move_file(from, to, |bytes| { self.update(from, bytes); go_on() }) {
            Ok(bytes) => {
                self.done.files += 1;
                self.done.bytes += bytes;
                true
            }
            Err(e) => {
                self.problems.push(format!("{}: {e}", from.display()));
                false
            }
        }
    }
}

fn move_file(from: &Path, to: &Path, progress: impl FnMut(u64) -> bool) -> io::Result<u64> {
    let bytes = from.metadata()?.len();
    if to.try_exists()? { return Err(io::ErrorKind::AlreadyExists.into()) }
    if fs::rename(from, to).is_ok() { return Ok(bytes) }
    copy_then_remove(from, to, progress)
}

// A unique temporary file lets us report large copies without exposing partial
// videos or overwriting an existing .part file. Keep the source until sync.
// `progress` answers whether to go on; the temporary file leaves by itself.
fn copy_then_remove(from: &Path, to: &Path, mut progress: impl FnMut(u64) -> bool) -> io::Result<u64> {
    let mut input = fs::File::open(from)?;
    let meta = input.metadata()?;
    let mut temp = tempfile::NamedTempFile::new_in(to.parent().unwrap_or(Path::new(".")))?;
    let mut block = vec![0; 1024 * 1024];
    let mut copied = 0;
    loop {
        let n = input.read(&mut block)?;
        if n == 0 { break }
        temp.write_all(&block[..n])?;
        copied += n as u64;
        if !progress(copied) { return Err(io::ErrorKind::Interrupted.into()) }
    }
    if copied != meta.len() { return Err(io::ErrorKind::InvalidData.into()) }
    if let Ok(time) = meta.modified() { temp.as_file().set_modified(time)? }
    temp.as_file().sync_all()?;
    drop(input);
    let done = temp.persist_noclobber(to).map_err(|e| e.error)?;
    if let Err(e) = done.sync_all() { // its new name too, before the source leaves
        drop(done);
        let _ = fs::remove_file(to);
        return Err(e);
    }
    drop(done);
    if let Err(e) = fs::remove_file(from) {
        if matches!(from.try_exists(), Ok(true)) { let _ = fs::remove_file(to); }
        return Err(e);
    }
    Ok(copied)
}

/// Makes the folders of `new`, or tells why they do not work: nothing has moved yet.
pub fn prepare(old: &Settings, new: &Settings) -> Res<()> {
    for ((from, list), (to, _)) in homes(old).iter().zip(homes(new)).filter(|(a, b)| !same(&a.0, &b.0)) {
        fs::create_dir_all(&to).map_err(|e| t!("Could not use the folder {}: {e}", "Não consegui usar a pasta {}: {e}", to.display()))?;
        let to = to.canonicalize().map_err(err)?;
        if list(from).iter().any(|p| p.canonicalize().is_ok_and(|p| to.starts_with(p))) {
            return Err(tr!("Choose a folder that is not inside the one of a match.", "Escolha uma pasta que não esteja dentro da de uma partida.").into());
        }
    }
    Ok(())
}

/// Report progress to this caller only, including default subfolders that follow the videos.
pub fn bring(old: &Settings, new: &mut Settings, stop: &AtomicBool, mut report: impl FnMut(Progress)) -> (usize, usize, Vec<String>) {
    let mut tx = Transfer { total: size(old, new), report: Some(&mut report), stop: Some(stop), ..Default::default() };
    for (n, ((from, list), (to, _))) in homes(old).into_iter().zip(homes(new)).enumerate() {
        if same(&from, &to) { continue }
        match n {
            0 => library::relocate(&from, &to, &mut tx),
            3 => songs::relocate(&from, &to, &mut new.music, &mut tx),
            _ => clips::relocate(list(&from), &to, &mut tx),
        };
        let _ = fs::remove_dir(&from); // only when nothing is left in it
    }
    (tx.done.files, tx.total.files.saturating_sub(tx.done.files), tx.problems)
}

/// Moves a folder and all in it, never over a file that is already there.
pub fn carry(from: &Path, to: &Path, tx: &mut Transfer) -> usize {
    if !to.exists() {
        let mut all = Size::default();
        all.add(from);
        if fs::rename(from, to).is_ok() {
            tx.done.files += all.files;
            tx.done.bytes += all.bytes;
            tx.update(from, 0);
            return all.files;
        }
    }
    if let Err(e) = fs::create_dir_all(to) { tx.problems.push(format!("{}: {e}", to.display())); return 0 }
    let mut moved = 0;
    for e in fs::read_dir(from).into_iter().flatten().flatten() {
        let (a, b) = (e.path(), to.join(e.file_name()));
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            moved += carry(&a, &b, tx);
        } else if b.exists() {
            tx.problems.push(t!("{} is already there", "{} já está lá", b.display()));
        } else {
            moved += usize::from(tx.take(&a, &b));
        }
    }
    let _ = fs::remove_dir(from);
    moved
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_large_copy_reports_bytes_and_does_not_overwrite_existing_files() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("source.mp4");
        let to = dir.path().join("video.mp4");
        let partial = dir.path().join("video.part");
        let data = vec![42; 3 * 1024 * 1024 + 23];
        fs::write(&from, &data).unwrap();
        fs::write(&partial, b"existing").unwrap();
        let mut samples = vec![];
        copy_then_remove(&from, &to, |n| { samples.push(n); true }).unwrap();
        assert!(samples.len() > 1 && samples.windows(2).all(|w| w[0] < w[1]));
        assert_eq!(samples.last(), Some(&(data.len() as u64)));
        assert!(!from.exists() && fs::read(&to).unwrap() == data);
        fs::write(&from, b"other").unwrap();
        assert!(copy_then_remove(&from, &to, |_| true).is_err());
        assert!(copy_then_remove(&from, &dir.path().join("stopped.mp4"), |_| false).is_err()); // and nothing is left of it: 3 files below
        assert_eq!(fs::read(&from).unwrap(), b"other");
        assert_eq!(fs::read(&partial).unwrap(), b"existing");
        assert!(fs::read(&to).unwrap() == data);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 3);
    }

    #[test]
    fn progress_counts_committed_files_and_in_flight_bytes() {
        let mut events = vec![];
        let mut send = |event| events.push(event);
        let mut tx = Transfer {
            report: Some(&mut send), total: Size { files: 2, bytes: 400 },
            done: Size { files: 1, bytes: 100 }, ..Default::default()
        };
        let file = Path::new("replays/video.mp4");
        tx.update(file, 100);
        tx.last = None;
        tx.update(file, 300);
        assert_eq!((events[0].percent, events[0].moved, events[0].total), (50, 1, 2));
        assert_eq!(events[0].file, "video.mp4");
        assert_eq!(events[1].percent, 99);
    }

    #[test]
    fn a_folder_takes_only_what_is_of_the_app() {
        // the new one next to the code: where the project is on another disk than TEMP, the copy is tested too
        let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap());
        let of = |d: &Path| Settings { output_dir: d.join("Videos").to_string_lossy().into(), download_dir: d.join("Songs").to_string_lossy().into(), ..Default::default() };
        let (old, mut new) = (of(a.path()), of(b.path()));
        let game = "Videos/2026-12-21_1713_de_mirage";
        for f in [&format!("{game}/meus_highlights.mp4"), &format!("{game}/meu_pov/R01.mp4"), "Videos/mine/holiday.mp4", "Videos/Clips/2026-12-16_19-24-40_Dust2_3K.mp4", "Videos/Clips/notes.txt",
            "Videos/Replays/Replay_2026-01-02_10-20-30_Discord_5m00s.mp4", "Videos/Recordings/Recording_2026-01-02_10-20-30_Discord_90m00s.mp4", "Songs/a.mp3", "Songs/a.txt", "Songs/list.pdf"] {
            let f = a.path().join(f);
            fs::create_dir_all(f.parent().unwrap()).unwrap();
            fs::write(&f, if f.ends_with("a.txt") { "NoCopyrightSounds" } else { "x" }).unwrap();
        }
        new.music = a.path().join("Songs").join("a.mp3").to_string_lossy().into();
        assert_eq!((count(&old, &new), count(&old, &old)), (7, 0));
        assert!(prepare(&old, &Settings { output_dir: a.path().join(game).join("in").to_string_lossy().into(), ..old.clone() }).is_err());
        prepare(&old, &new).unwrap();
        // the videos by themselves: their list is of the test of library.rs
        let mut bad = Transfer::default();
        assert_eq!(library::matches(Path::new(&old.output_dir)).iter().map(|m| carry(m, &Path::new(&new.output_dir).join(m.file_name().unwrap()), &mut bad)).sum::<usize>(), 2);
        assert_eq!(songs::relocate(Path::new(&old.download_dir), Path::new(&new.download_dir), &mut new.music, &mut bad), 2);
        assert_eq!(clips::relocate(homes(&old)[1].1(&clips::folder(&old)), &clips::folder(&new), &mut bad), 1);
        assert_eq!(clips::relocate(homes(&old)[2].1(&replay::folder(&old)), &replay::folder(&new), &mut bad), 1);
        assert_eq!(clips::relocate(homes(&old)[4].1(&replay::recordings(&old)), &replay::recordings(&new), &mut bad), 1);
        assert_eq!(bad.done.files, 7);
        assert!(bad.problems.is_empty() && b.path().join(game).join("meu_pov/R01.mp4").is_file() && Path::new(&new.music) == b.path().join("Songs").join("a.mp3"), "{:?}", bad.problems);
        assert!(count(&old, &new) == 0 && ["Videos/mine/holiday.mp4", "Videos/Clips/notes.txt", "Songs/list.pdf"].iter().all(|f| a.path().join(f).is_file()));
        // back, where one of the files is there again: it stays as it is, and the other one too
        fs::create_dir_all(a.path().join(game)).unwrap();
        fs::write(a.path().join(game).join("meus_highlights.mp4"), "mine").unwrap();
        assert_eq!((carry(&b.path().join(game), &a.path().join(game), &mut bad), bad.problems.len()), (1, 1));
        assert!(fs::read_to_string(a.path().join(game).join("meus_highlights.mp4")).unwrap() == "mine" && b.path().join(game).join("meus_highlights.mp4").is_file());
    }
}

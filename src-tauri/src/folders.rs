//! Changing a folder in the settings takes along what the app keeps in it: videos, clips, replays and songs. Other files stay.
use crate::config::{err, Res, Settings};
use crate::{clips, library, replay, songs};
use std::fs;
use std::path::{Path, PathBuf};

type List = fn(&Path) -> Vec<PathBuf>;

/// The folders of `s`, and what the app keeps in each.
fn homes(s: &Settings) -> [(PathBuf, List); 4] {
    [
        (PathBuf::from(&s.output_dir), library::matches),
        (clips::folder(s), |d| clips::saved(d).into_iter().map(|c| c.path).collect()),
        (replay::folder(s), |d| replay::list(d).into_iter().map(|r| r.path).collect()),
        (PathBuf::from(&s.download_dir), songs::all),
    ]
}

fn same(a: &Path, b: &Path) -> bool {
    a == b || a.canonicalize().ok().zip(b.canonicalize().ok()).is_some_and(|(a, b)| a == b)
}

fn files(path: &Path) -> usize {
    if path.is_dir() { fs::read_dir(path).into_iter().flatten().flatten().map(|e| files(&e.path())).sum() } else { 1 }
}

/// How many files go along when `old` becomes `new`.
pub fn count(old: &Settings, new: &Settings) -> usize {
    homes(old).iter().zip(homes(new)).filter(|(a, b)| !same(&a.0, &b.0)).flat_map(|(a, _)| a.1(&a.0)).map(|p| files(&p)).sum()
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

/// Takes the files along, and the song of the settings with them. Returns how many moved; what did not is in `problems`.
pub fn bring(old: &Settings, new: &mut Settings, problems: &mut Vec<String>) -> usize {
    let mut moved = 0;
    for (n, ((from, list), (to, _))) in homes(old).into_iter().zip(homes(new)).enumerate() {
        if same(&from, &to) { continue }
        moved += match n {
            0 => library::relocate(&from, &to, problems),
            3 => songs::relocate(&from, &to, &mut new.music, problems),
            _ => clips::relocate(list(&from), &to, problems),
        };
        let _ = fs::remove_dir(&from); // only when nothing is left in it
    }
    moved
}

/// Moves a folder and all in it, never over a file that is already there.
pub fn carry(from: &Path, to: &Path, problems: &mut Vec<String>) -> usize {
    let all = files(from);
    if !to.exists() && fs::rename(from, to).is_ok() { return all }
    if let Err(e) = fs::create_dir_all(to) { problems.push(e.to_string()); return 0 }
    let mut moved = 0;
    for e in fs::read_dir(from).into_iter().flatten().flatten() {
        let (a, b) = (e.path(), to.join(e.file_name()));
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            moved += carry(&a, &b, problems);
        } else if b.exists() {
            problems.push(t!("{} is already there", "{} já está lá", b.display()));
        } else {
            match clips::carry(&a, &b) { Ok(()) => moved += 1, Err(e) => problems.push(e.to_string()) }
        }
    }
    let _ = fs::remove_dir(from);
    moved
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_takes_only_what_is_of_the_app() {
        // the new one next to the code: where the project is on another disk than TEMP, the copy is tested too
        let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap());
        let of = |d: &Path| Settings { output_dir: d.join("Videos").to_string_lossy().into(), download_dir: d.join("Songs").to_string_lossy().into(), ..Default::default() };
        let (old, mut new) = (of(a.path()), of(b.path()));
        let game = "Videos/2026-12-21_1713_de_mirage";
        for f in [&format!("{game}/meus_highlights.mp4"), &format!("{game}/meu_pov/R01.mp4"), "Videos/mine/holiday.mp4", "Videos/Clips/2026-12-16_19-24-40_Dust2_3K.mp4", "Videos/Clips/notes.txt",
            "Videos/Replays/Replay_2026-01-02_10-20-30_Discord_5m00s.mp4", "Songs/a.mp3", "Songs/a.txt", "Songs/list.pdf"] {
            let f = a.path().join(f);
            fs::create_dir_all(f.parent().unwrap()).unwrap();
            fs::write(&f, if f.ends_with("a.txt") { "NoCopyrightSounds" } else { "x" }).unwrap();
        }
        new.music = a.path().join("Songs").join("a.mp3").to_string_lossy().into();
        assert_eq!((count(&old, &new), count(&old, &old)), (6, 0));
        assert!(prepare(&old, &Settings { output_dir: a.path().join(game).join("in").to_string_lossy().into(), ..old.clone() }).is_err());
        prepare(&old, &new).unwrap();
        // the videos by themselves: their list is of the test of library.rs
        let mut bad = vec![];
        assert_eq!(library::matches(Path::new(&old.output_dir)).iter().map(|m| carry(m, &Path::new(&new.output_dir).join(m.file_name().unwrap()), &mut bad)).sum::<usize>(), 2);
        assert_eq!(songs::relocate(Path::new(&old.download_dir), Path::new(&new.download_dir), &mut new.music, &mut bad), 2);
        assert_eq!(clips::relocate(homes(&old)[1].1(&clips::folder(&old)), &clips::folder(&new), &mut bad), 1);
        assert_eq!(clips::relocate(homes(&old)[2].1(&replay::folder(&old)), &replay::folder(&new), &mut bad), 1);
        assert!(bad.is_empty() && b.path().join(game).join("meu_pov/R01.mp4").is_file() && Path::new(&new.music) == b.path().join("Songs").join("a.mp3"), "{bad:?}");
        assert!(count(&old, &new) == 0 && ["Videos/mine/holiday.mp4", "Videos/Clips/notes.txt", "Songs/list.pdf"].iter().all(|f| a.path().join(f).is_file()));
        // back, where one of the files is there again: it stays as it is, and the other one too
        fs::create_dir_all(a.path().join(game)).unwrap();
        fs::write(a.path().join(game).join("meus_highlights.mp4"), "mine").unwrap();
        assert_eq!((carry(&b.path().join(game), &a.path().join(game), &mut bad), bad.len()), (1, 1));
        assert!(fs::read_to_string(a.path().join(game).join("meus_highlights.mp4")).unwrap() == "mine" && b.path().join(game).join("meus_highlights.mp4").is_file());
    }
}

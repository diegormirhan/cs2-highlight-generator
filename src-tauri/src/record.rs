//! Record: films the window of one app from Start to Stop, with the recorder of the replays, and writes all of it to one file.
use crate::audio::clock;
use crate::config::{app_dir, Res, Settings};
use crate::replay::{recordings, trim, warnings, write, Buffer, Filming, RECORDING};
use crate::win;
use serde::Serialize;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

/// Where the pieces wait for Stop.
/// shortcut: they are lost if the app crashes or the PC turns off; write them as they come if that ever hurts.
fn waiting() -> PathBuf {
    app_dir().join("recording")
}

#[derive(Clone, Default, PartialEq, Serialize)]
pub struct Status {
    state: &'static str, // "" | recording | waiting (for the window) | paused (minimized, no pictures) | saving | failed (not saved, and kept)
    app: String,
    problem: String,
    seconds: f64,
}

type Film = Option<JoinHandle<()>>;

#[derive(Default)]
pub struct Record {
    status: Mutex<Status>,
    buffer: Mutex<Buffer>,
    film: Mutex<Film>, // held while saving
    stop: AtomicBool,
    key: Mutex<(String, String)>, // the shortcut and its problem
}

impl Record {
    pub fn working(&self) -> bool {
        self.film.try_lock().map_or(true, |f| f.is_some())
    }

    pub fn status(&self) -> Status {
        let seconds = self.buffer.lock().unwrap_or_else(|e| e.into_inner()).seconds();
        let mut s = self.status.lock().unwrap().clone();
        if s.problem.is_empty() { s.problem = self.key.lock().unwrap().1.clone() }
        Status { seconds, ..s }
    }

    fn say(&self, handle: &AppHandle, state: &'static str, app: &str, problem: String) {
        let new = Status { state, app: app.into(), problem, seconds: 0.0 };
        if std::mem::replace(&mut *self.status.lock().unwrap(), new.clone()) != new {
            let _ = handle.emit("record", ());
        }
    }

    /// Whose turn it is; None: a recording is being saved.
    fn turn(&self) -> Res<MutexGuard<'_, Film>> {
        self.film.try_lock().map_err(|_| tr!("The last recording is still being saved.", "A última gravação ainda está sendo salva.").into())
    }
}

/// With the options of now: changing them later is for the next one.
pub fn start(handle: &AppHandle, log: fn(&str)) -> Res<()> {
    let shared = handle.state::<Record>();
    let mut film = shared.turn()?;
    if film.is_some() {
        return Err(tr!("It is already recording.", "Já está gravando.").into());
    }
    if !shared.buffer.lock().unwrap().takes.is_empty() {
        return Err(tr!("Save or discard the last recording first.", "Salve ou descarte a última gravação antes.").into());
    }
    let s = Settings::load();
    s.ffmpeg_path()?;
    shared.stop.store(false, Relaxed);
    shared.say(handle, "waiting", &s.record.app, String::new());
    let handle = handle.clone();
    *film = Some(std::thread::spawn(move || {
        let shared = handle.state::<Record>();
        let (mut filming, mut checked) = (Filming::new(waiting()), -100.0);
        while !shared.stop.load(Relaxed) {
            std::thread::sleep(Duration::from_millis(200));
            let slow = clock() - checked > 2.0;
            if slow { checked = clock() }
            let mut buffer = shared.buffer.lock().unwrap();
            filming.step(&mut buffer, &s, &s.record, f64::INFINITY, slow, log);
            let [warning, still] = warnings(&buffer);
            let state = filming.state(&buffer);
            drop(buffer);
            shared.say(&handle, state, &s.record.app, [filming.trouble.clone(), warning, still].into_iter().find(|p| !p.is_empty()).unwrap_or_default());
        }
    }));
    Ok(())
}

pub fn stop(handle: &AppHandle, log: fn(&str)) -> Res<PathBuf> {
    save(handle, handle.state::<Record>().turn()?, log)
}

/// Writes all that was filmed. What cannot be saved is kept, to try again.
fn save(handle: &AppHandle, mut film: MutexGuard<Film>, log: fn(&str)) -> Res<PathBuf> {
    let shared = handle.state::<Record>();
    let s = Settings::load();
    let app = shared.status.lock().unwrap().app.clone();
    shared.say(handle, "saving", &app, String::new());
    shared.stop.store(true, Relaxed);
    if film.take().is_some_and(|f| f.join().is_err()) { log("The recording stopped because of an error.") }
    let takes = {
        let mut buffer = shared.buffer.lock().unwrap_or_else(|e| e.into_inner());
        buffer.stop(clock());
        buffer.takes = trim(std::mem::take(&mut buffer.takes), f64::INFINITY);
        buffer.takes.clone()
    };
    shared.buffer.clear_poison();
    if takes.is_empty() {
        shared.say(handle, "", "", String::new());
        return Err(tr!("Nothing was recorded: no picture of the window came.", "Nada foi gravado: não chegou nenhuma imagem da janela.").into());
    }
    let made = std::panic::catch_unwind(|| write(&takes, &s.ffmpeg_path()?, &recordings(&s), RECORDING, &app, chrono::Local::now()))
        .unwrap_or_else(|_| Err(tr!("The app ran into an unexpected error. The log has the details.", "O app encontrou um erro inesperado. O log tem os detalhes.").into()));
    match &made {
        Ok(_) => {
            *shared.buffer.lock().unwrap() = Buffer::default(); // its files go with it
            shared.say(handle, "", "", String::new());
        }
        Err(e) => {
            log(e);
            shared.say(handle, "failed", &app, e.clone());
        }
    }
    made
}

/// Throws away what could not be saved.
pub fn discard(handle: &AppHandle) -> Res<()> {
    let shared = handle.state::<Record>();
    let film = shared.turn()?;
    if film.is_none() {
        *shared.buffer.lock().unwrap() = Buffer::default();
        shared.say(handle, "", "", String::new());
    }
    Ok(())
}

/// Before the app closes: saves what is being recorded, or says why it could not.
pub fn finish(handle: &AppHandle, log: fn(&str)) -> Res<()> {
    let shared = handle.state::<Record>();
    let film = shared.film.lock().unwrap(); // waits for the one being saved
    let filming = film.is_some();
    if !filming && shared.buffer.lock().unwrap().takes.is_empty() { return Ok(()) }
    let made = save(handle, film, log);
    if shared.buffer.lock().unwrap().takes.is_empty() { Ok(()) } else { made.map(drop) }
}

pub fn init(handle: &AppHandle, log: fn(&str)) {
    let _ = fs::remove_dir_all(waiting());
    shortcut(handle, Settings::load().record.key, log);
}

/// One key starts and stops, with a sound as nothing shows on the screen. None at first.
pub fn shortcut(handle: &AppHandle, key: String, log: fn(&str)) {
    let handle = handle.clone();
    std::thread::spawn(move || { // registering waits for the main thread
        let shared = handle.state::<Record>();
        let mut held = shared.key.lock().unwrap();
        if held.0 == key { return }
        if !held.0.is_empty() && held.1.is_empty() {
            let _ = handle.global_shortcut().unregister(held.0.as_str()); // only its own
        }
        *held = (key.clone(), String::new());
        if key.is_empty() { return }
        let done = handle.global_shortcut().on_shortcut(key.as_str(), move |h, _, e| {
            if e.state == ShortcutState::Pressed {
                let h = h.clone();
                std::thread::spawn(move || {
                    let filming = h.state::<Record>().turn().map(|f| f.is_some());
                    let done = filming.and_then(|on| if on { stop(&h, log).map(drop) } else { start(&h, log) });
                    match done {
                        Ok(()) => { win::chime(&Settings::load().clips.chime); }
                        Err(e) => log(&format!("Record shortcut: {e}")),
                    }
                });
            }
        });
        if let Err(e) = done {
            log(&format!("Shortcut {key}: {e}"));
            held.1 = tr!("Another program, or another tab, already uses that shortcut. Choose another key.", "Outro programa, ou outra aba, já usa esse atalho. Escolha outra tecla.").into();
        }
        drop(held);
        let _ = handle.emit("record", ());
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Films the window of APP for 16 s, open or not, and writes what there was:
    /// CS2HL_DATA=<empty folder> APP=python.exe OUT=<folder> cargo test --release real_record -- --ignored --nocapture
    #[test]
    #[ignore]
    fn real_record() {
        let mut s = Settings::default();
        s.record = crate::replay::ReplayOptions { app: std::env::var("APP").unwrap(), voice: false, height: 720, ..s.record };
        let (mut filming, mut buffer, start, mut last) = (Filming::new(waiting()), Buffer::default(), clock(), "");
        for turn in 0..80 {
            std::thread::sleep(Duration::from_millis(200));
            filming.step(&mut buffer, &s, &s.record, f64::INFINITY, turn % 10 == 0, |e| eprintln!("{e}"));
            let state = filming.state(&buffer);
            if state != last { eprintln!("{:4.1} s: {state}, {:.1} s filmed {}", clock() - start, buffer.seconds(), filming.trouble) }
            last = state;
        }
        buffer.stop(clock());
        let (takes, seconds) = (buffer.takes.len(), buffer.seconds());
        let (takes_all, ffmpeg, out) = (trim(buffer.takes.clone(), f64::INFINITY), s.ffmpeg_path().unwrap(), PathBuf::from(std::env::var("OUT").unwrap()));
        let save = |dir: PathBuf| write(&takes_all, &ffmpeg, &dir, RECORDING, &s.record.app, chrono::Local::now());
        fs::write(out.join("full"), "").unwrap();
        assert!(save(out.join("full")).is_err()); // a file in the place of the folder: nothing is lost, and it saves the second time
        let out = save(out).unwrap();
        eprintln!("{takes} takes, {seconds:.1} s, {}", out.display());
        drop((buffer, takes_all));
        assert_eq!(fs::read_dir(waiting()).unwrap().count(), 0); // the pieces left
    }
}

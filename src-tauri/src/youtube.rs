//! Publishes a video on YouTube by its API, once the person has looked at everything in Publish.tsx. The sign-in is on Google's page,
//! in the browser of the person, as Google asks of desktop apps. What comes back can only send videos and read channel data and analytics, and it
//! stays on this PC, encrypted by Windows.
use crate::config::{app_dir, err, Res};
use crate::library::{self, Entry};
use crate::post::command;
use crate::{log, plan, tools, win};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, Url};

const API: &str = "https://www.googleapis.com";
const SCOPES: &str = "https://www.googleapis.com/auth/youtube.upload https://www.googleapis.com/auth/youtube.readonly https://www.googleapis.com/auth/yt-analytics.readonly";
const SECOND: Duration = Duration::from_millis(if cfg!(test) { 10 } else { 1000 });

/// The video on its way, or the last one. `state`: "" (none), "sending", "thumbnail" (the video is there already), "done" or "error".
#[derive(Clone, Default, Serialize)]
pub struct Upload {
    video: String,
    state: &'static str,
    percent: f64,
    id: String,
    publish_at: Option<String>,
    problem: String, // with "done": why it is there without its thumbnail
}

#[derive(Default)]
pub struct Youtube {
    upload: Mutex<Upload>,
    curl: Mutex<Option<Child>>, // the one that sends the video
    stop: AtomicBool,
    turn: AtomicU32, // of the sign-in: another one, or giving up, ends the one before
}

impl Youtube {
    fn reserve(&self, video: &str, publish_at: Option<String>) -> Res<()> {
        let mut now = self.upload.lock().unwrap();
        if ["sending", "thumbnail"].contains(&now.state) {
            return Err(tr!("Wait for the other video to finish.", "Espere o outro vídeo terminar.").into());
        }
        self.stop.store(false, Relaxed);
        *now = Upload { video: video.into(), state: "sending", publish_at, ..Default::default() };
        Ok(())
    }

    /// A short one. Outside an upload it is of a `Youtube::default()`, which "Cancel upload" does not stop.
    fn ask(&self, options: &[(&str, &str)]) -> Res<Answer> {
        curl(Path::new("."), &[&[("max-time", "60")], options].concat(), self, &|_| ())
    }

    pub fn now(&self) -> Upload {
        self.upload.lock().unwrap().clone()
    }

    pub fn working(&self) -> bool {
        ["sending", "thumbnail"].contains(&self.now().state)
    }

    pub fn stop(&self) {
        self.stop.store(true, Relaxed);
        if let Some(p) = self.curl.lock().unwrap().as_mut() {
            let _ = p.kill();
        }
    }

    /// Waits before trying again. False: the person gave up.
    fn rest(&self, seconds: u32) -> bool {
        let end = Instant::now() + SECOND * seconds;
        while Instant::now() < end && !self.stop.load(Relaxed) {
            std::thread::sleep(SECOND / 5);
        }
        !self.stop.load(Relaxed)
    }
}

// ---------- requests ----------

/// What a site answered. Code 0: it did not.
struct Answer {
    code: u32,
    head: String,
    body: Value,
}

impl Answer {
    /// From what curl writes with `include`: a "100 Continue", with a head of its own, may come before the real answer.
    fn read(out: &str) -> Answer {
        let (mut head, mut body) = ("", out);
        while let Some((h, b)) = body.split_once("\r\n\r\n").filter(|_| body.starts_with("HTTP/")) {
            (head, body) = (h, b);
        }
        let code = head.split(' ').nth(1).and_then(|c| c.parse().ok()).filter(|c| *c >= 200).unwrap_or(0); // only a "100 Continue": the connection dropped after it
        Answer { code, head: head.into(), body: serde_json::from_str(body).unwrap_or_else(|_| Value::String(body.into())) }
    }

    fn header(&self, name: &str) -> Option<&str> {
        self.head.lines().filter_map(|l| l.split_once(':')).find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.trim())
    }

    /// Worth another try: no internet, or YouTube is having a bad moment.
    fn later(&self) -> bool {
        self.code == 0 || self.code == 408 || self.code == 429 || self.code >= 500
    }
}

/// A request by the curl of Windows, from `folder`. `progress`, in %. The options go by its input: other programs can read a command
/// line, and these have the keys.
fn curl(folder: &Path, options: &[(&str, &str)], state: &Youtube, progress: &(dyn Fn(f64) + Sync)) -> Res<Answer> {
    if state.stop.load(Relaxed) { return Err("canceled".into()) }
    let mut p = command(&tools::system("curl.exe")).args(["-K", "-"]).current_dir(folder)
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(err)?;
    let (mut input, mut output, errors) = (p.stdin.take().unwrap(), p.stdout.take().unwrap(), p.stderr.take().unwrap());
    {
        let mut hold = state.curl.lock().unwrap();
        if state.stop.load(Relaxed) { let _ = p.kill(); } // the person gave up between two of them
        *hold = Some(p);
    }
    let lines: String = options.iter().map(|(name, value)| format!("{name} = \"{}\"\n", value.replace('\\', r"\\").replace('"', "\\\""))).collect();
    let _ = input.write_all(format!("include\nprogress-bar\nconnect-timeout = 20\nuser-agent = CS2-Highlights\n{lines}").as_bytes());
    drop(input);
    let mut out = vec![];
    let read = std::thread::scope(|s| {
        s.spawn(|| {
            for bar in BufReader::new(errors).split(b'\r').map_while(Result::ok) { // "#####      12.3%"
                let bar = String::from_utf8_lossy(&bar);
                if let Some(n) = bar.trim().strip_suffix('%').and_then(|b| b.rsplit(['#', ' ']).next()?.parse().ok()) {
                    progress(n);
                }
            }
        });
        output.read_to_end(&mut out)
    });
    if let Some(mut p) = state.curl.lock().unwrap().take() {
        if read.is_err() { let _ = p.kill(); }
        let _ = p.wait();
    }
    read.map_err(err)?;
    Ok(Answer::read(&String::from_utf8_lossy(&out)))
}

fn bearer(key: &str) -> String {
    format!("Authorization: Bearer {key}")
}

fn no_channel() -> String {
    tr!("This Google account has no YouTube channel. Create one on youtube.com and try again.", "Essa conta do Google não tem canal no YouTube. Crie um em youtube.com e tente de novo.").into()
}

/// What the person reads when YouTube says no.
fn problem(r: &Answer) -> String {
    let e = &r.body["error"];
    match e["errors"][0]["reason"].as_str().unwrap_or_default() {
        "quotaExceeded" | "uploadLimitExceeded" => tr!("YouTube reached its limit of videos for today. Try again tomorrow.", "O YouTube chegou ao limite de vídeos por hoje. Tente de novo amanhã.").into(),
        "accessNotConfigured" => tr!("The YouTube Data API v3 is off in the project of the keys. Turn it on in Google Cloud, wait a few minutes and try again.", "A YouTube Data API v3 está desligada no projeto das chaves. Ative no Google Cloud, espere alguns minutos e tente de novo.").into(),
        "youtubeSignupRequired" => no_channel(),
        "insufficientPermissions" | "authError" => tr!("A permission is missing. Sign out, sign in again and tick all permissions on Google's page.", "Falta uma permissão. Saia, entre de novo e marque todas as permissões na página do Google.").into(),
        "invalidTitle" | "invalidDescription" | "invalidTags" => tr!("YouTube does not take < or > in the texts, a description over 5,000 characters nor tags over 500.", "O YouTube não aceita < ou > nos textos, descrição com mais de 5.000 caracteres nem tags com mais de 500.").into(),
        _ if r.code == 0 => tr!("YouTube did not answer. Check your internet and try again.", "O YouTube não respondeu. Veja sua internet e tente de novo.").into(),
        _ => t!("YouTube did not accept it: {}", "O YouTube não aceitou: {}", e["message"].as_str().map_or(r.code.to_string(), str::to_string)),
    }
}

// ---------- the account ----------

/// The person's own project in Google Cloud, from Settings: the app publishes by it. The secret never goes back to the page.
#[derive(Serialize, Deserialize)]
struct Keys {
    id: String,
    secret: String,
}

#[derive(Serialize, Deserialize)]
struct Account {
    token: String, // asks Google for the key of each hour
    channel: String,
}

const KEYS: &str = "youtube_keys";
const ACCOUNT: &str = "youtube_account";

fn file(name: &str) -> PathBuf {
    app_dir().join(name)
}

fn load<T: serde::de::DeserializeOwned>(name: &str) -> Option<T> {
    serde_json::from_slice(&protect(&std::fs::read(file(name)).ok()?, false).ok()?).ok()
}

fn store(name: &str, what: &impl Serialize) -> Res<()> {
    std::fs::write(file(name), protect(&serde_json::to_vec(what).map_err(err)?, true)?).map_err(err)
}

fn forget(name: &str) -> Res<()> {
    if file(name).exists() { std::fs::remove_file(file(name)).map_err(err) } else { Ok(()) }
}

/// Closes or opens with the key that Windows keeps for this user: on another PC, or for another user, the file is of no use.
fn protect(data: &[u8], close: bool) -> Res<Vec<u8>> {
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB};
    let from = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr().cast_mut() };
    let mut to = CRYPT_INTEGER_BLOB::default();
    unsafe {
        if close { CryptProtectData(&from, windows::core::PCWSTR::null(), None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut to) }
        else { CryptUnprotectData(&from, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut to) }.map_err(err)?;
        let out = std::slice::from_raw_parts(to.pbData, to.cbData as usize).to_vec();
        LocalFree(Some(HLOCAL(to.pbData.cast())));
        Ok(out)
    }
}

/// Whether the person has put their keys. Without them, the app only opens the site.
pub fn ready() -> bool {
    load::<Keys>(KEYS).is_some()
}

fn keys() -> Res<Keys> {
    load(KEYS).ok_or_else(|| tr!("Put your keys in Settings first.", "Coloque suas chaves em Ajustes primeiro.").into())
}

/// Keeps the keys, once Google says they are good. Empty ones take them off. The account goes too, as it belongs to the project.
pub fn set_keys(state: &Youtube, id: &str, secret: &str) -> Res<()> {
    let keys = Keys { id: id.trim().into(), secret: secret.trim().into() };
    let off = keys.id.is_empty() && keys.secret.is_empty();
    if !off { check(&keys)? }
    sign_out(state)?;
    if off { forget(KEYS) } else { store(KEYS, &keys) }
}

/// Whether Google knows the keys, and whether they are of a desktop app: only these may answer to this PC. Nobody signs in.
fn check(keys: &Keys) -> Res<()> {
    let r = token(keys, &[("grant_type", "refresh_token"), ("refresh_token", "1//none")], &Youtube::default())?;
    if r.code == 0 {
        return Err(problem(&r));
    }
    if r.body["error"] != "invalid_grant" { // what it says of a sign-in that does not exist, with good keys
        return Err(tr!("Google does not know these keys. Check whether you copied both of them whole.", "O Google não reconheceu essas chaves. Veja se copiou as duas inteiras.").into());
    }
    let r = Youtube::default().ask(&[("url", page(&keys.id, "http://127.0.0.1:1", "none", "none")?.as_str())])?;
    if r.header("location").is_some_and(|to| to.contains("/error")) {
        return Err(tr!("These keys are not of a desktop app. In Google Cloud, create an OAuth client of the type Desktop app.", "Essas chaves não são de um app para computador. No Google Cloud, crie um cliente OAuth do tipo App para computador.").into());
    }
    Ok(())
}

/// Where the videos go; none without a sign-in.
pub fn channel() -> Option<String> {
    load::<Account>(ACCOUNT).map(|a| a.channel)
}

/// 32 bytes nobody can guess, as text.
fn random() -> Res<String> {
    use windows::Win32::Security::Cryptography::{BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG};
    let mut bytes = [0; 32];
    unsafe { BCryptGenRandom(None, &mut bytes, BCRYPT_USE_SYSTEM_PREFERRED_RNG) }.ok().map_err(err)?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

/// Google's page that asks the person. The answer goes to `back`, with `state`; only who has `proof` can use it.
fn page(id: &str, back: &str, proof: &str, state: &str) -> Res<Url> {
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(proof));
    Url::parse_with_params("https://accounts.google.com/o/oauth2/v2/auth", [
        ("client_id", id), ("redirect_uri", back), ("response_type", "code"), ("scope", SCOPES), ("state", state),
        ("code_challenge", &challenge), ("code_challenge_method", "S256"), ("access_type", "offline"), ("prompt", "select_account consent"),
    ]).map_err(err)
}

/// The code the browser brings to `door`. None: the person gave up.
fn wait(door: &TcpListener, state: &str, going: impl Fn() -> bool) -> Res<Option<String>> {
    let end = Instant::now() + Duration::from_secs(600);
    while going() && Instant::now() < end {
        let Ok((mut s, _)) = door.accept() else {
            std::thread::sleep(Duration::from_millis(150));
            continue;
        };
        let _ = (s.set_nonblocking(false), s.set_read_timeout(Some(Duration::from_secs(2)))); // browsers also open connections and say nothing
        let head: Vec<String> = BufReader::new((&s).take(1 << 14)).lines().map_while(Result::ok).take_while(|l| !l.is_empty()).collect();
        let Ok(asked) = Url::parse(&format!("http://127.0.0.1{}", head.first().and_then(|l| l.split(' ').nth(1)).unwrap_or("/"))) else { continue }; // not a browser
        let said = |name: &str| asked.query_pairs().find(|(k, _)| k == name).map(|(_, v)| v.into_owned());
        let (ours, code) = (said("state").as_deref() == Some(state), said("code"));
        let text = if !ours { "" } else if code.is_some() { tr!("Done. You can close this tab and go back to CS2 Highlights.", "Pronto. Pode fechar esta aba e voltar ao CS2 Highlights.") }
            else { tr!("Nothing was allowed. You can close this tab.", "Nada foi permitido. Pode fechar esta aba.") };
        let html = format!("<!doctype html><meta charset=utf-8><title>CS2 Highlights</title><body style=\"font:20px system-ui;display:grid;place-items:center;height:90vh;color-scheme:light dark\">{text}");
        let _ = write!(s, "HTTP/1.1 {}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}", if ours { "200 OK" } else { "404 Not Found" }, html.len());
        if ours {
            return code.map(Some).ok_or_else(|| tr!("The sign-in was not allowed on Google's page.", "O acesso não foi permitido na página do Google.").into());
        }
    }
    Ok(None)
}

/// Asks Google for a key, in exchange for `with`.
fn token(keys: &Keys, with: &[(&str, &str)], state: &Youtube) -> Res<Answer> {
    let fields: Vec<String> = [("client_id", keys.id.as_str()), ("client_secret", &keys.secret)].iter().chain(with).map(|(k, v)| format!("{k}={v}")).collect();
    let mut options = vec![("url", "https://oauth2.googleapis.com/token")];
    options.extend(fields.iter().map(|f| ("data-urlencode", f.as_str())));
    state.ask(&options)
}

/// The person signs in on Google's page, in their browser. It ends with the account saved, or when they give up.
pub fn sign_in(state: &Youtube) -> Res<()> {
    let keys = keys()?;
    let turn = state.turn.fetch_add(1, Relaxed) + 1;
    let door = TcpListener::bind(("127.0.0.1", 0)).map_err(err)?;
    door.set_nonblocking(true).map_err(err)?;
    let back = format!("http://127.0.0.1:{}", door.local_addr().map_err(err)?.port());
    let (proof, ours) = (random()?, random()?);
    win::browse(page(&keys.id, &back, &proof, &ours)?.as_str())?;
    let Some(code) = wait(&door, &ours, || state.turn.load(Relaxed) == turn)? else { return Ok(()) };
    let r = token(&keys, &[("grant_type", "authorization_code"), ("code", &code), ("code_verifier", &proof), ("redirect_uri", &back)], &Youtube::default())?;
    let (Some(key), Some(token)) = (r.body["access_token"].as_str(), r.body["refresh_token"].as_str()) else {
        return Err(t!("Google did not finish the sign-in. Try again. ({})", "O Google não concluiu o acesso. Tente de novo. ({})", r.body["error"].as_str().unwrap_or("?")));
    };
    let mine = Youtube::default().ask(&[("url", &format!("{API}/youtube/v3/channels?part=snippet&mine=true")), ("header", &bearer(key))])?;
    if mine.code != 200 {
        return Err(problem(&mine));
    }
    let channel = mine.body["items"][0]["snippet"]["title"].as_str().ok_or_else(no_channel)?.to_string();
    store(ACCOUNT, &Account { token: token.into(), channel })
}

/// Forgets the account, here and at Google, and gives up a sign-in that is waiting.
pub fn sign_out(state: &Youtube) -> Res<()> {
    state.turn.fetch_add(1, Relaxed);
    if let Some(a) = load::<Account>(ACCOUNT) {
        let _ = Youtube::default().ask(&[("url", "https://oauth2.googleapis.com/revoke"), ("data-urlencode", &format!("token={}", a.token))]); // without internet, at least here
    }
    forget(ACCOUNT)
}

/// The key of the requests, which lasts an hour.
fn access(state: &Youtube) -> Res<String> {
    let a: Account = load(ACCOUNT).ok_or(tr!("Sign in to YouTube first.", "Entre no YouTube primeiro."))?;
    let r = token(&keys()?, &[("grant_type", "refresh_token"), ("refresh_token", &a.token)], state)?;
    if r.body["error"] == "invalid_grant" {
        let _ = forget(ACCOUNT);
        return Err(tr!("The sign-in to YouTube expired. Sign in again.", "O acesso ao YouTube venceu. Entre de novo.").into());
    }
    r.body["access_token"].as_str().map(str::to_string).ok_or_else(|| problem(&r))
}

// ---------- the video ----------

fn tell(handle: &AppHandle, change: impl FnOnce(&mut Upload)) {
    let now = {
        let state = handle.state::<Youtube>();
        let mut now = state.upload.lock().unwrap();
        change(&mut now);
        now.clone()
    };
    let _ = handle.emit("publish", now);
}

/// Sends the video in the background. The event "publish" tells the page how it goes.
pub fn publish(handle: AppHandle, entry: Entry, privacy: String, kids: bool, publish_at: Option<String>) -> Res<()> {
    let publish_at = publish_at.as_deref().map(schedule).transpose()?;
    // A rejected second publish must not overwrite the first one's metadata or thumbnail.
    handle.state::<Youtube>().reserve(&entry.video, publish_at.clone())?;
    tell(&handle, |_| ());
    std::thread::spawn(move || {
        let sent = library::save(entry).and_then(|e| send(&handle, &e, &privacy, kids, publish_at));
        let gave_up = handle.state::<Youtube>().stop.load(Relaxed);
        let gave_up = gave_up && sent.as_ref().err().is_none_or(|e| e != unconfirmed()); // this one the person has to know
        if let Some(e) = sent.as_ref().err().filter(|_| !gave_up) {
            log(&format!("YouTube: {e}"));
        }
        tell(&handle, |u| match sent {
            Ok(problem) => (u.state, u.problem) = ("done", problem),
            Err(_) if gave_up => *u = Upload::default(),
            Err(e) => (u.state, u.problem) = ("error", e),
        });
    });
    Ok(())
}

// A past publishAt would make the upload public immediately.
fn schedule(input: &str) -> Res<String> {
    chrono::DateTime::parse_from_rfc3339(input).ok()
        .filter(|date| date.timestamp() > chrono::Utc::now().timestamp())
        .map(|date| date.to_utc().to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
        .ok_or_else(|| tr!("Choose a future date and time.", "Escolha um horário futuro.").into())
}

fn about(entry: &Entry, privacy: &str, kids: bool, publish_at: Option<&str>) -> Res<Value> {
    let mut status = json!({ "privacyStatus": privacy, "selfDeclaredMadeForKids": kids });
    if let Some(at) = publish_at {
        status["privacyStatus"] = json!("private");
        status["publishAt"] = json!(schedule(at)?); // recheck after obtaining the access token
    }
    Ok(json!({
        "snippet": { "title": entry.title.trim(), "description": entry.description, "tags": entry.tags, "categoryId": "20" }, // Gaming
        "status": status,
    }))
}

/// Returns why the video is there without its thumbnail, or nothing.
fn send(handle: &AppHandle, entry: &Entry, privacy: &str, kids: bool, publish_at: Option<String>) -> Res<String> {
    let (state, video) = (handle.state::<Youtube>(), Path::new(&entry.video));
    let size = video.metadata().map_err(|_| t!("The file is no longer at {}.", "O arquivo não está mais em {}.", entry.video))?.len();
    if size == 0 { return Err(tr!("The video is empty.", "O vídeo está vazio.").into()) }
    let key = access(&state)?;
    let session = begin(API, &key, &about(entry, privacy, kids, publish_at.as_deref())?, size, &state)?;
    let due = publish_at.as_deref().and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok()).map(|at| at.timestamp());
    let id = upload(&session, key, &|| access(&state), video, size, &state, &|percent| tell(handle, |u| u.percent = percent), due)?;
    let mut warnings = Vec::new();
    if let Err(e) = library::link_youtube(&entry.video, &id, publish_at) {
        log(&format!("YouTube: the video is there, but the list was not saved: {e}"));
        warnings.push(tr!("Uploaded, but the local link could not be saved. Do not upload again.", "Enviado, mas não foi possível salvar o link local. Não envie de novo.").to_string());
    }
    tell(handle, |u| (u.state, u.percent, u.id) = ("thumbnail", 100.0, id.clone()));
    if state.stop.load(Relaxed) {
        warnings.push(tr!("It had already arrived when you canceled. If you do not want it, delete it in YouTube Studio.", "Ele já tinha chegado quando você cancelou. Se não quiser o vídeo, exclua no YouTube Studio.").to_string());
    } else if !entry.thumbnail.is_empty() {
        if let Err(e) = thumbnail(&id, entry, &state) { warnings.push(e); }
    }
    Ok(warnings.join(" "))
}

/// Opens a session for a video of `size` bytes: the address to send it to.
fn begin(api: &str, key: &str, about: &Value, size: u64, state: &Youtube) -> Res<String> {
    let r = state.ask(&[
        ("url", &format!("{api}/upload/youtube/v3/videos?uploadType=resumable&part=snippet,status")), ("header", &bearer(key)),
        ("header", "Content-Type: application/json; charset=UTF-8"), ("header", &format!("X-Upload-Content-Length: {size}")), ("header", "X-Upload-Content-Type: video/mp4"),
        ("data-raw", &about.to_string()),
    ])?;
    r.header("location").filter(|_| r.code == 200).map(str::to_string).ok_or_else(|| problem(&r))
}

/// What is left of the file, in one of its own: the new versions of curl refuse to start an upload in the middle.
fn rest_of(video: &Path, from: u64, state: &Youtube) -> Res<tempfile::TempPath> {
    let (mut all, mut rest) = (std::fs::File::open(video).map_err(err)?, tempfile::NamedTempFile::new().map_err(err)?);
    all.seek(SeekFrom::Start(from)).map_err(err)?;
    let mut buf = vec![0; 1024 * 1024];
    loop {
        if state.stop.load(Relaxed) { return Err("canceled".into()) }
        let n = all.read(&mut buf).map_err(err)?;
        if n == 0 { break }
        rest.write_all(&buf[..n]).map_err(err)?;
    }
    Ok(rest.into_temp_path())
}

fn unconfirmed() -> &'static str {
    tr!("Upload not confirmed. Check YouTube Studio before trying again.", "Envio sem confirmação. Confira o YouTube Studio antes de tentar de novo.")
}

/// Sends the file and returns the id of the video. Once all of it went, giving up does not take it back: YouTube may have made the video
/// and not answered yet, so one more question tells.
fn upload(session: &str, key: String, renew: &dyn Fn() -> Res<String>, video: &Path, size: u64, state: &Youtube, progress: &(dyn Fn(f64) + Sync), due: Option<i64>) -> Res<String> {
    let (all_went, auth) = (AtomicBool::new(false), Mutex::new(key.clone()));
    let renewed = || renew().inspect(|k| auth.lock().unwrap().clone_from(k));
    let sent = transfer(session, key, &renewed, video, size, state, &|p| { all_went.fetch_or(p >= 100.0, Relaxed); progress(p) }, due);
    if sent.is_ok() || !state.stop.load(Relaxed) { return sent }
    let r = Youtube::default().ask(&[("max-time", "15"), ("url", session), ("header", &bearer(&auth.into_inner().unwrap())), ("header", &format!("Content-Range: bytes */{size}")), ("request", "PUT"), ("header", "Content-Type:"), ("data-raw", "")])?;
    if let (200 | 201, Some(id)) = (r.code, r.body["id"].as_str().filter(|id| !id.is_empty())) { return Ok(id.into()) }
    let whole = match r.code { 200 | 201 => true, 308 => r.header("range") == Some(&format!("bytes=0-{}", size.saturating_sub(1))), _ => all_went.into_inner() };
    if whole { Err(unconfirmed().into()) } else { sent }
}

/// When the connection drops, asks YouTube how much arrived and goes on from there.
/// `renew`: another key, as a long one outlives the first. `due`: when it goes public (Unix time): a video that arrives after it would
/// be published at once, so the rest is not sent.
fn transfer(session: &str, key: String, renew: &dyn Fn() -> Res<String>, video: &Path, size: u64, state: &Youtube, progress: &(dyn Fn(f64) + Sync), due: Option<i64>) -> Res<String> {
    let (mut auth, mut from, mut misses) = (bearer(&key), 0u64, 0);
    let all = format!("Content-Range: bytes */{size}");
    let remaining = || due.map(|at| at - chrono::Utc::now().timestamp() - 10);
    let check_time = || match remaining() {
        Some(..=0) => Err(tr!("Too little time to finish uploading. Choose a later time.", "Faltou tempo para concluir o envio. Escolha um horário mais tarde.")),
        left => Ok(left),
    };
    loop {
        if state.stop.load(Relaxed) { return Err("canceled".into()) }
        check_time()?;
        if size == 0 || video.metadata().map_err(err)?.len() != size {
            return Err(tr!("The video changed during upload.", "O vídeo mudou durante o envio.").into());
        }
        let rest = if from > 0 { Some(rest_of(video, from, state)?) } else { None };
        let (file, part) = (rest.as_deref().unwrap_or(video), format!("Content-Range: bytes {from}-{}/{size}", size.saturating_sub(1)));
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        let mut options = vec![("url", session), ("header", &auth), ("header", "Content-Type: video/mp4"), ("upload-file", &name), ("speed-limit", "1"), ("speed-time", "60")];
        if from > 0 {
            options.push(("header", &part));
        }
        // Copying the unsent part or waking from sleep can consume the remaining time.
        let left = check_time()?.map(|s| s.to_string());
        if let Some(s) = &left { options.push(("max-time", s)) }
        let mut r = curl(file.parent().unwrap_or(Path::new(".")), &options, state, &|p| progress((from as f64 * 100.0 + p * (size - from) as f64) / size as f64))?;
        let mut queried = false;
        loop {
            match r.code {
                200 | 201 => {
                    // A dropped final response can leave only the HTTP headers. Query the same session.
                    if let Some(id) = r.body["id"].as_str().filter(|id| !id.is_empty()) { return Ok(id.into()) }
                }
                308 => {
                    let next = match r.header("range") {
                        None => 0,
                        Some(range) => range.strip_prefix("bytes=0-").and_then(|s| s.parse::<u64>().ok())
                            .and_then(|n| n.checked_add(1)).filter(|n| *n <= size).ok_or_else(|| problem(&r))?,
                    };
                    if next < from { return Err(problem(&r)) }
                    if next > from { misses = 0 }
                    from = next;
                }
                401 => { check_time()?; auth = bearer(&renew()?); }
                _ if r.later() => {}
                _ => return Err(problem(&r)),
            }
            let known = r.code == 308 && from < size;
            if known { check_time()?; }
            // If the last response was lost, allow one status-only request even at the cutoff.
            if queried && remaining().is_some_and(|s| s <= 0) {
                return Err(unconfirmed().into());
            }
            misses += 1;
            if misses > 12 { // some 5 minutes without an answer
                return Err(problem(&r));
            }
            let wait = (1 << misses.min(5)).min(remaining().unwrap_or(32).max(0)) as u32;
            if (misses > 1 || !known) && !state.rest(wait) {
                return Err("canceled".into());
            }
            if known { break }
            queried = true;
            let timeout = remaining().unwrap_or(60).clamp(5, 60).to_string();
            r = curl(Path::new("."), &[("max-time", &timeout), ("url", session), ("header", &auth), ("header", &all), ("request", "PUT"), ("header", "Content-Type:"), ("data-raw", "")], state, &|_| ())?;
        }
    }
}

fn thumbnail(id: &str, entry: &Entry, state: &Youtube) -> Res<()> {
    let (key, picture) = (bearer(&access(state)?), Path::new(&entry.thumbnail)); // another key: sending the video may have taken more than an hour
    if library::kind_of(Path::new(&entry.video)) == Some(plan::Kind::Short) { // YouTube only takes it once the Short is processed
        let status = format!("{API}/youtube/v3/videos?part=processingDetails&id={id}");
        for _ in 0..180 {
            if !state.rest(10) {
                return Ok(());
            }
            let r = state.ask(&[("url", &status), ("header", &key)])?;
            if !r.later() && r.body["items"][0]["processingDetails"]["processingStatus"] != "processing" { break }
        }
    }
    let name = format!("@{}", picture.file_name().unwrap_or_default().to_string_lossy());
    let kind = if picture.extension().is_some_and(|e| e.eq_ignore_ascii_case("png")) { "Content-Type: image/png" } else { "Content-Type: image/jpeg" };
    let r = curl(picture.parent().unwrap_or(Path::new(".")), &[
        ("url", &format!("{API}/upload/youtube/v3/thumbnails/set?videoId={id}&uploadType=media")), ("header", &key), ("header", kind), ("data-binary", &name), ("max-time", "300"),
    ], state, &|_| ())?;
    match r.code {
        200 => Ok(()),
        403 => Err(tr!("The thumbnail did not go: YouTube only takes it from channels verified by phone, in youtube.com/verify.", "Não foi possível enviar a capa. Verifique o canal por telefone em youtube.com/verify.").into()),
        _ => Err(t!("The thumbnail did not go. {}", "Não foi possível enviar a capa. {}", problem(&r))),
    }
}

/// The page of the video just published, in the browser of the person.
pub fn open(state: &Youtube) -> Res<()> {
    win::browse(&format!("https://youtu.be/{}", state.now().id))
}

pub fn edit_schedule(id: &str) -> Res<()> {
    win::browse(&format!("https://studio.youtube.com/video/{}/edit", analytics::video_id(id)?))
}

mod analytics;
pub use analytics::{dashboard, reach, studio, sync_uploads, visit};

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpStream;

    /// One request to a made-up YouTube: its head, and the first `take` bytes of its body.
    fn hear(door: &TcpListener, take: impl Fn(usize) -> usize) -> (TcpStream, String, Vec<u8>) {
        let (mut s, _) = door.accept().unwrap();
        let mut r = BufReader::new(s.try_clone().unwrap());
        let mut head = String::new();
        while !head.ends_with("\r\n\r\n") { r.read_line(&mut head).unwrap(); }
        if head.contains("100-continue") { s.write_all(b"HTTP/1.1 100 Continue\r\n\r\n").unwrap(); }
        let size = head.lines().find_map(|l| l.strip_prefix("Content-Length: ")).map_or(0, |n| n.parse().unwrap());
        let mut body = vec![0; take(size)];
        r.read_exact(&mut body).unwrap();
        (s, head, body)
    }

    fn server(work: impl FnOnce(TcpListener) + Send + 'static) -> (String, std::thread::JoinHandle<()>) {
        let door = TcpListener::bind("127.0.0.1:0").unwrap();
        (format!("http://{}", door.local_addr().unwrap()), std::thread::spawn(move || work(door)))
    }

    #[test]
    fn only_one_upload_can_reserve_the_channel() {
        let state = Youtube::default();
        let barrier = std::sync::Barrier::new(2);
        let attempt = |name| { barrier.wait(); state.reserve(name, None).is_ok() };
        std::thread::scope(|s| {
            let first = s.spawn(|| attempt("first"));
            let second = s.spawn(|| attempt("second"));
            assert_ne!(first.join().unwrap(), second.join().unwrap());
        });
        assert!(state.working());
        state.stop();
        assert!(state.reserve("other", None).is_err());
        assert!(state.stop.load(Relaxed));
    }

    #[test]
    fn truncated_confirmation_and_complete_range_only_query_the_existing_session() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("short.mp4");
        std::fs::write(&file, b"video").unwrap();
        let (url, fake) = server(|door| {
            let (mut s, _, body) = hear(&door, |n| n);
            assert_eq!(body, b"video");
            s.write_all(b"HTTP/1.1 201 Created\r\nContent-Length: 12\r\n\r\n{").unwrap();
            drop(s);
            for response in [
                "HTTP/1.1 308 Resume Incomplete\r\nRange: bytes=0-4\r\nContent-Length: 0\r\n\r\n",
                "HTTP/1.1 200 OK\r\nContent-Length: 12\r\n\r\n{\"id\":\"abc\"}",
            ] {
                let (mut s, head, body) = hear(&door, |n| n);
                assert!(head.contains("Content-Range: bytes */5") && body.is_empty());
                s.write_all(response.as_bytes()).unwrap();
            }
        });
        let state = Youtube::default();
        assert_eq!(upload(&url, "k".into(), &|| unreachable!(), &file, 5, &state, &|_| (), None), Ok("abc".into()));
        fake.join().unwrap();
        assert!(upload(&url, "k".into(), &|| unreachable!(), &file, 9, &state, &|_| (), None).is_err());
        state.stop();
        assert_eq!(rest_of(&file, 1, &state).unwrap_err(), "canceled");
        assert!(state.ask(&[("url", &url)]).is_err());
    }

    #[test]
    fn giving_up_after_the_last_byte_asks_whether_the_video_is_there() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("short.mp4");
        std::fs::write(&file, b"video").unwrap();
        for (answer, expected) in [
            ("HTTP/1.1 200 OK\r\nContent-Length: 12\r\n\r\n{\"id\":\"abc\"}", Ok("abc".to_string())),
            ("HTTP/1.1 308 Resume Incomplete\r\nRange: bytes=0-4\r\nContent-Length: 0\r\n\r\n", Err(unconfirmed().into())),
            ("HTTP/1.1 308 Resume Incomplete\r\nRange: bytes=0-2\r\nContent-Length: 0\r\n\r\n", Err("canceled".into())),
        ] {
            let state = std::sync::Arc::new(Youtube::default());
            let person = state.clone();
            let (url, fake) = server(move |door| {
                let (s, _, body) = hear(&door, |n| n);
                assert_eq!(body, b"video");
                person.stop();
                drop(s);
                let (mut s, head, body) = hear(&door, |n| n);
                assert!(head.contains("Content-Range: bytes */5") && body.is_empty(), "{head}");
                s.write_all(answer.as_bytes()).unwrap();
            });
            assert_eq!(upload(&url, "k".into(), &|| unreachable!(), &file, 5, &state, &|_| (), None), expected);
            fake.join().unwrap();
        }
    }

    #[test]
    fn invalid_resume_range_never_seeks_outside_the_video() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("short.mp4");
        std::fs::write(&file, b"video").unwrap();
        for end in [5, u64::MAX] {
            let (url, fake) = server(move |door| {
                let (mut s, ..) = hear(&door, |n| n);
                write!(s, "HTTP/1.1 308 Resume Incomplete\r\nRange: bytes=0-{end}\r\nContent-Length: 0\r\n\r\n").unwrap();
            });
            assert!(upload(&url, "k".into(), &|| unreachable!(), &file, 5, &Youtube::default(), &|_| (), None).is_err());
            fake.join().unwrap();
        }
    }

    #[test]
    fn goes_on_from_where_the_connection_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let (file, bytes) = (dir.path().join("meus_highlights.mp4"), (0..3_000_000u32).map(|n| (n % 251) as u8).collect::<Vec<_>>());
        std::fs::write(&file, &bytes).unwrap();
        let sent = bytes.clone();
        let (url, fake) = server(move |door| {
            let (s, head, first) = hear(&door, |_| 1_000_000); // takes a third, and the connection drops
            assert!(head.starts_with("PUT /up?id=1 ") && head.contains("Authorization: Bearer old") && head.contains("Content-Type: video/mp4") && !head.contains("Content-Range"), "{head}");
            drop(s);
            let (mut s, head, _) = hear(&door, |n| n);
            assert!(head.contains("Content-Range: bytes */3000000") && head.contains("Content-Length: 0"), "{head}");
            s.write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\n\r\n").unwrap();
            let (mut s, ..) = hear(&door, |n| n);
            s.write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\n\r\n").unwrap(); // an hour went by
            let (mut s, head, _) = hear(&door, |n| n);
            assert!(head.contains("Bearer new"), "{head}");
            s.write_all(b"HTTP/1.1 308 Resume Incomplete\r\nRange: bytes=0-999999\r\nContent-Length: 0\r\n\r\n").unwrap();
            let (mut s, head, rest) = hear(&door, |n| n);
            assert!(head.contains("Content-Range: bytes 1000000-2999999/3000000"), "{head}");
            assert!([first, rest].concat() == sent, "what arrived is not the file");
            s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 12\r\n\r\n{\"id\":\"abc\"}").unwrap();
        });
        let seen = Mutex::new(vec![]);
        let id = upload(&format!("{url}/up?id=1"), "old".into(), &|| Ok("new".into()), &file, 3_000_000, &Youtube::default(), &|p| seen.lock().unwrap().push(p), None);
        assert_eq!(id, Ok("abc".into()));
        fake.join().unwrap();
        let seen = seen.into_inner().unwrap();
        assert!(seen.last() == Some(&100.0) && seen.iter().skip_while(|p| **p < 100.0 / 3.0).all(|p| *p >= 33.0), "{seen:?}"); // the rest counts from where it was
    }

    #[test]
    fn a_no_is_final_and_giving_up_too() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("short.mp4");
        std::fs::write(&file, b"video").unwrap();
        let no = r#"{"error":{"code":403,"message":"x","errors":[{"reason":"quotaExceeded"}]}}"#;
        let (url, fake) = server(move |door| {
            let (mut s, ..) = hear(&door, |n| n);
            write!(s, "HTTP/1.1 403 Forbidden\r\nContent-Length: {}\r\n\r\n{no}", no.len()).unwrap();
        });
        let never = || -> Res<String> { unreachable!() };
        let e = upload(&url, "k".into(), &never, &file, 5, &Youtube::default(), &|_| (), None).unwrap_err();
        fake.join().unwrap();
        assert!(e.contains("tomorrow") || e.contains("amanhã"), "{e}");
        let state = Youtube::default(); // nobody answers, and the person gives up
        state.stop();
        assert_eq!(upload("http://127.0.0.1:9", "k".into(), &never, &file, 5, &state, &|_| (), None), Err("canceled".into()));
    }

    #[test]
    fn begins_with_what_the_person_wrote() {
        let entry = Entry { title: " Nova \"ACE\" \\ 𝗕𝗼𝗹𝗱 ".into(), description: "Song: Ação\n\n#CS2".into(), tags: vec!["CS2".into(), "Counter-Strike 2".into()], ..Default::default() };
        let (url, fake) = server(|door| {
            let (mut s, head, body) = hear(&door, |n| n);
            assert!(head.starts_with("POST /upload/youtube/v3/videos?uploadType=resumable&part=snippet,status ") && head.contains("X-Upload-Content-Length: 77") && head.contains("Bearer k"), "{head}");
            let said: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(said["snippet"], json!({ "title": "Nova \"ACE\" \\ 𝗕𝗼𝗹𝗱", "description": "Song: Ação\n\n#CS2", "tags": ["CS2", "Counter-Strike 2"], "categoryId": "20" }));
            assert_eq!(said["status"], json!({ "privacyStatus": "private", "selfDeclaredMadeForKids": false }));
            s.write_all(b"HTTP/1.1 200 OK\r\nlocation: https://there/up?id=9\r\nContent-Length: 0\r\n\r\n").unwrap();
        });
        assert_eq!(begin(&url, "k", &about(&entry, "private", false, None).unwrap(), 77, &Youtube::default()), Ok("https://there/up?id=9".into()));
        fake.join().unwrap();
    }

    #[test]
    fn a_scheduled_video_never_arrives_after_its_time() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.mp4");
        std::fs::write(&file, "video").unwrap();
        // this address takes nothing: only the date can stop it before the first try
        let e = upload("http://127.0.0.1:9", "k".into(), &|| unreachable!(), &file, 5, &Youtube::default(), &|_| (), Some(chrono::Utc::now().timestamp() + 5)).unwrap_err();
        assert!(e.contains("Choose a later time") || e.contains("mais tarde"), "{e}");
    }

    #[test]
    fn at_the_cutoff_only_ask_whether_the_video_arrived() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.mp4");
        std::fs::write(&file, "video").unwrap();
        let (url, fake) = server(|door| {
            let (mut s, _, body) = hear(&door, |n| n);
            assert_eq!(body, b"video");
            // No reply to the upload. Its time limit closes the connection.
            s.set_read_timeout(Some(Duration::from_secs(6))).unwrap();
            assert_eq!(s.read(&mut [0]).unwrap(), 0);
            let (mut s, head, body) = hear(&door, |n| n);
            assert!(body.is_empty() && head.contains("Content-Range: bytes */5"));
            s.write_all(b"HTTP/1.1 308 Resume Incomplete\r\nRange: bytes=0-2\r\nContent-Length: 0\r\n\r\n").unwrap();
        });
        let due = chrono::Utc::now().timestamp() + 12;
        let e = upload(&url, "k".into(), &|| unreachable!(), &file, 5, &Youtube::default(), &|_| (), Some(due)).unwrap_err();
        fake.join().unwrap();
        assert!(e.contains("Choose a later time") || e.contains("mais tarde"), "{e}");
    }

    #[test]
    fn schedules_in_utc_without_publishing_early() {
        let entry = Entry { publish_at: Some("2099-01-01T00:00:00Z".into()), ..Default::default() };
        for (local, utc) in [
            ("2098-12-31T23:30:00-03:00", "2099-01-01T02:30:00Z"),
            ("2099-03-01T00:15:00+05:30", "2099-02-28T18:45:00Z"),
        ] {
            let body = about(&entry, "public", true, Some(local)).unwrap();
            assert_eq!(body["status"], json!({"privacyStatus":"private","publishAt":utc,"selfDeclaredMadeForKids":true}));
        }
        for bad in ["", "2099-02-30T10:00:00Z", "2099-02-01T10:00", "2020-01-01T00:00:00Z"] {
            assert!(about(&entry, "private", false, Some(bad)).is_err());
        }
        // A previous schedule must never leak into an immediate upload.
        assert_eq!(about(&entry, "unlisted", false, None).unwrap()["status"],
            json!({"privacyStatus":"unlisted","selfDeclaredMadeForKids":false}));
    }

    #[test]
    fn only_the_answer_of_this_sign_in_counts() {
        let door = TcpListener::bind("127.0.0.1:0").unwrap();
        door.set_nonblocking(true).unwrap();
        let at = door.local_addr().unwrap();
        let browser = std::thread::spawn(move || {
            let _silent = TcpStream::connect(at).unwrap();
            let visit = |path: &str| {
                let mut s = TcpStream::connect(at).unwrap();
                write!(s, "GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
                let mut page = String::new();
                s.read_to_string(&mut page).unwrap();
                page
            };
            let _strange = TcpStream::connect(at).unwrap().write_all(b"GET :x HTTP/1.1\r\n\r\n");
            assert!(visit("/?state=other&code=bad").starts_with("HTTP/1.1 404"));
            assert!(visit("/?state=mine&code=4%2F0A-b_c&scope=x").contains("CS2 Highlights"));
        });
        assert_eq!(wait(&door, "mine", || true), Ok(Some("4/0A-b_c".into())));
        browser.join().unwrap();
        assert_eq!(wait(&door, "mine", || false), Ok(None));
    }

    #[test]
    fn the_account_is_unreadable_in_the_file() {
        let closed = protect(b"1//refresh", true).unwrap();
        assert!(!closed.windows(7).any(|w| w == b"refresh"));
        assert_eq!(protect(&closed, false).unwrap(), b"1//refresh");
        assert!(protect(b"broken", false).is_err());
    }

    /// The keys of .env are good, and others are not. Nobody signs in.
    #[test]
    #[ignore]
    fn real_google() {
        let local = |name: &str| crate::tests::local(name).expect("CLIENT_ID and SECRET_KEY in .env");
        let good = Keys { id: local("CLIENT_ID"), secret: local("SECRET_KEY") };
        assert!(check(&good).is_ok(), "Google refused the keys of .env"); // never the keys in a message
        assert!(check(&Keys { secret: "wrong".into(), ..good }).is_err());
    }
}

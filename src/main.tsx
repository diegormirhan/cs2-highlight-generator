import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { Waypoints, PanelsTopLeft, Bomb, ChartNoAxesColumn, ChartLine, Clapperboard, Download as Get, Film, Gauge, History, Palette, Settings as Gear, Scissors, X, Video } from "lucide-react";
import { AnimatePresence, motion, MotionConfig, MotionGlobalConfig } from "motion/react";
import { lazy, Suspense, useEffect, useRef, useState } from "react";
import { createRoot } from "react-dom/client";
import { api, isShort, type Demo, type Entry, type Outcome, type Settings, type Summary, type Upload } from "./api";
import { glass } from "./glass";
import icon from "./icon.svg";
import { Matches, unpick } from "./Matches";
import { Player, type PlayFn, type Playing } from "./Player";
import { Ring, Run, type RunState } from "./Run";
import { SettingsPage } from "./SettingsPage";
import "./styles.css";
import { makeThumbs } from "./thumbs";
import { ACCENTS, Button, Confirm, type Note, Notify, spring, ZOOMS } from "./ui";
import { showShorts, VideoPage, Videos } from "./Videos";
import { locale, tr } from "./i18n";

const Analytics = lazy(() => import("./Analytics").then(m => ({ default: m.Analytics })));
const Downloads = lazy(() => import("./Downloads").then(m => ({ default: m.Downloads })));
const Optimize = lazy(() => import("./Optimize").then(m => ({ default: m.Optimize })));
const Record = lazy(() => import("./Record").then(m => ({ default: m.Record })));
const Replay = lazy(() => import("./Replay").then(m => ({ default: m.Replay })));
const Skins = lazy(() => import("./Skins").then(m => ({ default: m.Skins })));
const OverlaySettings = lazy(() => import('./OverlaySettings'));
const Nades = lazy(() => import("./Nades").then(m => ({ default: m.Nades })));
const Strategies = lazy(() => import("./Strategies"));
const Stats = lazy(() => import("./Stats").then(m => ({ default: m.Stats })));
const Clips = lazy(() => import("./Clips").then(m => ({ default: m.Clips })));
const Match = lazy(() => import("./Match").then(m => ({ default: m.Match })));

/** A newer version of the app. Without a state, it waits for the person's answer. */
type Offer = { version: string; state?: "downloading" | "waiting" | "installing" | "failed"; percent?: number };
const OFFER = {
  downloading: tr("Downloading. You can go on using the app.", "Baixando. Você pode continuar usando o app."),
  waiting: tr("Downloaded. Waiting for recordings, video creation, downloads and uploads to finish. CS2 can stay open.", "Baixada. Aguardando gravações, geração de vídeos, downloads e envios terminarem. O CS2 pode ficar aberto."),
  installing: tr("Installing. The app closes and opens again by itself.", "Instalando. O app fecha e abre de novo sozinho."),
  failed: tr("The update did not work. Try again, or download the installer from the project's GitHub page.", "Não deu para atualizar. Tente de novo ou baixe o instalador no GitHub do projeto."),
};

type View = "strategies" | "overlay" | "nades" | "matches" | "match" | "run" | "videos" | "video" | "clips" | "replay" | "record" | "analytics" | "stats" | "skins" | "optimize" | "download" | "settings";
const DEPTH: Record<View, number> = { overlay: 0, strategies: 0, nades: 0, matches: 0, videos: 0, clips: 0, replay: 0, record: 0, analytics: 0, stats: 0, skins: 0, optimize: 0, download: 0, settings: 0, match: 1, video: 1, run: 2 };
const win = getCurrentWindow();

/** The colors follow `color-scheme`; the window follows its own theme (the material behind it, the system's dialogs). */
const paint = ({ theme, accent, glass: liquid, glass_background, less_motion, zoom }: Settings) => {
  const root = document.documentElement;
  root.style.colorScheme = theme === "auto" ? "light dark" : theme;
  win.setTheme(theme === "auto" ? null : theme).catch(() => {});
  if (accent !== "orange" && accent in ACCENTS) root.dataset.accent = accent; else delete root.dataset.accent;
  root.classList.toggle("still", less_motion);
  MotionGlobalConfig.skipAnimations = less_motion;
  void api.zoom(zoom).catch(() => {});
  const allowed = !matchMedia("(prefers-reduced-transparency: reduce)").matches;
  void glass(liquid && allowed, glass_background && allowed).catch(() => {});
};

function App({ first }: { first: Settings }) {
  const [view, setView] = useState<View>("matches");
  const [settings, setSettings] = useState(first);
  const [match, setMatch] = useState<{ demos: Demo[]; summary?: Summary; best?: boolean } | null>(null);
  const [entries, setEntries] = useState<Entry[] | null>(null);
  const [video, setVideo] = useState<Entry | null>(null);
  const [run, setRun] = useState<RunState | null>(null);
  const [note, setNote] = useState<Note | null>(null);
  const [playing, setPlaying] = useState<Playing | null>(null);
  const [offer, setOffer] = useState<Offer | null>(null);
  const [leaving, setLeaving] = useState(false);
  const depth = useRef(0);
  const [upload, setUpload] = useState<Upload | null>(null); // to YouTube
  const [publishing, setPublishing] = useState(false); // its window is open
  const now = useRef({ view, run, settings, uploading: false });
  const uploading = upload?.state === "sending" || upload?.state === "thumbnail";
  now.current = { view, run, settings, uploading };

  const go = (v: View) => setView(v);
  const play: PlayFn = (entry, cover) => setPlaying({ entry, from: cover.getBoundingClientRect() });
  const direction = Math.sign(DEPTH[view] - depth.current);
  useEffect(() => { depth.current = DEPTH[view]; }, [view]);

  const notify = (n: Note | string) => setNote(typeof n === "string" ? { text: n } : n);
  const fail = (e: unknown) => notify({ text: String(e), kind: "error" });
  useEffect(() => {
    if (!note) return;
    const t = setTimeout(() => setNote(null), note.kind === "error" ? 9000 : 6000);
    return () => clearTimeout(t);
  }, [note]);

  const refresh = () => api.videos().then((v) => { setEntries(v); return v; });
  useEffect(() => { refresh().catch(fail); }, [settings.output_dir]);

  const change = (p: Partial<Settings>) => setSettings((s) => ({ ...s, ...p }));
  useEffect(() => {
    if (settings === first) return;
    const t = setTimeout(() => api.saveSettings(settings).catch(fail), 250);
    return () => clearTimeout(t);
  }, [settings]);

  // Both windows share one settings writer, including its debounce after the overlay closes.
  const [channel] = useState(() => new BroadcastChannel("recorder-options"));
  const echo = useRef(false); // what came from the overlay does not go back to it: late, it would undo a slider still moving
  useEffect(() => {
    channel.onmessage = ({data}) => {
      if (data === "read") channel.postMessage(now.current.settings);
      else { echo.current = true; change(data); }
    };
    return () => channel.close();
  }, [channel]);
  useEffect(() => {
    if (!echo.current) channel.postMessage(settings);
    echo.current = false;
  }, [channel, settings]);
  useEffect(() => paint(settings), [settings.theme, settings.accent, settings.glass, settings.glass_background, settings.less_motion, settings.zoom]);
  useEffect(() => {
    const keys = (e: KeyboardEvent) => { // as in a browser
      const { zoom } = now.current.settings, to = { "+": ZOOMS.find((z) => z > zoom), "=": ZOOMS.find((z) => z > zoom), "-": ZOOMS.findLast((z) => z < zoom), "0": 100 }[e.key];
      if (!e.ctrlKey || e.altKey || e.defaultPrevented || !to) return;
      e.preventDefault();
      change({ zoom: to });
    };
    addEventListener("keydown", keys);
    return () => removeEventListener("keydown", keys);
  }, []);

  const finished = async (p: { ok?: Outcome | null; error?: string; cancelled?: boolean }) => {
    if (p.error || p.ok?.script) {
      setRun((r) => r && { ...r, active: false, error: p.error ?? "", cancelled: !!p.cancelled, result: p.ok ?? null });
      return;
    }
    const out = p.ok!, main = out.videos[0];
    if (isShort(main)) { // more Shorts of a video
      await refresh().catch(fail);
      const watching = now.current.view === "run", many = out.videos.length > 1;
      setRun(null);
      if (watching) { showShorts(); go("videos"); }
      return notify(many ? tr(`${out.videos.length} Shorts ready.`, `${out.videos.length} Shorts prontos.`) : tr("Short ready.", "Short pronto."));
    }
    setRun((r) => r && { ...r, text: tr("Making the thumbnails…", "Criando as capas…") });
    try {
      const source = await api.thumbSource(main, 0);
      await makeThumbs(main, source, now.current.settings.thumb_palette);
    } catch (e) {
      notify({ text: tr(`The video is ready, but without thumbnails: ${e}`, `O vídeo ficou pronto, mas sem capas: ${e}`), kind: "error" });
    }
    const list = await refresh().catch(() => []);
    const made = list.find((x) => x.video === main) ?? null;
    if (out.failed.length) notify({ text: tr(`The video is ready without ${out.failed.length} ${out.failed.length === 1 ? "clip that failed" : "clips that failed"}.`, `O vídeo ficou pronto sem ${out.failed.length} ${out.failed.length === 1 ? "clipe que falhou" : "clipes que falharam"}.`), kind: "error" });
    const watching = now.current.view === "run";
    setRun(null);
    if (watching) {
      setVideo(made);
      go(made ? "video" : "videos");
    } else notify(tr("Your video is ready in Videos.", "Seu vídeo está pronto em Vídeos."));
  };

  useEffect(() => {
    const on = [
      listen<string>("say", ({ payload }) => setRun((r) => r && {
        ...r, text: /^(Warning|Aviso):/.test(payload) ? r.text : payload,
        log: [...r.log, `${new Date().toLocaleTimeString(locale)}  ${payload}`],
      })),
      listen<[number, number]>("progress", ({ payload: [done, total] }) => setRun((r) => r && { ...r, done, total, first: r.first ?? { at: Date.now(), done } })),
      listen<Parameters<typeof finished>[0]>("finished", ({ payload }) => void finished(payload)),
      listen<Upload>("publish", ({ payload }) => { setUpload(payload.state ? payload : null); if (payload.id) refresh().catch(fail); }),
      listen("record-kept", () => { go("record"); fail(tr("The app stayed open: the recording is not saved yet.", "O app continuou aberto: a gravação ainda não foi salva.")); }),
      listen<Partial<Settings>>("folders", ({ payload }) => change(payload)),
      listen<Omit<Offer, "version">>("update", ({ payload }) => setOffer((o) => o && { ...o, ...payload })),
      win.onCloseRequested((e) => {
        e.preventDefault();
        const { tray } = now.current.settings;
        if (!tray && (now.current.run?.active || now.current.uploading)) return setLeaving(true);
        void win.hide();
        if (!tray) void api.quit(); // writes the clips still waiting
      }),
    ];
    return () => on.forEach((p) => void p.then((off) => off()));
  }, []);

  const lookForUpdate = async () => {
    const version = await api.checkUpdate();
    if (version) setOffer((o) => o?.state && o.state !== "failed" ? o : { version });
    return !!version;
  };
  useEffect(() => { lookForUpdate().catch(() => {}); }, []); // no internet: next time
  useEffect(() => { api.youtube().then(({ upload: u }) => u.state && setUpload(u), () => {}); }, []); // the page loads again with another language
  const update = () => {
    setOffer((o) => o && { ...o, state: "downloading", percent: 0 });
    api.installUpdate().catch(fail);
  };

  const start = (skip: number[], options: Settings) => begin(false, () => api.start(options, skip).then(unpick));
  const begin = async (shorts: boolean, job: () => Promise<void>) => {
    if (now.current.run?.active) return notify(tr("Wait for the current recording to finish.", "Espere a gravação atual terminar."));
    const before = now.current.view;
    // Before the job, which may end at once.
    setRun({ active: true, cancelling: false, text: "", log: [], done: 0, total: 0, first: null, error: "", cancelled: false, result: null, shorts, again: () => void begin(shorts, job) });
    go("run");
    try {
      await job();
    } catch (e) {
      setRun(null);
      go(before === "run" ? "videos" : before);
      fail(e);
    }
  };
  const cancel = () => {
    setRun((r) => r && { ...r, cancelling: true });
    void api.cancel();
  };

  const tab = (target: View, views: View[], text: string, Icon: typeof Film, count?: number) => (
    <button type="button" aria-current={views.includes(view) ? "page" : undefined} onClick={() => go(target)}>
      {views.includes(view) && <motion.span layoutId="nav" className="pill" transition={spring} />}
      <Icon size={17} strokeWidth={2} aria-hidden /><span>{text}</span>{!!count && <small>{count}</small>}
    </button>
  );

  return (
    <Notify.Provider value={notify}>
      <div className="window">
        <nav className="sidebar" style={{ overflowY: "auto" }} data-tauri-drag-region aria-label={tr("Sections", "Seções")}>
          <div className="brand" data-tauri-drag-region><img src={icon} alt="" width={26} height={26} draggable={false} /><strong>CS2 Highlights</strong></div>
          {tab("matches", ["matches", "match"], tr("Matches", "Partidas"), Clapperboard)}
          {tab("videos", ["videos", "video"], tr("Videos", "Vídeos"), Film, entries?.length)}
          {tab("clips", ["clips"], "Clips", Scissors)}
          {tab("replay", ["replay"], "Replay", History)}
          {tab("record", ["record"], tr("Record", "Gravar"), Video)}
          {tab("analytics", ["analytics"], "YouTube", ChartLine)}
          {tab("stats", ["stats"], "Stats", ChartNoAxesColumn)}
          {tab("nades", ["nades"], "Nades", Bomb)}
          {tab("strategies", ["strategies"], tr("Strategies", "Estratégias"), Waypoints)}
          {tab("overlay", ["overlay"], "Overlay", PanelsTopLeft)}
          {tab("skins", ["skins"], "Skins", Palette)}
          {tab("optimize", ["optimize"], tr("Optimization", "Otimização"), Gauge)}
          {tab("download", ["download"], tr("Download music", "Baixar música"), Get)}
          {tab("settings", ["settings"], tr("Settings", "Ajustes"), Gear)}
          <div className="spacer" data-tauri-drag-region />
          <AnimatePresence>
            {run && view !== "run" && (
              <motion.button key="run" type="button" className="run-card" onClick={() => go("run")} transition={spring}
                initial={{ opacity: 0, y: 12, scale: 0.96 }} animate={{ opacity: 1, y: 0, scale: 1 }} exit={{ opacity: 0, y: 12, scale: 0.96 }}>
                <Ring value={run.total ? run.done / run.total : 0} size={30} width={4} />
                <span><strong>{run.active ? tr("Recording", "Gravando") : run.error ? tr("Not finished", "Não terminou") : tr("Ready", "Pronto")}</strong><small>{run.error || run.text || tr("Getting ready…", "Preparando…")}</small></span>
              </motion.button>
            )}
            {upload && (
              <motion.button key="upload" type="button" className="run-card" transition={spring}
                initial={{ opacity: 0, y: 12, scale: 0.96 }} animate={{ opacity: 1, y: 0, scale: 1 }} exit={{ opacity: 0, y: 12, scale: 0.96 }}
                onClick={() => {
                  const sent = entries?.find((e) => e.video === upload.video);
                  if (!sent) return setUpload(null); // out of the list meanwhile
                  setVideo(sent);
                  go("video");
                  setPublishing(true);
                }}>
                <Ring value={upload.percent / 100} size={30} width={4} />
                <span><strong>{upload.state === "sending" ? tr("Publishing", "Publicando") : upload.state === "error" ? tr("Not published", "Falha ao publicar") : upload.publish_at && Date.parse(upload.publish_at) > Date.now() ? tr("Scheduled", "Agendado") : tr("Published", "Publicado")}</strong><small>{upload.state === "sending" ? `YouTube · ${Math.round(upload.percent)}%` : upload.problem || "YouTube"}</small></span>
              </motion.button>
            )}
          </AnimatePresence>
        </nav>

        <main>
          <motion.div key={view} className="view" initial={{ opacity: 0, x: direction * 24 }} animate={{ opacity: 1, x: 0 }} transition={spring}>
            <Suspense fallback={<div className="empty" role="status">{tr("Loading…", "Carregando…")}</div>}>
              {view === "matches" && <Matches choose={(demos, summary, best) => { setMatch({ demos, summary, best }); go("match"); }} settings={settings} change={change} />}
              {view === "match" && match && (
                <Match best={match.best} demos={match.demos} summary={match.summary} settings={settings} change={change} busy={!!run?.active} start={start} back={() => go("matches")} />
              )}
              {view === "run" && run && (
                <Run run={run} cancel={cancel} back={() => { if (!run.active) setRun(null); go(run.shorts ? "video" : "match"); }} />
              )}
              {view === "videos" && <Videos settings={settings} change={change} entries={entries} refresh={refresh} play={play} choose={(e) => { setVideo(e); go("video"); }} />}
              {view === "video" && video && (
                <VideoPage key={video.video} play={play} entry={entries?.find((e) => e.video === video.video) ?? video} settings={settings} changeSettings={change} busy={!!run?.active} makeShorts={(v, rounds) => void begin(true, () => api.makeShorts(v, rounds))} refresh={() => void refresh().catch(fail)} back={() => go("videos")}
                  upload={upload} publishing={publishing} setPublishing={(on) => { setPublishing(on); if (!on && !uploading && upload?.video === video.video) setUpload(null); }} />
              )}
              {view === "settings" && <SettingsPage settings={settings} change={change} recording={!!run?.active} lookForUpdate={lookForUpdate} />}
              {view === "clips" && <Clips settings={settings} change={change} play={play} />}
              {view === "replay" && <Replay settings={settings} change={change} play={play} />}
              {view === "record" && <Record settings={settings} change={change} play={play} />}
              {view === "analytics" && <Analytics settings={() => go("settings")} />}
              {view === "overlay" && <OverlaySettings />}
              {view === "strategies" && <Strategies />}
              {view === "nades" && <Nades />}
              {view === "stats" && <Stats matches={() => go("matches")} />}
              {view === "download" && <Downloads settings={settings} change={change} tools={() => go("settings")} />}
              {view === "optimize" && <Optimize settings={settings} change={change} />}
              {view === "skins" && <Skins settings={settings} change={change} />}
            </Suspense>
          </motion.div>
        </main>

        <div className="offer-area" role="status" aria-live="polite">
          <AnimatePresence>
            {offer && (
              <motion.section key="offer" className="offer" transition={spring} initial={{ opacity: 0, y: "-130%" }} animate={{ opacity: 1, y: 0 }} exit={{ opacity: 0, y: "-130%" }}>
                <img src={icon} alt="" width={38} height={38} />
                <div>
                  <strong>{offer.state ? tr(`Version ${offer.version}`, `Versão ${offer.version}`) : tr(`Version ${offer.version} is available`, `Versão ${offer.version} disponível`)}</strong>
                  <small>{offer.state ? OFFER[offer.state] : tr("Do you want to update now? The app closes and opens again.", "Quer atualizar agora? O app fecha e abre de novo no fim.")}</small>
                  {offer.state === "downloading" && <progress max={100} value={offer.percent} aria-label={tr("Download of the update", "Download da atualização")} />}
                </div>
                {(!offer.state || offer.state === "failed") && <>
                  <Button onClick={() => setOffer(null)}>{tr("Not now", "Agora não")}</Button>
                  <Button look="primary" onClick={update}>{offer.state ? tr("Try again", "Tentar de novo") : tr("Update", "Atualizar")}</Button>
                </>}
              </motion.section>
            )}
          </AnimatePresence>
        </div>
        <div className="toast-area" role="status" aria-live="polite">
          <AnimatePresence>
            {note && (
              <motion.div key={note.text} className={`toast ${note.kind ?? ""}`} transition={spring} initial={{ opacity: 0, y: 24, scale: 0.96 }} animate={{ opacity: 1, y: 0, scale: 1 }} exit={{ opacity: 0, y: 24, scale: 0.96 }}>
                <span>{note.text}</span>
                {note.undo && <button type="button" onClick={() => { note.undo!(); setNote(null); }}>{tr("Undo", "Desfazer")}</button>}
                <button type="button" aria-label={tr("Close notice", "Fechar aviso")} onClick={() => setNote(null)}><X size={14} /></button>
              </motion.div>
            )}
          </AnimatePresence>
        </div>
        <AnimatePresence>{playing && <Player key={playing.entry.video} playing={playing} close={() => setPlaying(null)} />}</AnimatePresence>
        <Confirm open={leaving} close={() => setLeaving(false)} title={run?.active ? tr("Quit and cancel the recording?", "Sair e cancelar a gravação?") : tr("Quit and cancel the upload?", "Sair e cancelar o envio?")}
          text={run?.active ? tr("The finished clips are kept and will be used next time.", "Os clipes prontos ficam guardados e serão aproveitados na próxima vez.") : tr("The video will not reach YouTube. You can publish it again later.", "O vídeo não vai chegar ao YouTube. Dá para publicar de novo depois.")}
          action={tr("Cancel and quit", "Cancelar e sair")} cancel={run?.active ? tr("Continue recording", "Continuar gravando") : tr("Continue sending", "Continuar enviando")} run={() => { cancel(); void api.quit(); }} />
      </div>
    </Notify.Provider>
  );
}

// shortcut: Mica needs Windows 11 (platform version 13+); older systems get a solid window.
type UAData = { getHighEntropyValues(h: string[]): Promise<{ platformVersion: string }> };
const ua = (navigator as Navigator & { userAgentData?: UAData }).userAgentData;
ua?.getHighEntropyValues(["platformVersion"]).then((v) => {
  if (parseInt(v.platformVersion) < 13) document.documentElement.classList.add("solid");
});
addEventListener("contextmenu", (e) => { if (!(e.target as HTMLElement).closest("input, textarea, pre")) e.preventDefault(); });

api.settings().then((s) => {
  paint(s); // before the window shows
  createRoot(document.getElementById("root")!).render(<MotionConfig reducedMotion="user"><App first={s} /></MotionConfig>);
  void win.show();
});

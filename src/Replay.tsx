// Replay: films the window of one app while it is on and saves the last minutes when asked. Record.tsx uses its parts.
import { listen } from "@tauri-apps/api/event";
import { Eye, EyeOff, FolderOpen, Play, Power, Save, Trash2 } from "lucide-react";
import { useEffect, useState } from "react";
import { api, keyName, type AppWindow, type Entry, mmss, type Replay as File, type ReplayData, type ReplayOptions, type Settings, watchShown, when } from "./api";
import { Cover, type PlayFn } from "./Player";
import { ShortcutButton, useFolders } from "./SettingsPage";
import { Button, Group, Options, PathRow, Row, Segmented, Select, Slider, Stepper, useNotify, useTry } from "./ui";
import { locale, tr } from "./i18n";

export const appName = (exe: string) => exe.replace(/\.exe$/i, "");
export const size = (bytes: number) => bytes < 1e9 ? `${Math.max(1, Math.round(bytes / 1e6))}\u00a0MB` : `${(bytes / 1e9).toLocaleString(locale, { maximumFractionDigits: 1 })}\u00a0GB`;
const entry = (r: File): Entry => ({
  video: r.path, title: `${r.app} · ${when(r.date)}`, description: "", tags: [], thumbnail: "", saved: "", published: false, hidden: false, auto: false,
});

/** The window of the app now, as the recording has it. */
export function Preview({ exe, minimized }: { exe: string; minimized: boolean }) {
  const app = appName(exe);
  const [retry, restart] = useState(0);
  const [problem, fail] = useState("");
  const [picture, setPicture] = useState<{ url: string; paused: boolean }>(), attempt = useTry();
  useEffect(() => {
    let open = true, last = "";
    fail("");
    setPicture(minimized && !retry ? { url: "", paused: true } : undefined);
    const timer = window.setTimeout(() => {
      if (open) fail(tr("No frames received.", "A janela não enviou imagens."));
    }, 6000);
    api.replayPreview(exe, (frame) => {
      if (!open) return;
      clearTimeout(timer);
      fail("");
      if (frame !== "paused") {
        if (last) URL.revokeObjectURL(last);
        last = frame === "closed" ? "" : URL.createObjectURL(new Blob([frame], { type: "image/jpeg" }));
      }
      setPicture({ url: last, paused: frame === "paused" });
    }).catch(e => { clearTimeout(timer); if (open) fail(String(e)); });
    return () => { clearTimeout(timer); open = false; if (last) URL.revokeObjectURL(last); void api.replayPreviewStop(); };
  }, [exe, retry]);
  return (
    <>
      <div className="preview">
        {picture?.url && <img src={picture.url} alt={picture.paused ? tr(`Last frame of ${app}`, `Última imagem de ${app}`) : tr(`${app}, as it is recorded`, `${app}, do jeito que é gravado`)} />}
        {problem ? <p role="alert">{problem} <Button onClick={() => restart(n => n + 1)}>{tr("Retry", "Tentar de novo")}</Button></p>
          : picture?.paused ? <p role="status">{picture.url ? tr("Last frame · No new frames", "Último quadro · Sem novas imagens")
          : tr(`${app} is minimized and isn't sending frames.`, `O ${app} está minimizado e não envia imagens.`)}</p>
          : !picture?.url && <p role="status">{picture ? tr(`Open ${app} to see it here.`, `Abra o ${app} para ver aqui.`) : tr("Opening…", "Abrindo…")}</p>}
      </div>
      {picture?.paused && <Button onClick={() => attempt(async () => {
        // The active capture resumes when Windows restores the source.
        await api.replayRestore(exe);
      })}>{tr("Restore window", "Restaurar janela")}</Button>}
      <p className="note">{picture?.paused ? tr("Restore the window to resume live video.", "Restaure a janela para voltar a ver o vídeo ao vivo.")
        : tr("This is how the video comes out. The preview only runs while this is open.", "É assim que o vídeo sai. A prévia só roda enquanto isto estiver aberto.")}</p>
    </>
  );
}

/** The open windows, to choose one. `state`: looks again when it changes. */
export function useApps(app: string, state?: string) {
  const [windows, setWindows] = useState<AppWindow[]>([]), attempt = useTry();
  useEffect(() => {
    const look = () => attempt(() => api.replayWindows().then(setWindows));
    look();
    addEventListener("focus", look); // the person may have opened the app just now
    return () => removeEventListener("focus", look);
  }, [state]);
  const apps = new Map<string, AppWindow>();
  for (const w of windows) {
    const id = w.exe.toLowerCase();
    if (!apps.has(id)) apps.set(id, w); // The largest window of each app comes first.
  }
  const chosen = apps.get(app.toLowerCase())?.exe ?? app;
  const options = [...apps.values()].map(({ exe, title, minimized }): [string, string] => {
    const name = appName(exe) + (minimized ? tr(" (minimized)", " (minimizado)") : "");
    return [exe, title === appName(exe) ? name : `${name} · ${title}`];
  });
  for (const exe of [chosen, "Discord.exe"]) if (!options.some(([v]) => v.toLowerCase() === exe.toLowerCase())) options.unshift([exe, tr(`${appName(exe)} (closed)`, `${appName(exe)} (fechado)`)]);
  return { chosen, options, minimized: !!apps.get(chosen.toLowerCase())?.minimized };
}

/** What both tabs ask about the video. */
export function PictureRows({ o, set, of }: { o: ReplayOptions; set: (p: Partial<ReplayOptions>) => void; of: string }) {
  return <>
    <Row label={tr("Resolution", "Resolução")} hint={tr("Always horizontal, with black bars when the window has another shape", "Sempre horizontal, com barras pretas quando a janela tem outro formato")}>
      <Segmented label={`${tr("Resolution", "Resolução")} ${of}`} value={`${o.height}`} set={(v) => set({ height: Number(v) })} options={[["720", "720p"], ["1080", "1080p"], ["1440", "1440p"]]} />
    </Row>
    <Row label={tr("Frames per second", "Quadros por segundo")}>
      <Segmented label={`${tr("Frames per second", "Quadros por segundo")} ${of}`} value={`${o.fps}`} set={(v) => set({ fps: Number(v) })} options={[["30", "30"], ["60", "60"]]} />
    </Row>
    <Row label={tr("Quality", "Qualidade")} hint={tr("Higher quality, larger file", "Mais alta, arquivo maior")}><Stepper label={`${tr("Quality", "Qualidade")} ${of}`} value={o.mbps} set={(mbps) => set({ mbps })} min={5} max={50} step={5} unit=" Mbps" /></Row>
  </>;
}

/** The saved files, newest first. */
export function Files({ list, play, load, remove, removed }: { list?: File[]; play: PlayFn; load: () => void; remove: (path: string) => Promise<void>; removed: string }) {
  const attempt = useTry(), notify = useNotify();
  return (
    <div className="grid">
      {list?.map((r) => {
        const e = entry(r);
        return (
          <article key={r.path} className="card">
            <button type="button" className="poster" onClick={(x) => play(e, x.currentTarget)} aria-label={tr(`Watch ${e.title}`, `Assistir ${e.title}`)}>
              <Cover entry={e} version={r.date} />
              <span className="chip">{mmss(r.seconds)}</span>
              <span className="play" aria-hidden><Play size={16} fill="currentColor" /></span>
            </button>
            <div className="clip-foot">
              <div><h2>{r.app}</h2><p>{when(r.date)} · {size(r.size)}</p></div>
              <button type="button" aria-label={tr(`Show ${e.title} in its folder`, `Mostrar ${e.title} na pasta`)} onClick={() => attempt(() => api.reveal(r.path))}><FolderOpen size={15} /></button>
              <button type="button" aria-label={tr(`Delete ${e.title}`, `Apagar ${e.title}`)} onClick={() => attempt(async () => {
                await remove(r.path);
                load();
                notify(removed);
              })}><Trash2 size={15} /></button>
            </div>
          </article>
        );
      })}
    </div>
  );
}

export function Replay({ settings, change, play }: { settings: Settings; change: (s: Partial<Settings>) => void; play?: PlayFn }) {
  const [data, setData] = useState<ReplayData | null>(null);
  const [preview, setPreview] = useState(false);
  const [shown, see] = useState(true);
  useEffect(() => watchShown(see), []);
  const attempt = useTry(), notify = useNotify();
  const o = settings.replay;
  const set = (p: Partial<ReplayOptions>) => change({ replay: { ...o, ...p } });
  const { setFolder, ask } = useFolders({ settings, change });

  const load = () => attempt(() => api.replayState(!play).then(setData));
  useEffect(() => {
    load();
    const off = listen("replay", load);
    return () => void off.then((f) => f());
  }, [o.dir, settings.output_dir]);
  const { chosen, options, minimized } = useApps(o.app, data?.status.state);
  const status = data?.status, app = appName(o.app);
  const recording = o.on && status?.state === "recording";
  const say = recording ? [tr(`Recording ${app}`, `Gravando ${app}`), tr(`${keyName(o.key)} saves the last ${o.minutes} min, also with this app in the background.`, `${keyName(o.key)} salva os últimos ${o.minutes} min, também com este app em segundo plano.`)]
    : !o.on ? [tr("Replay is off", "Replay desativado"), tr("Turn it on to record the window of an app and save only the minutes you want.", "Ative para gravar a janela de um app e salvar só os minutos que você quiser.")]
    : status?.state === "paused" ? [tr(`Recording paused · ${app}`, `Gravação pausada · ${app}`), tr("Restore the minimized window to resume recording.", "Restaure a janela minimizada para retomar a gravação.")]
    : [tr(`Waiting for ${app}`, `Esperando ${app}`), tr("Recording starts when the app sends frames, even if minimized.", "A gravação começa quando o app envia imagens, mesmo minimizado.")];
  const waiting = size(o.minutes * 60 * ((o.mbps * 1e6) / 8 + 192e3 * (o.voice ? 2 : 1)));

  const controls = (
  <Group note={tr(`While on, the last minutes take up to ${waiting} of the disk. Turning it off, or changing the app or the quality, discards what was not saved. If other people are in the call, tell them you are recording.`, `Ativado, os últimos minutos ocupam até ${waiting} do disco. Desativar, ou trocar o app ou a qualidade, descarta o que não foi salvo. Se houver outras pessoas na call, avise que você está gravando.`)}>
    <Row label={tr("Sound", "Som")}>
      <Segmented label={tr("Sound of the replays", "Som dos replays")} value={o.voice ? "voice" : "app"} set={(v) => set({ voice: v === "voice" })} options={[["voice", tr("App and my voice", "App e minha voz")], ["app", tr("App only", "Só o app")]]} />
    </Row>
    <Row label={tr("Minutes to keep", "Minutos guardados")} hint={tr("How much each replay saves", "Quanto cada replay salva")}><Slider label={tr("Minutes to keep", "Minutos guardados")} value={o.minutes} set={(minutes) => set({ minutes })} min={1} max={120} step={1} format={(v) => `${v}`} /></Row>
    <Row label={tr("Shortcut", "Atalho")} hint={tr("Saves the replay at once", "Salva o replay na hora")}><ShortcutButton value={o.key} set={(key) => set({ key })} /></Row>
    <PictureRows o={o} set={set} of={tr("of the replays", "dos replays")} />
    <PathRow label={tr("Replays folder", "Pasta dos replays")} value={o.dir} set={(dir) => setFolder({ replay: { ...o, dir } })} empty={tr("Replays, inside the videos folder", "Replays, dentro da pasta de vídeos")} clear={tr("Use the default", "Usar a padrão")} />
  </Group>
  );
  return (
    <div className="page">
      {play && <header className="page-head">
        <h1>Replay</h1>
        <div className="actions">
          {!!data?.list.length && <Button icon={<FolderOpen size={15} />} onClick={() => attempt(() => api.open(data.folder))}>{tr("Open folder", "Abrir pasta")}</Button>}
          <Options title={tr("Replay settings", "Ajustes do Replay")}>
            {controls}
          </Options>
        </div>
      </header>}

      <section className={`recorder ${recording ? "on" : ""}`} aria-label={tr("Recording", "Gravação")}>
        <span className="rec-dot" aria-hidden />
        <div className="row-text" role="status">
          <strong>{say[0]}</strong>
          <small>{status?.problem || say[1]}</small>
        </div>
        {o.on && <Button look="primary" icon={<Save size={15} />} disabled={!status?.ready || status.saving} onClick={() => attempt(async () => {
          await api.replaySave();
          load();
          notify(tr("Replay saved.", "Replay salvo."));
        })}>{status?.saving ? tr("Saving…", "Salvando…") : tr("Save replay", "Salvar replay")}</Button>}
        <Button aria-expanded={preview} aria-controls={preview ? "replay-preview" : undefined} onClick={() => setPreview(!preview)}
          icon={preview ? <EyeOff size={15} aria-hidden /> : <Eye size={15} aria-hidden />}>
          {preview ? tr("Hide preview", "Ocultar prévia") : tr("Preview", "Prévia")}
        </Button>
        <Button look={o.on ? undefined : "primary"} icon={<Power size={15} />} onClick={() => set({ on: !o.on })}>{o.on ? tr("Turn off", "Desativar") : tr("Turn on", "Ativar")}</Button>
      </section>

      <Group>
        <Row label="App" hint={tr("Only its window is recorded, never the whole screen", "Só a janela dele é gravada, nunca a tela inteira")}><Select label={tr("App to record", "App a gravar")} value={chosen} set={(v) => set({ app: v })} options={options} /></Row>
      </Group>

      {preview && (
        <section id="replay-preview" className="group replay-preview" aria-label={tr(`Preview of ${app}`, `Prévia de ${app}`)}>
          {shown && <Preview key={chosen} exe={chosen} minimized={minimized} />}
        </section>
      )}

      {!play ? controls : <section className="group">
        <h2>{tr("Saved replays", "Replays salvos")}</h2>
        {data?.list.length === 0 && <p className="note">{tr("No replays yet. The ones you save show up here.", "Nenhum replay ainda. Os que você salvar aparecem aqui.")}</p>}
        <Files list={data?.list} play={play} load={load} remove={api.replayDelete} removed={tr("The replay went to the Recycle Bin.", "O replay foi para a Lixeira.")} />
      </section>}
      {ask}
    </div>
  );
}

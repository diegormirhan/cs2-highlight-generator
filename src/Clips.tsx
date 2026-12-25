// Clips recorded while the user plays: what the recorder is doing now and the files it made. Its options are behind the Settings button.
import { listen } from "@tauri-apps/api/event";
import { FolderOpen, Play, Power, Trash2 } from "lucide-react";
import { Fragment, useEffect, useState } from "react";
import { api, type Clip, type ClipData, type Entry, type Settings, time } from "./api";
import { MapTile } from "./Matches";
import { Cover, type PlayFn } from "./Player";
import { ClipSettings } from "./SettingsPage";
import { Button, Day, Options, Select, useNotify, useTry } from "./ui";
import { tr } from "./i18n";

const LABEL: Record<string, string> = { ACE: "Ace", FACA: tr("Knife", "Faca"), Clipe: tr("Shortcut", "Atalho") };
const entry = (c: Clip): Entry => ({
  video: c.path, title: `${LABEL[c.label] ?? c.label} · ${c.map}`, description: "", tags: [], thumbnail: "", saved: "", published: false, hidden: false, auto: false,
});
const nice = (map: string) => map.replace(/^\w{2}_/, "").replace(/^./, (c) => c.toUpperCase());
export const keyName = (key: string) => key.replace(/Key|Digit/, "").replaceAll("+", " + ");

export function Clips({ settings, change, play }: { settings: Settings; change: (s: Partial<Settings>) => void; play: PlayFn }) {
  const [data, setData] = useState<ClipData | null>(null);
  const [shown, setShown] = useState("all");
  const attempt = useTry(), notify = useNotify();
  const o = settings.clips;

  const load = () => attempt(() => api.clips().then(setData));
  useEffect(() => {
    load();
    const off = listen("clips", load);
    return () => void off.then((f) => f());
  }, [o.dir, settings.output_dir]);

  const status = data?.status, live = status?.live;
  const recording = status?.state === "recording";
  const say = !o.on ? [tr("Clipping is off", "Clipping desativado"), tr("Turn it on and the app records your best plays while you play.", "Ative para o app gravar suas melhores jogadas enquanto você joga.")]
    : recording ? [tr("Recording", "Gravando"), tr(`${keyName(o.key)} saves the last ${o.length} seconds.`, `${keyName(o.key)} salva os últimos ${o.length} segundos.`)]
    : status?.state === "starting" ? [tr("Starting to record…", "Começando a gravar…"), tr("Waiting for the picture of CS2.", "Esperando a imagem do CS2.")]
    : status?.state === "idle" ? [tr("Waiting for a competitive match", "Esperando uma partida competitiva"), status.heard ? tr("Clips are recorded only in Competitive and Premier.", "Os clipes gravam só no Competitivo e no Premier.") : tr("CS2 has not reported the match yet. If it was already open when you turned clipping on, reopen the game.", "O CS2 ainda não informou a partida. Se ele já estava aberto quando você ativou o clipping, reabra o jogo.")]
    : [tr("Waiting for CS2", "Esperando o CS2"), tr(`Recording starts by itself in Competitive and Premier. ${settings.tray ? "You can close this window: the app stays by the clock." : "Keep the app open or minimized."}`, `A gravação começa sozinha no Competitivo e no Premier. ${settings.tray ? "Pode fechar esta janela: o app fica perto do relógio." : "Deixe o app aberto ou minimizado."}`)];
  const kinds = [...new Set(data?.list.map((c) => c.label))];
  const list = data?.list.filter((c) => shown === "all" || c.label === shown);

  return (
    <div className="page">
      <header className="page-head">
        <h1>Clips</h1>
        <div className="actions">
          {kinds.length > 1 && <Select label={tr("Kind of clip", "Tipo de clipe")} value={shown} set={setShown} options={[["all", tr("All", "Todos")], ...kinds.map((k): [string, string] => [k, LABEL[k] ?? k])]} />}
          {!!data?.list.length && <Button icon={<FolderOpen size={15} />} onClick={() => attempt(() => api.open(data.folder))}>{tr("Open folder", "Abrir pasta")}</Button>}
          <Options title={tr("Clips settings", "Ajustes dos clipes")}><ClipSettings settings={settings} change={change} /></Options>
        </div>
      </header>

      <section className={`recorder ${recording ? "on" : ""}`} aria-label={tr("Recording", "Gravação")}>
        {live?.map ? <MapTile map={nice(live.map)} /> : <span className="rec-dot" aria-hidden />}
        <div className="row-text" role="status">
          <strong>{say[0]}{live?.map && ` · ${nice(live.map)}`}</strong>
          <small>{status?.problem || say[1]}</small>
        </div>
        {live?.map && (
          <div className="live">
            <b>{live.side === "T" ? `${live.t} : ${live.ct}` : `${live.ct} : ${live.t}`}</b>
            <small>{live.kills} / {live.deaths} / {live.assists}</small>
          </div>
        )}
        {!!status?.pending && <small className="pending">{status.pending === 1 ? tr("1 clip will be saved", "1 clipe será salvo") : tr(`${status.pending} clips will be saved`, `${status.pending} clipes serão salvos`)} {tr("when the match ends", "no fim da partida")}</small>}
        <Button look={o.on ? undefined : "primary"} icon={<Power size={15} />} onClick={() => change({ clips: { ...o, on: !o.on } })}>{o.on ? tr("Turn clipping off", "Desativar clipping") : tr("Turn clipping on", "Ativar clipping")}</Button>
      </section>

      {data?.list.length === 0 && <div className="empty"><h2>{tr("No clips yet", "Nenhum clipe ainda")}</h2><p>{tr("Multikills become clips by themselves. To keep any other play, press", "Multikills viram clipes sozinhos. Para guardar qualquer outra jogada, aperte")} {keyName(o.key)} {tr("during the match.", "durante a partida.")}</p></div>}
      <div className="grid">
        {list?.map((c, i) => {
          const e = entry(c);
          return (
            <Fragment key={c.path}>
              <Day of={c.date} after={list[i - 1]?.date} />
              <article className="card">
                <button type="button" className="poster" onClick={(x) => play(e, x.currentTarget)} aria-label={tr(`Watch ${e.title}`, `Assistir ${e.title}`)}>
                  <Cover entry={e} version={c.date} />
                  <span className="chip">{LABEL[c.label] ?? c.label}</span>
                  <span className="play" aria-hidden><Play size={16} fill="currentColor" /></span>
                </button>
                <div className="clip-foot">
                  <div><h3>{c.map}</h3><p>{time(c.date)}</p></div>
                  <button type="button" aria-label={tr(`Show ${e.title} in its folder`, `Mostrar ${e.title} na pasta`)} onClick={() => attempt(() => api.reveal(c.path))}><FolderOpen size={15} /></button>
                  <button type="button" aria-label={tr(`Delete ${e.title}`, `Apagar ${e.title}`)} onClick={() => attempt(async () => {
                    await api.deleteClip(c.path);
                    load();
                    notify(tr("The clip went to the Recycle Bin.", "O clipe foi para a Lixeira."));
                  })}><Trash2 size={15} /></button>
                </div>
              </article>
            </Fragment>
          );
        })}
      </div>
    </div>
  );
}

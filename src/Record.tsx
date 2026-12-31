// Record: films the window of one app from Start to Stop, with the parts of Replay.tsx.
import { listen } from "@tauri-apps/api/event";
import { Circle, Eye, EyeOff, FolderOpen, Save, Square, Trash2 } from "lucide-react";
import { useEffect, useState } from "react";
import { api, mmss, type RecordData, type ReplayOptions, type Settings, watchShown } from "./api";
import { tr } from "./i18n";
import type { PlayFn } from "./Player";
import { appName, Files, PictureRows, Preview, size, useApps } from "./Replay";
import { ShortcutButton, useFolders } from "./SettingsPage";
import { Button, Confirm, Group, Options, PathRow, Row, Segmented, Select, useNotify, useTry } from "./ui";

/** The time recorded, counted here from what the engine said last. */
function Time({ from, running }: { from: number; running: boolean }) {
  const [seconds, set] = useState(from);
  useEffect(() => {
    set(from);
    if (!running) return;
    const start = performance.now(), timer = setInterval(() => set(from + (performance.now() - start) / 1000), 500);
    return () => clearInterval(timer);
  }, [from, running]);
  return <>{mmss(Math.floor(seconds))}</>;
}

export function Record({ settings, change, play }: { settings: Settings; change: (s: Partial<Settings>) => void; play: PlayFn }) {
  const [data, setData] = useState<RecordData | null>(null);
  const [preview, setPreview] = useState(false), [discarding, setDiscarding] = useState(false), [asked, setAsked] = useState(false);
  const [shown, see] = useState(true);
  const attempt = useTry(), notify = useNotify();
  const o = settings.record;
  const set = (p: Partial<ReplayOptions>) => change({ record: { ...o, ...p } });
  const { setFolder, ask } = useFolders({ settings, change });

  const load = () => attempt(() => api.recordState().then(setData));
  useEffect(() => watchShown(see), []);
  useEffect(() => {
    if (!shown) return;
    load();
    const off = listen("record", load);
    return () => void off.then((f) => f());
  }, [o.dir, settings.output_dir, shown]);

  const status = data?.status, state = status?.state ?? "";
  const { chosen, options, minimized } = useApps(o.app, state);
  const going = state === "recording" || state === "waiting" || state === "paused", app = appName(going ? status!.app : o.app);
  const time = <Time key={state} from={status?.seconds ?? 0} running={state === "recording" && shown} />;
  const [title, text] = {
    "": [tr("Ready to record", "Pronto para gravar"), tr("Records the window of the app until you stop it.", "Grava a janela do app até você parar.")],
    recording: [tr(`Recording ${app}`, `Gravando ${app}`), tr("It goes on in the background and in the other tabs.", "Continua em segundo plano e nas outras abas.")],
    waiting: [tr(`Waiting for ${app}`, `Esperando ${app}`), tr("It records when the window opens. What is already recorded is kept.", "Grava quando a janela abrir. O que já foi gravado está guardado.")],
    paused: [tr(`Recording paused · ${app}`, `Gravação pausada · ${app}`), tr("Restore the minimized window to go on.", "Restaure a janela minimizada para continuar.")],
    saving: [tr("Saving the recording…", "Salvando a gravação…"), tr("A long one can take a few minutes. Don't close the app.", "Uma longa pode levar alguns minutos. Não feche o app.")],
    failed: [tr("The recording was not saved yet", "A gravação ainda não foi salva"), ""],
  }[state];
  const stop = () => {
    setAsked(true);
    attempt(async () => {
      try {
        await api.recordStop();
        notify(tr("Recording saved.", "Gravação salva."));
      } finally { setAsked(false); }
    });
  };
  const hour = size(3600 * ((o.mbps * 1e6) / 8 + 192e3 * (o.voice ? 2 : 1)));

  return (
    <div className="page">
      <header className="page-head">
        <h1>{tr("Record", "Gravar")}</h1>
        <div className="actions">
          {!!data?.list.length && <Button icon={<FolderOpen size={15} />} onClick={() => attempt(() => api.open(data.folder))}>{tr("Open folder", "Abrir pasta")}</Button>}
          <Options title={tr("Record settings", "Ajustes do Gravar")}>
            <Group note={tr(`One hour takes up to ${hour} of the disk while recording, and saving needs as much again for a moment. Changes here are for the next recording. If other people are in the call, tell them you are recording.`, `Uma hora ocupa até ${hour} do disco durante a gravação, e salvar precisa de outro tanto por um momento. O que mudar aqui vale para a próxima gravação. Se houver outras pessoas na call, avise que você está gravando.`)}>
              <Row label={tr("Sound", "Som")}>
                <Segmented label={tr("Sound of the recordings", "Som das gravações")} value={o.voice ? "voice" : "app"} set={(v) => set({ voice: v === "voice" })} options={[["voice", tr("App and my voice", "App e minha voz")], ["app", tr("App only", "Só o app")]]} />
              </Row>
              <Row label={tr("Shortcut", "Atalho")} hint={tr("Starts and stops, also inside a game. Backspace leaves none", "Começa e para, também dentro de um jogo. Backspace deixa sem atalho")}><ShortcutButton optional value={o.key} set={(key) => set({ key })} /></Row>
              <PictureRows o={o} set={set} of={tr("of the recordings", "das gravações")} />
              <PathRow label={tr("Recordings folder", "Pasta das gravações")} value={o.dir} set={(dir) => setFolder({ record: { ...o, dir } })} empty={tr("Recordings, inside the videos folder", "Recordings, dentro da pasta de vídeos")} clear={tr("Use the default", "Usar a padrão")} />
            </Group>
          </Options>
        </div>
      </header>

      <section className={`recorder ${state === "recording" ? "on" : ""}`} aria-label={tr("Recording", "Gravação")}>
        <span className="rec-dot" aria-hidden />
        <div className="row-text">
          <strong><span role="status">{title}</span>{(going || state === "failed") && <> · {time}</>}</strong>
          <small role={state === "failed" ? "alert" : undefined}>{status?.problem || text}</small>
        </div>
        {!going && state !== "saving" && state !== "failed" && <Button aria-expanded={preview} aria-controls={preview ? "record-preview" : undefined} onClick={() => setPreview(!preview)}
          icon={preview ? <EyeOff size={15} aria-hidden /> : <Eye size={15} aria-hidden />}>{preview ? tr("Hide preview", "Ocultar prévia") : tr("Preview", "Prévia")}</Button>}
        {state === "failed" ? <>
          <Button icon={<Trash2 size={15} />} onClick={() => setDiscarding(true)}>{tr("Discard", "Descartar")}</Button>
          <Button look="primary" icon={<Save size={15} />} disabled={asked} onClick={stop}>{tr("Save again", "Salvar de novo")}</Button>
        </> : going ? <Button look="primary" icon={<Square size={13} fill="currentColor" />} disabled={asked} onClick={stop}>{tr("Stop and save", "Parar e salvar")}</Button>
          : <Button look="primary" icon={<Circle size={13} fill="currentColor" />} disabled={!data || state === "saving" || asked} onClick={() => attempt(async () => {
            await api.saveSettings(settings); // an app chosen just now
            await api.recordStart();
            setPreview(false);
          })}>{state === "saving" ? tr("Saving…", "Salvando…") : tr("Start recording", "Começar a gravar")}</Button>}
      </section>

      {!going && <Group>
        <Row label="App" hint={tr("Only its window is recorded, never the whole screen", "Só a janela dele é gravada, nunca a tela inteira")}><Select label={tr("App to record", "App a gravar")} value={chosen} set={(v) => set({ app: v })} options={options} /></Row>
      </Group>}

      {preview && !going && <section id="record-preview" className="group replay-preview" aria-label={tr(`Preview of ${app}`, `Prévia de ${app}`)}>
        {shown && <Preview key={chosen} exe={chosen} minimized={minimized} />}
      </section>}

      <section className="group">
        <h2>{tr("Recordings", "Gravações")}</h2>
        {data?.list.length === 0 && <p className="note">{tr("No recordings yet. They show up here when you stop.", "Nenhuma gravação ainda. Elas aparecem aqui quando você parar.")}</p>}
        <Files list={data?.list} play={play} load={load} remove={api.recordDelete} removed={tr("The recording went to the Recycle Bin.", "A gravação foi para a Lixeira.")} />
      </section>
      <Confirm open={discarding} close={() => setDiscarding(false)} title={tr("Discard the recording?", "Descartar a gravação?")} text={tr("It was not saved, and cannot be brought back.", "Ela não foi salva e não dá para recuperar.")}
        action={tr("Discard", "Descartar")} cancel={tr("Keep", "Manter")} run={() => attempt(api.recordDiscard)} />
      {ask}
    </div>
  );
}

import { getVersion } from "@tauri-apps/api/app";
import { listen } from "@tauri-apps/api/event";
import { useEffect, useState } from "react";
import { AlertDialog } from "radix-ui";
import { CircleAlert, CircleCheck, FolderOpen, Volume2 } from "lucide-react";
import { type Accounts, api, type ClipOptions, keyName, type MoveProgress, type MoveResult, type Settings, type Tool } from "./api";
import { ACCENTS, Button, Group, PathRow, Row, Segmented, Select, Slider, Stepper, SwitchRow, useNotify, useTry, ZOOMS } from "./ui";
import { tr } from "./i18n";
import { Look } from "./Look";
import { ClutchTitle } from "./ClutchTitle";

const SIZES: [string, string][] = [["1280x720", "720p"], ["1920x1080", "1080p"], ["2560x1440", "1440p"]];
const ENCODERS: [string, string][] = [["h264_amf", tr("H.264 (AMD card)", "H.264 (placa AMD)")], ["hevc_amf", tr("HEVC (AMD card)", "HEVC (placa AMD)")], ["av1_amf", tr("AV1 (AMD card)", "AV1 (placa AMD)")], ["libx264", tr("H.264 (processor)", "H.264 (processador)")]];
const FILTERS: [string, string][] = [["none", tr("None", "Nenhum")], ["cinema", tr("Cinema", "Cinema")], ["warm", tr("Warm", "Quente")], ["cold", tr("Cold", "Frio")], ["noir", tr("Black and white", "Preto e branco")]];
const SKIES: [string, string][] = [["none", tr("The map's", "O do mapa")], ["sunset", tr("Sunset", "Fim de tarde")], ["storm", tr("Storm", "Tempestade")], ["night", tr("Night", "Noite")], ["blue", tr("Clear blue", "Azul limpo")]];
const AUTO: [string, string][] = [["2K", "2 kills"], ["3K", "3 kills"], ["4K", "4 kills"], ["ACE", "Ace"], ["FACA", tr("Knife", "Faca")]];
const CHIMES: [string, string][] = [["marimba", "Marimba"], ["cristal", tr("Crystal", "Cristal")], ["kalimba", "Kalimba"], ["piano", "Piano"]];
const keep = (options: [string, string][], value: string) => (options.some((o) => o[0] === value) ? options : [...options, [value, value] as [string, string]]);

/** Takes the next keys pressed as the shortcut. */
/** `optional`: Backspace leaves no shortcut. */
export function ShortcutButton({ value, set, optional }: { value: string; set: (v: string) => void; optional?: boolean }) {
  const name = value ? keyName(value) : tr("None", "Nenhum");
  const [listening, setListening] = useState(false);
  return (
    <Button data-listening={listening || undefined} aria-label={tr(`Shortcut: ${name}. Click to change`, `Atalho: ${name}. Clique para trocar`)} onClick={() => setListening(true)} onBlur={() => setListening(false)} onKeyDown={(e) => {
      if (!listening) return;
      e.preventDefault();
      if (/^(Control|Shift|Alt|Meta)/.test(e.code)) return;
      setListening(false);
      if (e.code === "Escape") return;
      if (optional && e.code === "Backspace") return set("");
      set([e.ctrlKey && "Ctrl", e.altKey && "Alt", e.shiftKey && "Shift", e.code].filter(Boolean).join("+"));
    }}>{listening ? tr("Press the key…", "Aperte a tecla…") : name}</Button>
  );
}

const SERVICES: [keyof Accounts, string, string][] = [
  ["steam", "Steam", tr("Brings all your matches to the Stats tab", "Traz todas as suas partidas para a aba Stats")],
  ["ncs", "NCS", tr("Gives you 20 songs a day instead of 3", "Libera 20 músicas por dia, em vez de 3")],
  ["youtube", "YouTube", tr("For YouTube Music and for posting on the site", "Para o YouTube Music e para postar pelo site")],
  ["youtube_dl", tr("YouTube for yt-dlp", "YouTube para yt-dlp"), tr("A separate account for yt-dlp, so YouTube won't refuse", "Uma conta separada para o yt-dlp, para o YouTube não recusar")],
  ["instagram", "Instagram", tr("To post the videos from the app", "Para postar os vídeos pelo app")],
  ["tiktok", "TikTok", tr("To post the videos from the app", "Para postar os vídeos pelo app")],
];

function AccountsGroup() {
  const [has, setHas] = useState<Accounts | null>(null);
  const [busy, setBusy] = useState("");
  const attempt = useTry();
  const look = () => api.accounts().then(setHas);
  useEffect(() => { attempt(look); }, []);
  const run = (service: string, what: () => Promise<unknown>) => attempt(async () => {
    setBusy(service);
    try { await what(); } finally { setBusy(""); await look(); }
  });
  return (
    <Group title={tr("Accounts", "Contas")} note={tr("You sign in on the page of each service, and your password does not go through the app.", "Você entra na página de cada serviço, e sua senha não passa pelo app.")}>
      {SERVICES.map(([id, name, why]) => (
        <Row key={id} label={name} hint={busy === id ? tr("Please wait…", "Aguarde…") : has?.[id] ? tr("Signed in on this PC", "Conectada neste PC") : why}>
          {has && (has[id]
            ? <Button aria-label={tr(`Sign out of ${name}`, `Sair da conta ${name}`)} disabled={!!busy} onClick={() => run(id, () => api.signOut(id))}>{tr("Sign out", "Sair")}</Button>
            : <Button look="primary" aria-label={tr(`Sign in to ${name}`, `Entrar na conta ${name}`)} disabled={!!busy} onClick={() => run(id, () => (id === "steam" ? api.refreshHistory() : api.signIn(id)))}>{tr("Sign in", "Entrar")}</Button>)}
        </Row>
      ))}
    </Group>
  );
}

/** The keys of the person's own project in Google Cloud, with which the app publishes on YouTube. */
function YoutubeKeys() {
  const [ready, setReady] = useState<boolean | null>(null);
  const [id, setId] = useState("");
  const [secret, setSecret] = useState("");
  const [busy, setBusy] = useState(false);
  const notify = useNotify(), attempt = useTry();
  useEffect(() => { attempt(() => api.youtube().then((y) => setReady(y.ready))); }, []);
  const save = (newId: string, newSecret: string) => attempt(async () => {
    setBusy(true);
    try {
      await api.youtubeKeys(newId, newSecret);
      setReady(!!newId);
      setId("");
      setSecret("");
      notify(newId ? tr("Keys saved. In a video, click Post > YouTube.", "Chaves salvas. Em um vídeo, clique em Postar > YouTube.") : tr("Keys removed.", "Chaves removidas."));
    } finally { setBusy(false); }
  });
  return (
    <Group title={tr("Publish on YouTube", "Publicar no YouTube")} note={ready ? undefined : tr(
      "They come from console.cloud.google.com: turn on the YouTube Data API v3 and create an OAuth client of the type Desktop app. They stay only on this PC, encrypted by Windows.",
      "Elas vêm de console.cloud.google.com: ative a YouTube Data API v3 e crie um cliente OAuth do tipo App para computador. Ficam só neste PC, cifradas pelo Windows.")}>
      {ready && <Row label={tr("Keys of Google Cloud", "Chaves do Google Cloud")} hint={tr("Saved on this PC", "Salvas neste PC")}><Button disabled={busy} onClick={() => save("", "")}>{tr("Remove", "Remover")}</Button></Row>}
      {ready === false && (
        <form onSubmit={(e) => { e.preventDefault(); void save(id, secret); }}>
          <label className="row"><span className="row-text">Client ID</span><input value={id} onChange={(e) => setId(e.target.value)} placeholder="….apps.googleusercontent.com" autoComplete="off" spellCheck={false} /></label>
          <label className="row"><span className="row-text">Client Secret</span><input type="password" value={secret} onChange={(e) => setSecret(e.target.value)} autoComplete="off" /></label>
          <div className="row"><small className="row-text" role="status">{busy ? tr("Asking Google…", "Conferindo com o Google…") : ""}</small><Button type="submit" look="primary" disabled={busy || !id.trim() || !secret.trim()}>{tr("Save", "Salvar")}</Button></div>
        </form>
      )}
    </Group>
  );
}

const mb = (n: number) => `${Math.round(n / 1e6)} MB`;

/** What the app needs from this PC, and a button for all that is missing. */
function ToolsGroup() {
  const [tools, setTools] = useState<Tool[] | null>(null);
  const [now, setNow] = useState<[string, number, number] | null>(null); // the one being installed: id, bytes, total
  const [busy, setBusy] = useState(false);
  const attempt = useTry();
  const look = () => api.tools().then(setTools);
  useEffect(() => {
    attempt(look);
    const on = listen<[string, number, number]>("tool", ({ payload }) => { setNow(payload[2] ? payload : null); if (!payload[2]) void look(); });
    return () => void on.then((off) => off());
  }, []);
  const install = (ids: string[]) => attempt(async () => {
    setBusy(true);
    try { await api.installTools(ids); } finally { setBusy(false); setNow(null); await look(); }
  });
  const missing = tools?.filter((t) => !t.path) ?? [], ours = missing.filter((t) => !t.bundled);
  return (
    <Group title={tr("Dependencies", "Dependências")} note={tr("The app downloads each program from its official page on GitHub and checks the file before installing. They stay only in the app's folder.", "O app baixa cada programa da página oficial dele no GitHub e confere o arquivo antes de instalar. Eles ficam só na pasta do app.")}>
      <Row label={!tools ? tr("Checking this PC…", "Verificando este PC…") : missing.length ? tr(`${missing.length === 1 ? "1 program is missing" : `${missing.length} programs are missing`}`, `${missing.length === 1 ? "Falta 1 programa" : `Faltam ${missing.length} programas`}`) : tr("Everything is installed", "Tudo instalado")}
        hint={!tools ? undefined : missing.length ? missing.map((t) => t.name).join(", ") : tr("If YouTube downloads stop working, update yt-dlp", "Se os downloads do YouTube pararem de funcionar, atualize o yt-dlp")}>
        {tools && <Button look={ours.length ? "primary" : undefined} disabled={busy} onClick={() => install(ours.length ? ours.map((t) => t.id) : ["ytdlp"])}>{busy ? tr("Downloading…", "Baixando…") : ours.length ? tr("Install all", "Instalar tudo") : tr("Update", "Atualizar")}</Button>}
      </Row>
      {tools?.map((t) => (
        <Row key={t.id} label={t.name} hint={now?.[0] === t.id ? tr(`Downloading ${mb(now[1])} of ${mb(now[2])}`, `Baixando ${mb(now[1])} de ${mb(now[2])}`) : t.path || !t.bundled ? t.why : tr("Comes with the app. Reinstall the app to get it back", "Vem com o app. Reinstale o app para ter de volta")}>
          {t.path ? <span className="has" title={t.path}><CircleCheck size={17} aria-hidden />{tr("Installed", "Instalado")}</span> : <span className="has not"><CircleAlert size={17} aria-hidden />{tr("Missing", "Falta")}</span>}
        </Row>
      ))}
    </Group>
  );
}

type Props = { settings: Settings; change: (s: Partial<Settings>) => void };

type FolderMove =
  | { step: "confirm"; to: Partial<Settings>; count: number }
  | { step: "moving"; progress: MoveProgress }
  | { step: "done"; result: MoveResult }
  | { step: "error"; error: string };

function MoveDialog({ state, start, close }: { state: FolderMove; start: () => void; close: () => void }) {
  const busy = state.step === "moving";
  const result = state.step === "done" ? state.result : null;
  const partial = result && (result.problem || result.stayed > 0);
  const title = state.step === "confirm"
    ? state.count === 1 ? tr("Move 1 file to the new folder?", "Mover 1 arquivo para a nova pasta?") : tr(`Move ${state.count} files to the new folder?`, `Mover ${state.count} arquivos para a nova pasta?`)
    : busy ? tr("Moving files…", "Movendo arquivos…")
    : state.step === "error" ? tr("Could not finish the move", "Não foi possível concluir a transferência")
    : partial ? tr("Check the transfer", "Confira a transferência") : tr("Transfer complete", "Transferência concluída");
  const percent = busy ? state.progress.percent : result && !partial ? 100 : null;
  const Icon = state.step === "error" || partial ? CircleAlert : result ? CircleCheck : FolderOpen;
  return <AlertDialog.Root open onOpenChange={open => { if (!open && !busy) close(); }}>
    <AlertDialog.Portal>
      <AlertDialog.Overlay className="scrim" />
      <AlertDialog.Content className="alert folder-move" onEscapeKeyDown={e => { if (busy) e.preventDefault(); }}>
        <Icon size={32} aria-hidden />
        <AlertDialog.Title aria-live="polite">{title}</AlertDialog.Title>
        <AlertDialog.Description asChild>
          <div className="move-summary">
            {state.step === "confirm" && tr("The app will move its files to the new folder and save new files there.", "O app vai mover os arquivos para a nova pasta e salvar os próximos arquivos lá.")}
            {busy && <span className="move-file" dir="auto" title={state.progress.file}>{state.progress.file || tr("Preparing…", "Preparando…")}</span>}
            {state.step === "error" && state.error}
            {partial && <>{tr(`Moved ${result.moved}. Left in the old folder: ${result.stayed}.`, `Movidos: ${result.moved}. Na pasta antiga: ${result.stayed}.`)}
              {result.problem && <p>{result.problem}</p>}</>}
            {percent !== null && <>
              <div className="move-count">
                {busy ? tr(`${state.progress.moved} of ${state.progress.total} files moved`, `${state.progress.moved} de ${state.progress.total} arquivos movidos`)
                  : result?.moved === 1 ? tr("1 file moved", "1 arquivo movido") : tr(`${result?.moved} files moved`, `${result?.moved} arquivos movidos`)}
                <strong>{percent}%</strong>
              </div>
              <div className="bar" role="progressbar" aria-label={tr("File transfer", "Transferência de arquivos")} aria-valuenow={percent}>
                <span style={{ width: `${percent}%` }} />
              </div>
            </>}
          </div>
        </AlertDialog.Description>
        {!busy && <div className="alert-actions">
          {state.step === "confirm" && <Button look="primary" onClick={start}>{tr("Change and move", "Trocar e mover")}</Button>}
          <AlertDialog.Cancel asChild><Button>{state.step === "confirm" ? tr("Cancel", "Cancelar") : tr("Close", "Fechar")}</Button></AlertDialog.Cancel>
        </div>}
      </AlertDialog.Content>
    </AlertDialog.Portal>
  </AlertDialog.Root>;
}

export function useFolders({ settings: s, change }: Props) {
  const attempt = useTry();
  const [state, setState] = useState<FolderMove | null>(null);
  const setFolder = (to: Partial<Settings>) => attempt(async () => {
    const count = await api.filesToMove({ ...s, ...to });
    if (!count) return change(to);
    setState({ step: "confirm", to, count });
  });
  const move = async () => {
    if (state?.step !== "confirm") return;
    const { to, count } = state;
    setState({ step: "moving", progress: { moved: 0, total: count, percent: 0, file: "" } });
    try {
      const result = await api.changeFolders({ ...s, ...to }, progress =>
        setState(current => current?.step === "moving" ? { step: "moving", progress } : current));
      change({ ...to, music: result.music });
      setState({ step: "done", result });
    } catch (e) {
      setState({ step: "error", error: String(e) });
    }
  };
  return { setFolder, ask: state && <MoveDialog state={state} start={move} close={() => setState(null)} /> };
}

/** Settings of the Clips tab. */
export function ClipSettings({ settings, change }: Props) {
  const { clips: c, stretched, tray } = settings;
  const { setFolder, ask } = useFolders({ settings, change });
  const set = (p: Partial<ClipOptions>) => change({ clips: { ...c, ...p } });
  const attempt = useTry();
  const minute = Math.round((c.mbps * 60) / 8 / 10) * 10;
  return <>
    <Group note={tr(`Each minute of clip takes about ${minute} MB.${stretched ? " The picture is stretched to 16:9, as you play." : ""}`, `Cada minuto de clipe ocupa uns ${minute} MB.${stretched ? " A imagem sai esticada para 16:9, como você joga." : ""}`)}>
      <SwitchRow label={tr("Clipping on", "Clipping ativado")} hint={tray ? tr("Uses the graphics card. When you close the window, the app goes on recording by the clock", "Usa a placa de vídeo. Ao fechar a janela, o app continua gravando perto do relógio") : tr("Uses the graphics card. Records only while the app is open", "Usa a placa de vídeo. Só grava com o app aberto")} on={c.on} set={(on) => set({ on })} />
      <Row label={tr("Automatic clips", "Clipes automáticos")} hint={tr("How many kills in the same round make a clip", "Quantas kills no mesmo round viram clipe")}>
        <div className="toggles" role="group" aria-label={tr("Automatic clips", "Clipes automáticos")}>
          {AUTO.map(([k, text]) => (
            <button key={k} type="button" aria-pressed={c.auto.includes(k)} onClick={() => set({ auto: c.auto.includes(k) ? c.auto.filter((a) => a !== k) : [...c.auto, k] })}>{text}</button>
          ))}
        </div>
      </Row>
      <Row label={tr("Before each kill", "Antes de cada kill")}><Stepper label={tr("Before each kill", "Antes de cada kill")} value={c.before} set={(before) => set({ before })} min={2} max={20} unit=" s" /></Row>
      <Row label={tr("After each kill", "Depois de cada kill")}><Stepper label={tr("After each kill", "Depois de cada kill")} value={c.after} set={(after) => set({ after })} min={1} max={5} unit=" s" /></Row>
      <Row label={tr("Shortcut", "Atalho")} hint={tr("Saves the play that just happened", "Salva a jogada que acabou de acontecer")}><ShortcutButton value={c.key} set={(key) => set({ key })} /></Row>
      <Row label={tr("Sound when a clip is recorded", "Som ao gravar um clipe")} hint={tr("Plays on the shortcut and when a play becomes a clip. It is not in the video", "Toca no atalho e quando uma jogada vira clipe. Não entra no vídeo")}>
        <Button look="plain" aria-label={tr("Hear the sound", "Ouvir o som")} icon={<Volume2 size={16} />} onClick={() => attempt(() => api.playChime(c.chime))} />
        <Select label={tr("Sound when a clip is recorded", "Som ao gravar um clipe")} value={CHIMES.some(([name]) => name === c.chime) ? c.chime : CHIMES[0][0]} options={CHIMES} set={(chime) => { set({ chime }); attempt(() => api.playChime(chime)); }} />
      </Row>
      <Row label={tr("Length of the shortcut's clip", "Duração do clipe do atalho")}><Stepper label={tr("Length of the shortcut's clip", "Duração do clipe do atalho")} value={c.length} set={(length) => set({ length })} min={10} max={120} step={5} unit=" s" /></Row>
      <Row label={tr("Resolution", "Resolução")}>
        <Segmented label={tr("Resolution", "Resolução")} value={`${c.height}`} set={(v) => set({ height: Number(v) })} options={[["720", "720p"], ["1080", "1080p"], ["1440", "1440p"]]} />
      </Row>
      <Row label={tr("Frames per second", "Quadros por segundo")}>
        <Segmented label={tr("Frames per second of the clips", "Quadros por segundo dos clipes")} value={`${c.fps}`} set={(v) => set({ fps: Number(v) })} options={[["30", "30"], ["60", "60"], ["120", "120"]]} />
      </Row>
      <Row label={tr("Quality", "Qualidade")} hint={tr("Higher quality, larger file", "Mais alta, arquivo maior")}><Stepper label={tr("Quality of the clips", "Qualidade dos clipes")} value={c.mbps} set={(mbps) => set({ mbps })} min={5} max={80} step={5} unit=" Mbps" /></Row>
      <Row label={tr("Sound", "Som")}><Select label={tr("Sound of the clips", "Som dos clipes")} value={c.sound} set={(v) => set({ sound: v as ClipOptions["sound"] })} options={[["game", tr("Game only", "Só o jogo")], ["all", tr("Everything, with Discord and music", "Tudo, com Discord e música")], ["none", tr("No sound", "Sem som")]]} /></Row>
      <Row label={tr("Save the clips", "Salvar os clipes")} hint={tr("At the end of the match, nothing is written while you play", "No fim da partida, nada é escrito enquanto você joga")}>
        <Select label={tr("When to save the clips", "Quando salvar os clipes")} value={c.at_end ? "end" : "now"} set={(v) => set({ at_end: v === "end" })} options={[["end", tr("At the end of the match", "No fim da partida")], ["now", tr("Right away", "Na hora")]]} />
      </Row>
      <Row label={tr("Keep until saved", "Guardar até salvar")} hint={tr("Memory is faster and does not wear the SSD", "A memória é mais rápida e não gasta o SSD")}>
        <Segmented label={tr("Where to keep until saved", "Onde guardar até salvar")} value={c.disk ? "disk" : "ram"} set={(v) => set({ disk: v === "disk" })} options={[["ram", tr("Memory", "Memória")], ["disk", "SSD"]]} />
      </Row>
      <PathRow label={tr("Clips folder", "Pasta dos clipes")} value={c.dir} set={(dir) => setFolder({ clips: { ...c, dir } })} empty={tr("Clips, inside the videos folder", "Clips, dentro da pasta de vídeos")} clear={tr("Use the default", "Usar a padrão")} />
    </Group>
    {ask}
  </>;
}

/** Settings of the videos the app makes, for the tabs of the matches and of the videos. */
export function EffectsAndEditing({ settings: s, change, clutches }: Props & { clutches?: { round: number; against: number }[] }) {
  return <>
    {s.mode !== "match" && <ClutchTitle value={s.clutch_style} set={(clutch_style) => change({ clutch_style })} clutches={clutches} />}
    <Group title={tr("Effects", "Efeitos")} note={tr("Motion blur, background, sky and rain are recorded in CS2: changing them records the clips again. Color and snow are not.", "Desfoques, céu e chuva são gravados no CS2: ao mudar, os clipes são gravados de novo. Cor e neve, não.")}>
      <SwitchRow label={tr("Motion blur", "Desfoque de movimento")} hint={tr("Smoother turns, but the recording takes longer. Off while it rains", "Giros mais suaves, mas a gravação demora mais. Desligado quando chove")} on={s.blur} set={(blur) => change({ blur })} />
      <SwitchRow label={tr("Blurred background", "Fundo desfocado")} hint={tr("What is far goes out of focus, distant enemies too", "O que está longe perde o foco, inclusive inimigos distantes")} on={s.focus} set={(focus) => change({ focus })} />
      <Row label={tr("Color filter", "Filtro de cor")}><Select label={tr("Color filter", "Filtro de cor")} value={s.filter || "none"} options={FILTERS} preview={id => <Look filter={id} />} set={(v) => change({ filter: v === "none" ? "" : v })} /></Row>
      <Row label={tr("Sky", "Céu")}><Select label={tr("Sky", "Céu")} value={s.sky || "none"} options={SKIES} preview={id => <Look sky={id} />} set={(v) => change({ sky: v === "none" ? "" : v })} /></Row>
      <Row label={tr("Weather", "Clima")} hint={tr("The rain is the one of CS2 and stops at the roofs. The snow falls in front of the camera, indoors too", "A chuva é a do próprio CS2 e para nos telhados. A neve cai na frente da câmera, também em lugares fechados")}>
        <Select label={tr("Weather", "Clima")} value={s.weather || "none"} set={v => change({ weather: v === "none" ? "" : v })} preview={id => <Look weather={id} />} options={[["none", tr("None", "Nenhum")], ["rain", tr("Rain", "Chuva")], ["snow", tr("Snow", "Neve")]]} />
      </Row>
    </Group>
    <Group title={tr("Editing", "Edição")}>
      <SwitchRow label={tr("Fixed kill feed", "Kill feed fixo")} hint={tr("Your kills stay on the screen until the round is over, even when it has cuts", "Suas kills ficam na tela até o fim do round, mesmo quando ele tem cortes")} on={s.feed} set={(feed) => change({ feed })} />
      <SwitchRow label={tr("Camera shake", "Tremor de câmera")} hint={tr("On kills with the AWP, the Deagle and grenades", "Nas kills de AWP, Deagle e granada")} on={s.shake} set={(shake) => change({ shake })} />
      <SwitchRow label={tr("Cinema bars", "Faixas pretas de cinema")} hint={tr("Above and below, while a camera flies to your eyes. Not in the Shorts", "Em cima e embaixo, enquanto uma câmera voa até os seus olhos. Não nos Shorts")} on={s.bars} set={(bars) => change({ bars })} />
      <SwitchRow label={tr("Transitions between rounds", "Transições entre rounds")} hint={tr("Chosen for each change of round, by its scenes and the beat. Off, every change is a straight cut", "Escolhidas a cada troca de round, conforme as cenas e a batida. Desligado, toda troca é um corte seco")} on={s.crossfade > 0} set={(on) => change({ crossfade: on ? 0.3 : 0 })} />
      <SwitchRow label={tr("Even out the volume", "Equilibrar o volume")} hint={tr("Brings the sound to the level YouTube uses", "Deixa o som no nível que o YouTube usa")} on={s.normalize_audio} set={(normalize_audio) => change({ normalize_audio })} />
    </Group>
  </>;
}

export function VideoSettings({ settings: s, change }: Props) {
  const size = `${s.width}x${s.height}`;
  const { setFolder, ask } = useFolders({ settings: s, change });
  return <>
    <Group title={tr("Picture", "Imagem")}>
      <SwitchRow label={tr("4:3 stretched", "4:3 esticado")} hint={tr("Records in 4:3, as tall as the video, and stretches it to the whole screen", "Grava em 4:3, com a altura do vídeo, e estica para a tela toda")} on={s.stretched} set={(stretched) => change({ stretched })} />
      <Row label={tr("Video size", "Tamanho do vídeo")}>
        <Select label={tr("Video size", "Tamanho do vídeo")} value={size} options={keep(SIZES, size)} set={(v) => { const [width, height] = v.split("x").map(Number); change({ width, height }); }} />
      </Row>
      <Row label={tr("Frames per second", "Quadros por segundo")}>
        <Segmented label={tr("Frames per second", "Quadros por segundo")} value={`${s.fps}`} set={(v) => change({ fps: Number(v) })} options={keep([["30", "30"], ["60", "60"], ["120", "120"]], `${s.fps}`)} />
      </Row>
      <Row label={tr("Saturation", "Saturação")} hint={tr("100% keeps the colors of the game", "100% mantém as cores do jogo")}>
        <Slider label={tr("Saturation", "Saturação")} value={s.saturation} set={(saturation) => change({ saturation })} min={1} max={2} step={0.05} format={(v) => `${Math.round(v * 100)}%`} />
      </Row>
    </Group>
    <Group title={tr("Recording", "Gravação")}>
      <Row label={tr("Method", "Método")}>
        <Select label={tr("Recording method", "Método de gravação")} value={s.recorder} set={(v) => change({ recorder: v as Settings["recorder"] })} options={[["hlae", tr("In the background", "Em segundo plano")], ["script", tr("Script for OBS", "Roteiro para o OBS")]]} />
      </Row>
      <Row label={tr("Encoder", "Codificador")}><Select label={tr("Encoder", "Codificador")} value={s.encoder} set={(encoder) => change({ encoder })} options={keep(ENCODERS, s.encoder)} /></Row>
      <Row label={tr("Quality", "Qualidade")} hint={tr("Bitrate of the final video", "Taxa de bits do vídeo final")}>
        <Stepper label={tr("Bitrate", "Taxa de bits")} value={parseFloat(s.bitrate) || 20} set={(v) => change({ bitrate: `${v}M` })} min={5} max={100} step={5} unit=" Mbps" />
      </Row>
    </Group>
    <Group title={tr("Folder", "Pasta")}>
      <PathRow label={tr("Videos", "Vídeos")} value={s.output_dir} set={(output_dir) => setFolder({ output_dir })} empty="" />
      <PathRow label={tr("Downloaded songs", "Músicas baixadas")} value={s.download_dir} set={(download_dir) => setFolder({ download_dir })} empty="" />
    </Group>
    {ask}
  </>;
}

export function SettingsPage({ settings: s, change, recording, lookForUpdate }: { settings: Settings; change: (s: Partial<Settings>) => void; recording: boolean; lookForUpdate: () => Promise<boolean> }) {
  const attempt = useTry();
  const notify = useNotify();
  const [version, setVersion] = useState("");
  const [looking, setLooking] = useState(false);
  useEffect(() => { void getVersion().then(setVersion); }, []);
  return (
    <div className="page settings-page">
      <header className="page-head"><h1>{tr("Settings", "Ajustes")}</h1></header>
      <p className="note">{tr("What belongs to one tab is in the Settings button at its top: matches, videos, clips, Replay, Record and music.", "O que é de uma aba só fica no botão Ajustes no topo dela: partidas, vídeos, clipes, Replay, Gravar e músicas.")}</p>
      <Group title={tr("Appearance", "Aparência")}>
        <Row label={tr("Theme", "Tema")} hint={s.theme === "auto" ? tr("Follows the Windows theme", "Segue o tema do Windows") : undefined}>
          <Segmented label={tr("Theme", "Tema")} value={s.theme} set={(theme) => change({ theme })} options={[["auto", tr("Automatic", "Automático")], ["light", tr("Light", "Claro")], ["dark", tr("Dark", "Escuro")]]} />
        </Row>
        <Row label={tr("Color", "Cor")} hint={ACCENTS[s.accent]?.[0]}>
          <div className="swatches" role="radiogroup" aria-label={tr("Color of the app", "Cor do app")}>
            {Object.entries(ACCENTS).map(([key, [name, sample]]) => <button key={key} type="button" role="radio" aria-checked={key === s.accent} aria-label={name} title={name} style={{ background: sample }} onClick={() => change({ accent: key })} />)}
          </div>
        </Row>
        <Row label="Zoom" hint={tr("Makes everything in the app larger or smaller. Also with Ctrl +, Ctrl − and Ctrl 0", "Aumenta ou diminui tudo no app. Também com Ctrl +, Ctrl − e Ctrl 0")}>
          <Select label={tr("Zoom of the app", "Zoom do app")} value={`${s.zoom}`} set={(v) => change({ zoom: Number(v) })} options={ZOOMS.map((z) => [`${z}`, `${z}%`])} />
        </Row>
        <SwitchRow label="Liquid Glass" hint={tr("Glass finish on buttons, menus and panels", "Efeito de vidro nos botões, menus e painéis")} on={s.glass} set={(glass) => change({ glass })} />
        <SwitchRow label={tr("Glass background", "Fundo de vidro")} hint={tr("See the desktop and windows behind the app", "Mostra a área de trabalho e as janelas atrás do app")} on={s.glass_background} set={(glass_background) => change({ glass_background })} />
        <SwitchRow label={tr("Fewer animations", "Menos animações")} hint={tr("Takes less of the processor and of the graphics card", "Usa menos o processador e a placa de vídeo")} on={s.less_motion} set={(less_motion) => change({ less_motion })} />
      </Group>
      <Group title={tr("Application", "Aplicativo")}>
        <Row label={tr("Language", "Idioma")} hint={s.language === "auto" ? tr("Follows the Windows language", "Segue o idioma do Windows") : undefined}>
          <Segmented label={tr("Language", "Idioma")} value={s.language} set={(language) => attempt(async () => {
            if (recording) return notify(tr("Wait for the current recording to finish.", "Espere a gravação atual terminar."));
            await api.saveSettings({ ...s, language });
            location.reload();
          })} options={[["auto", tr("Automatic", "Automático")], ["en", "English"], ["pt", "Português"]]} />
        </Row>
        <Row label={tr("When closing the window", "Ao fechar a janela")} hint={s.tray ? tr("The app goes on running by the Windows clock. To end it, right-click the icon and choose Quit", "O app continua funcionando perto do relógio do Windows. Para encerrar, clique com o botão direito no ícone e escolha Sair") : tr("The app ends. The clips and the Discord status stop with it", "O app encerra. Os clipes e o status do Discord param junto")}>
          <Segmented label={tr("When closing the window", "Ao fechar a janela")} value={s.tray ? "tray" : "quit"} set={(v) => change({ tray: v === "tray" })} options={[["tray", tr("Go to the tray", "Ir para a bandeja")], ["quit", tr("Quit", "Fechar de vez")]]} />
        </Row>
        <Row label={tr(`Version ${version}`, `Versão ${version}`)} hint={tr("The app checks when it opens and only updates if you want it to", "O app procura ao abrir e só atualiza se você quiser")}>
          <Button disabled={looking} onClick={() => attempt(async () => {
            setLooking(true);
            try {
              if (!await lookForUpdate()) notify(tr(`You already have the latest version, ${version}.`, `Você já está na versão mais recente, a ${version}.`));
            } finally { setLooking(false); }
          })}>{looking ? tr("Checking…", "Procurando…") : tr("Check for updates", "Procurar atualização")}</Button>
        </Row>
      </Group>
      <AccountsGroup />
      <YoutubeKeys />
      <ToolsGroup />
      <Group title="Discord">
        <SwitchRow label={tr("Show the match in my status", "Mostrar a partida no meu status")} hint={tr("Menu, lobby, mode, map, score and kills, live. To show the lobby and tell Premier from Competitive, make your game details public in Steam's privacy settings", "Menu, lobby, modo, mapa, placar e kills, ao vivo. Para mostrar o lobby e separar Premier de Competitivo, deixe os detalhes de jogo públicos na privacidade da Steam")} on={s.clips.discord} set={(discord) => change({ clips: { ...s.clips, discord } })} />
      </Group>
      <Group title={tr("Programs", "Programas")} note={tr("On automatic, the app finds each program by itself.", "No automático, o app encontra cada programa sozinho.")}>
        <PathRow label="CS2" value={s.cs2_dir} set={(cs2_dir) => change({ cs2_dir })} empty={tr("Automatic", "Automático")} />
        <PathRow label="HLAE" value={s.hlae_dir} set={(hlae_dir) => change({ hlae_dir })} empty={tr("Automatic", "Automático")} />
        <PathRow label="FFmpeg" value={s.ffmpeg} set={(ffmpeg) => change({ ffmpeg })} empty={tr("Automatic", "Automático")} file={{ name: tr("Program", "Programa"), extensions: ["exe"] }} />
      </Group>
    </div>
  );
}

// What the PC is doing now, and the buttons that make it lighter before a match. The engine does the work (optimize.rs).
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { CircleCheck, ExternalLink, LoaderCircle } from "lucide-react";
import { motion } from "motion/react";
import { type CSSProperties, type ReactNode, useEffect, useState } from "react";
import { api, watchShown, type Fps, type Load, type OptimizeOptions, type Settings, type WindowsStatus } from "./api";
import { Num, Ring, Spark } from "./charts";
import { Button, Confirm, Group, Row, spring, SwitchRow, useNotify, useTry } from "./ui";
import { locale, tr } from "./i18n";

const SECONDS = 60;
// In-game, render the actual reading once. Tweening every sample keeps the
// transparent, monitor-sized WebView compositing between sensor updates.
const LIVE_TRANSITION = getCurrentWebview().label === "overlay" ? 0 : 0.28;
/** Counted as Windows counts it: 1 GB is 1024 MB. */
function size(bytes: number) {
  const [n, unit] = bytes >= 2 ** 30 ? [bytes / 2 ** 30, "GB"] : bytes >= 2 ** 20 ? [bytes / 2 ** 20, "MB"] : [bytes / 2 ** 10, "KB"];
  return `${n.toLocaleString(locale, { maximumFractionDigits: unit === "GB" ? 1 : 0 })} ${unit}`;
}
const percent = (n: number) => `${Math.round(n)}%`;
const clock = (n: number) => `${n.toLocaleString(locale, { minimumFractionDigits: 1, maximumFractionDigits: 1 })} GHz`;
const degrees = (n: number) => `${Math.round(n)} °C`;
const files = (n: number) => (n === 1 ? tr("1 item", "1 item") : tr(`${n.toLocaleString(locale)} items`, `${n.toLocaleString(locale)} itens`));

const HEAT = ["var(--cool)", "var(--mild)", "var(--warm)", "var(--hot)"];
/** Green up to `calm`, then yellow and orange, red from `hot` on. */
function heat(value: number, calm: number, hot: number) {
  const k = Math.min(1, Math.max(0, (value - calm) / (hot - calm))) * (HEAT.length - 1), i = Math.min(HEAT.length - 2, Math.floor(k));
  return `color-mix(in oklch, ${HEAT[i]}, ${HEAT[i + 1]} ${Math.round((k - i) * 100)}%)`;
}

/** One live number. `value`: from 0 to 100, null when this PC does not tell it. */
function Live({ title, ready, value, values, format, calm, hot, detail, peak, missing, badge }: {
  title: string; ready: boolean; value: number | null; values: (number | null)[]; format: (n: number) => string; calm: number; hot: number;
  detail?: string | null; peak?: string | null; missing?: string; badge?: ReactNode;
}) {
  const none = tr("Unavailable", "Indisponível");
  return (
    <section className="tile load" style={{ "--chart": value === null ? "var(--mute)" : heat(value, calm, hot) } as CSSProperties}>
      <h2>{title}{badge}</h2>
      <Ring duration={LIVE_TRANSITION} label={`${title}: ${value !== null ? [format(value), detail].filter(Boolean).join(", ") : ready ? none : tr("reading", "lendo")}`} parts={value === null ? [] : [{ share: Math.min(1, value / 100), color: "var(--chart)" }]}>
        {value !== null ? <strong>{LIVE_TRANSITION ? <Num duration={LIVE_TRANSITION} value={Math.round(value)} format={format} /> : format(value)}</strong> : ready ? <small>{none}</small> : <small>–</small>}
        {detail && <small>{detail}</small>}
      </Ring>
      <p>{value === null ? ready && missing : peak && <>{tr("Peak of the last match", "Pico da última partida")}<b>{peak}</b></>}</p>
      <Spark values={values.filter((v) => v !== null)} range={[0, 100]} room={SECONDS} />
    </section>
  );
}

const VIDEO: Record<NonNullable<Fps["video"]>[number][0], [string, string[]]> = {
  vsync: ["V-Sync", []],
  msaa: ["MSAA", ["", "", "2x", "", "4x", "", "", "", "8x"]],
  shadows: [tr("Shadows", "Sombras"), ["", tr("medium", "médias"), tr("high", "altas"), tr("very high", "muito altas")]],
  particles: [tr("Particles", "Partículas"), ["", tr("medium", "médias"), tr("high", "altas"), tr("very high", "muito altas")]],
  textures: [tr("Textures", "Texturas"), ["", tr("medium", "médias"), tr("high", "altas")]],
};

/** What the player asks for. */
export function Optimize({ settings, change }: { settings: Settings; change: (s: Partial<Settings>) => void }) {
  const o = settings.optimize;
  const set = (p: Partial<OptimizeOptions>) => change({ optimize: { ...o, ...p } });
  const [past, setPast] = useState<Load[]>([]);
  const [busy, setBusy] = useState("");
  const [ram, setRam] = useState<{ before: number; freed: number } | null>(null);
  const [temp, setTemp] = useState<{ freed: number; skipped: number } | null>(null);
  const [bin, setBin] = useState<{ bytes: number; count: number } | null>(null);
  const [emptying, setEmptying] = useState(false);
  const [cpu, setCpu] = useState(false);
  const [windows, setWindows] = useState<WindowsStatus | null>(null);
  const [fps, setFps] = useState<Fps | null>(null);
  const attempt = useTry(), notify = useNotify();

  useEffect(() => {
    // A minimized dashboard still collects the last minute without rendering it.
    let history: Load[] = [];
    let shown = false;
    const stop = watchShown((visible) => {
      shown = visible;
      if (shown) setPast(history);
    });
    const on = getCurrentWebview().listen<Load>("load", ({ payload }) => {
      history = [...history, payload].slice(-SECONDS);
      if (shown) setPast(history);
    });
    let closed = false;
    attempt(async () => {
      await on;
      if (!closed) await api.watchLoad(true);
    });
    return () => {
      closed = true;
      stop();
      void on.then((off) => off(), () => {});
      attempt(() => api.watchLoad(false));
    };
  }, []);

  const lookBin = () => api.binSize().then(setBin);
  const lookWindows = () => api.windowsStatus().then(setWindows), taken = windows?.overclock === "taken";
  useEffect(() => {
    // Again when the person comes back, maybe from the page of Windows that this one opened.
    const look = () => { attempt(lookBin); attempt(lookWindows); attempt(() => api.fpsFacts().then(setFps)); };
    look();
    addEventListener("focus", look);
    return () => removeEventListener("focus", look);
  }, []);

  const run = (id: string, what: () => Promise<unknown>) => attempt(async () => {
    setBusy(id);
    try { await what(); } finally { setBusy(""); }
  });
  /** A button that says what it is doing while it does it. */
  const act = (id: string, text: string, doing: string, label: string, onClick: () => void, off = false) => (
    <Button aria-label={busy === id ? undefined : label} aria-busy={busy === id} disabled={!!busy || off} onClick={onClick} icon={busy === id && <LoaderCircle size={15} className="spin" aria-hidden />}>{busy === id ? doing : text}</Button>
  );
  const cleaning = tr("Cleaning…", "Limpando…"), nothing = tr("There was nothing to free.", "Não havia nada para liberar.");

  const cleanRam = () => run("ram", async () => {
    const before = past.at(-1)?.ram_used ?? 0;
    const { freed } = await api.cleanRam();
    setRam({ before, freed });
    notify(freed ? tr(`${size(freed)} of memory freed.`, `${size(freed)} de memória liberados.`) : nothing);
  });
  const cleanTemp = () => run("temp", async () => {
    const done = await api.cleanTemp();
    setTemp(done);
    notify(done.freed ? tr(`${size(done.freed)} of temporary files deleted.`, `${size(done.freed)} de arquivos temporários apagados.`) : nothing);
  });
  const emptyBin = () => run("bin", async () => {
    const before = bin?.bytes ?? 0;
    try { await api.emptyBin(); } finally { await lookBin(); }
    notify(tr(`Recycle Bin emptied: ${size(before)} freed.`, `Lixeira esvaziada: ${size(before)} liberados.`));
  });
  const now = past.at(-1), ready = !!now, peak = now?.peak;
  const share = (l: Load) => (100 * l.ram_used) / (l.ram_total || 1);
  const vram = (l: Load) => (l.vram_used != null && l.vram_total ? (100 * l.vram_used) / l.vram_total : null);
  const known = (n: number | null | undefined, format: (n: number) => string) => (n == null ? null : format(n));

  /** Whose turn the fps waits for: under 85%, the graphics card is the one waiting. Known after 2 minutes of a match. */
  const waiting = peak?.gpu != null && peak.seconds > 120 ? peak.gpu_mean < 85 ? "cpu" : "gpu" : null;
  const windowsRow = (label: string, hint: string, on: boolean | null | undefined, page: "game_mode" | "graphics" | "power") => (
    <Row label={label} hint={hint}>
      {windows && <span className="has">{on && <CircleCheck size={17} aria-hidden />}{on == null ? tr("Not reported", "Não informado") : on ? tr("On", "Ligado") : tr("Off", "Desligado")}</span>}
      <Button icon={<ExternalLink size={14} aria-hidden />} aria-label={tr(`Open ${label} in Windows`, `Abrir ${label} no Windows`)} onClick={() => attempt(() => api.openWindowsPage(page))}>{tr("Open", "Abrir")}</Button>
    </Row>
  );

  return (
    <div className="page optimization">
      <header className="page-head"><h1>{tr("Optimization", "Otimização")}</h1></header>

      <div className="loads">
        <Live title="CPU" ready={ready} value={now?.cpu ?? null} values={past.map((l) => l.cpu)} format={percent} calm={40} hot={95} detail={known(now?.ghz, clock)} peak={known(peak?.cpu, percent)} />
        <Live title="GPU" ready={ready} value={now?.gpu ?? null} values={past.map((l) => l.gpu)} format={percent} calm={40} hot={95} peak={known(peak?.gpu, percent)}
          missing={tr("The graphics driver does not report it", "O driver de vídeo não informa")} />
        <Live title="RAM" ready={ready} value={now ? share(now) : null} values={past.map(share)} format={percent} calm={50} hot={95} detail={now && size(now.ram_used)} peak={known(peak?.ram_used, size)}
          badge={!!ram?.freed && <motion.span key={ram.before} className="badge" initial={{ opacity: 0, scale: 0.8 }} animate={{ opacity: 1, scale: 1 }} transition={spring}>−{size(ram.freed)}</motion.span>} />
        <Live title="VRAM" ready={ready} value={now ? vram(now) : null} values={past.map(vram)} format={percent} calm={50} hot={95} detail={known(now?.vram_used, size)} peak={known(peak?.vram_used, size)}
          missing={tr("Windows does not report it", "O Windows não informa")} />
        <Live title={tr("GPU temperature", "Temperatura da GPU")} ready={ready} value={now?.gpu_temp ?? null} values={past.map((l) => l.gpu_temp)} format={degrees} calm={45} hot={90} peak={known(peak?.gpu_temp, degrees)}
          missing={tr("The graphics driver does not report it", "O driver de vídeo não informa")} />
      </div>

      <div className="group-pair">
        <div>
          <Group title={tr("Clean now", "Limpar agora")}>
            <Row label={tr("Clean RAM", "Limpar RAM")} hint={!ram ? tr("Windows asks for permission", "O Windows pede permissão") : ram.freed ? tr(`Before ${size(ram.before)}, after ${size(ram.before - ram.freed)}`, `Antes ${size(ram.before)}, depois ${size(ram.before - ram.freed)}`) : nothing}>
              {act("ram", tr("Clean", "Limpar"), cleaning, tr("Clean RAM", "Limpar RAM"), cleanRam)}
            </Row>
            <Row label={tr("Clean temporary files", "Limpar arquivos temporários")} hint={!temp ? tr("Files in use stay where they are", "Arquivos em uso ficam onde estão") : [temp.freed ? tr(`${size(temp.freed)} freed`, `${size(temp.freed)} liberados`) : nothing, temp.skipped && tr(`${files(temp.skipped)} in use, kept`, `${files(temp.skipped)} em uso, mantidos`)].filter(Boolean).join(" · ")}>
              {act("temp", tr("Clean", "Limpar"), cleaning, tr("Clean temporary files", "Limpar arquivos temporários"), cleanTemp)}
            </Row>
            <Row label={tr("Recycle Bin", "Lixeira")} hint={!bin ? tr("Checking…", "Verificando…") : bin.count ? `${size(bin.bytes)} · ${files(bin.count)}` : tr("Empty", "Vazia")}>
              {act("bin", tr("Empty", "Esvaziar"), tr("Emptying…", "Esvaziando…"), tr("Empty the Recycle Bin", "Esvaziar a Lixeira"), () => setEmptying(true), !bin?.count)}
            </Row>
          </Group>
          <Group title={tr("When CS2 opens", "Quando o CS2 abrir")}>
            <SwitchRow label={tr("Save the processor for CS2", "Deixar o processador para o CS2")} hint={tr("While you play, the browser and other open programs use less processor. Nothing is closed, and all goes back to normal when CS2 closes. Discord, Steam and recorders do not change", "Enquanto você joga, o navegador e outros programas abertos usam menos processador. Nada é fechado, e tudo volta ao normal quando o CS2 fecha. Discord, Steam e gravadores não mudam")} on={o.calm_others} set={(calm_others) => set({ calm_others })} />
            {windows && windows.overclock !== null && <SwitchRow label={tr("Graphics card overclock", "Overclock da placa de vídeo")} disabled={taken} on={o.overclock && !taken}
              hint={taken ? tr("Your card already has another tuning, and the app leaves it as it is. To use this one, go back to Default in AMD Software: Performance, Tuning", "Sua placa já tem outro ajuste, e o app não mexe nele. Para usar este, volte ao Padrão no AMD Software: Desempenho, Ajustando")
                : windows.overclock === "on" ? tr("On now, until CS2 closes", "Ligado agora, até o CS2 fechar")
                : tr("AMD's own automatic one, undone when CS2 closes. AMD's warranty does not cover damage from overclocking", "O automático da AMD, desfeito quando o CS2 fecha. A garantia da AMD não cobre dano por overclock")}
              set={(overclock) => { set({ overclock }); setTimeout(() => attempt(lookWindows), 2500); /* with CS2 open it changes at once */ }} />}
            {windows?.cpu_overclock && <Row label={tr("Processor overclock", "Overclock do processador")} hint={tr("AMD's automatic one. It is on all the time, not only in CS2, and the PC restarts to turn it on or off. In games it changes little", "O automático da AMD. Vale o tempo todo, não só no CS2, e o PC reinicia para ligar ou desligar. Em jogos muda pouco")}>
              <Button aria-label={tr("Processor overclock: how to turn it on", "Overclock do processador: como ligar")} onClick={() => setCpu(true)}>{tr("Turn on or off", "Ligar ou desligar")}</Button>
            </Row>}
          </Group>
        </div>
        <div>
          {fps && <Group title={tr("FPS in CS2", "FPS no CS2")} note={tr("The app only reads. The video costs are the ones 9Erza measured on a Ryzen 7 7800X3D with an RX 9070 XT.", "O app só lê. Os custos de vídeo são os que o 9Erza mediu num Ryzen 7 7800X3D com uma RX 9070 XT.")}>
            <Row label={tr("What holds the fps", "Quem segura o fps")} hint={!waiting ? tr("Play a match with the app open to find out", "Jogue uma partida com o app aberto para descobrir") : waiting === "cpu" ? tr(`In the last match the graphics card was at ${percent(peak!.gpu_mean)}: lower graphics change little. A limit of fps (fps_max or V-Sync) looks the same`, `Na última partida a placa de vídeo ficou em ${percent(peak!.gpu_mean)}: baixar os gráficos muda pouco. Um limite de fps (fps_max ou V-Sync) dá o mesmo resultado`) : tr(`In the last match it was at ${percent(peak!.gpu_mean)}: lower graphics or resolution help`, `Na última partida ela ficou em ${percent(peak!.gpu_mean)}: baixar os gráficos ou a resolução ajuda`)}>
              <span className="has">{!waiting ? "–" : waiting === "cpu" ? tr("The processor", "O processador") : tr("The graphics card", "A placa de vídeo")}</span>
            </Row>
            <Row label={tr("Processor", "Processador")} hint={fps.cpu.includes("X3D") ? tr("X3D: the kind that gives CS2 the most fps", "X3D: o tipo que mais dá fps no CS2") : tr("In CS2 the cache weighs more than the clock: an X3D model is what raises the fps the most", "No CS2 o cache pesa mais que o clock: um modelo X3D é o que mais aumenta o fps")}>
              <span className="has">{fps.cpu.replace(/^AMD |\(R\)|\(TM\)| \d+-Core Processor| CPU.*/g, "")}</span>
            </Row>
            {fps.ram && <Row label={tr("RAM", "Memória RAM")} hint={fps.ram.slow ? tr("Below what it can do: turn on XMP or EXPO in the BIOS", "Abaixo do que ela aguenta: ligue o XMP ou EXPO na BIOS") : fps.ram.sticks === 1 ? tr("A single module: with two equal ones CS2 gets more fps", "Um pente só: com dois iguais o CS2 ganha fps") : tr("At a good speed", "Em boa velocidade")}>
              <span className="has">{fps.ram.sticks} × {fps.ram.speed} MT/s</span>
            </Row>}
            {fps.video && <Row label={tr("CS2 video settings", "Vídeo do CS2")} hint={fps.video.length ? fps.video.map(([id, level, cost]) => `${VIDEO[id][0]} ${VIDEO[id][1][level] ?? ""}`.trim() + (cost ? `: −${cost.toLocaleString(locale)}%` : tr(": holds the fps at the monitor's rate", ": prende o fps na taxa do monitor"))).join(" · ") + tr(" of the average fps. The drops hardly change", " do fps médio. As quedas quase não mudam") : tr("Nothing there costs fps", "Nada ali custa fps")}>
              {!fps.video.length && <CircleCheck size={17} aria-hidden />}
            </Row>}
          </Group>}
          <Group title="Windows" note={tr("The app only shows them. You change them in Windows.", "O app só mostra. Quem muda é você, no Windows.")}>
            {windowsRow(tr("Game Mode", "Modo de Jogo"), tr("Gives the game priority over other programs", "Dá prioridade ao jogo sobre os outros programas"), windows?.game_mode, "game_mode")}
            {windowsRow(tr("GPU scheduling", "Agendamento de GPU"), tr("The graphics card manages its own memory", "A placa de vídeo cuida da própria memória"), windows?.gpu_scheduling, "graphics")}
            {windowsRow(tr("High performance", "Alto desempenho"), tr("The power plan that does not slow the processor down", "O plano de energia que não reduz o processador"), windows?.high_power, "power")}
          </Group>
        </div>
      </div>

      <Confirm open={cpu} close={() => setCpu(false)} title={tr("Processor overclock", "Overclock do processador")}
        text={tr("AMD only lets its own app change this.\n\n1. Open Performance and then Tuning.\n2. Choose Overclock CPU, or Default to turn it off.\n3. Save your work and accept the restart.\n\nIt can change what is set in the BIOS, and AMD's warranty does not cover damage from overclocking.",
          "A AMD só deixa o app dela mudar isso.\n\n1. Abra Desempenho e depois Ajustando.\n2. Escolha Overclock da CPU, ou Padrão para desligar.\n3. Salve o que estiver aberto e aceite reiniciar.\n\nIsso pode mudar ajustes da BIOS, e a garantia da AMD não cobre danos de overclock.")}
        action={tr("Open AMD Software", "Abrir o AMD Software")} cancel={tr("Cancel", "Cancelar")} look="primary" run={() => attempt(() => api.openWindowsPage("cpu_overclock"))} />
      <Confirm open={emptying} close={() => setEmptying(false)} title={tr("Empty the Recycle Bin?", "Esvaziar a Lixeira?")}
        text={tr(`${files(bin?.count ?? 0)} (${size(bin?.bytes ?? 0)}) will be deleted for good. This cannot be undone.`, `${files(bin?.count ?? 0)} (${size(bin?.bytes ?? 0)}) serão apagados de vez. Não dá para desfazer.`)}
        action={tr("Empty the Recycle Bin", "Esvaziar a Lixeira")} cancel={tr("Cancel", "Cancelar")} run={emptyBin} />
    </div>
  );
}

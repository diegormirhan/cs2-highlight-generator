// What the PC is doing now, and the buttons that make it lighter before a match. The engine does the work (optimize.rs).
import { listen } from "@tauri-apps/api/event";
import { Check, CircleCheck, ExternalLink, FolderOpen, LoaderCircle, Play, Trash2 } from "lucide-react";
import { motion } from "motion/react";
import { type CSSProperties, type ReactNode, useEffect, useState } from "react";
import { api, type Entry, type Load, type OldFile, type OptimizeOptions, type Settings, type WindowsStatus, when } from "./api";
import { Num, Ring, Spark } from "./charts";
import type { PlayFn } from "./Player";
import { Button, Confirm, Group, Row, spring, SwitchRow, useNotify, useTry } from "./ui";
import { locale, tr } from "./i18n";

const SECONDS = 60;
/** Counted as Windows counts it: 1 GB is 1024 MB. */
function size(bytes: number) {
  const [n, unit] = bytes >= 2 ** 30 ? [bytes / 2 ** 30, "GB"] : bytes >= 2 ** 20 ? [bytes / 2 ** 20, "MB"] : [bytes / 2 ** 10, "KB"];
  return `${n.toLocaleString(locale, { maximumFractionDigits: unit === "GB" ? 1 : 0 })} ${unit}`;
}
const percent = (n: number) => `${Math.round(n)}%`;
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
  detail?: string; peak?: string | null; missing?: string; badge?: ReactNode;
}) {
  const none = tr("Unavailable", "Indisponível");
  return (
    <section className="tile load" style={{ "--chart": value === null ? "var(--mute)" : heat(value, calm, hot) } as CSSProperties}>
      <h2>{title}{badge}</h2>
      <Ring label={`${title}: ${value !== null ? [format(value), detail].filter(Boolean).join(", ") : ready ? none : tr("reading", "lendo")}`} parts={value === null ? [] : [{ share: Math.min(1, value / 100), color: "var(--chart)" }]}>
        {value !== null ? <strong><Num value={value} format={format} /></strong> : ready ? <small>{none}</small> : <small>–</small>}
        {detail && <small>{detail}</small>}
      </Ring>
      <p>{value === null ? ready && missing : peak && <>{tr("Peak of the last match", "Pico da última partida")}<b>{peak}</b></>}</p>
      <Spark values={values.filter((v) => v !== null)} range={[0, 100]} room={SECONDS} />
    </section>
  );
}

const KIND: Record<OldFile["kind"], string> = { clip: tr("Clip", "Clipe"), replay: "Replay", take: tr("Recorded take", "Take gravado") };

/** What the player asks for. */
const entry = (f: OldFile): Entry => ({ video: f.path, title: f.name, description: "", tags: [], thumbnail: "", saved: "", published: true, hidden: false, auto: true });

export function Optimize({ settings, change, play }: { settings: Settings; change: (s: Partial<Settings>) => void; play: PlayFn }) {
  const o = settings.optimize;
  const set = (p: Partial<OptimizeOptions>) => change({ optimize: { ...o, ...p } });
  const [past, setPast] = useState<Load[]>([]);
  const [busy, setBusy] = useState("");
  const [ram, setRam] = useState<{ before: number; freed: number } | null>(null);
  const [temp, setTemp] = useState<{ freed: number; skipped: number } | null>(null);
  const [bin, setBin] = useState<{ bytes: number; count: number } | null>(null);
  const [emptying, setEmptying] = useState(false);
  const [cpu, setCpu] = useState(false);
  const [old, setOld] = useState<OldFile[] | null>(null);
  const [picked, setPicked] = useState<string[]>([]);
  const [windows, setWindows] = useState<WindowsStatus | null>(null);
  const attempt = useTry(), notify = useNotify();

  useEffect(() => {
    const on = listen<Load>("load", ({ payload }) => setPast((l) => [...l, payload].slice(-SECONDS)));
    attempt(() => on.then(() => api.watchLoad(true)));
    return () => { void on.then((off) => off()); attempt(() => api.watchLoad(false)); };
  }, []);

  const lookBin = () => api.binSize().then(setBin);
  const lookOld = () => api.oldFiles().then((l) => setOld(l.sort((a, b) => a.date - b.date)));
  useEffect(() => {
    attempt(lookOld);
    // Again when the person comes back, maybe from the page of Windows that this one opened.
    const look = () => { attempt(lookBin); attempt(() => api.windowsStatus().then(setWindows)); };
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
  const deleteOld = () => run("old", async () => {
    try {
      const { freed } = await api.deleteOld(picked);
      notify(tr(`${size(freed)} went to the Recycle Bin. Empty it to free the space.`, `${size(freed)} foram para a Lixeira. Esvazie-a para liberar o espaço.`));
    } finally {
      setPicked([]);
      await Promise.all([lookOld(), lookBin()]);
    }
  });
  const now = past.at(-1), ready = !!now, peak = now?.peak;
  const share = (l: Load) => (100 * l.ram_used) / (l.ram_total || 1);
  const known = (n: number | null | undefined, format: (n: number) => string) => (n == null ? null : format(n));
  const chosen = old?.filter((f) => picked.includes(f.path)) ?? [], bytes = (l: OldFile[]) => l.reduce((t, f) => t + f.bytes, 0);

  const windowsRow = (label: string, hint: string, on: boolean | null | undefined, page: "game_mode" | "graphics" | "power") => (
    <Row label={label} hint={hint}>
      {windows && <span className="has">{on && <CircleCheck size={17} aria-hidden />}{on == null ? tr("Not reported", "Não informado") : on ? tr("On", "Ligado") : tr("Off", "Desligado")}</span>}
      <Button icon={<ExternalLink size={14} aria-hidden />} aria-label={tr(`Open ${label} in Windows`, `Abrir ${label} no Windows`)} onClick={() => attempt(() => api.openWindowsPage(page))}>{tr("Open", "Abrir")}</Button>
    </Row>
  );

  return (
    <div className="page">
      <header className="page-head"><h1>{tr("Optimization", "Otimização")}</h1></header>

      <div className="loads">
        <Live title="CPU" ready={ready} value={now?.cpu ?? null} values={past.map((l) => l.cpu)} format={percent} calm={40} hot={95} peak={known(peak?.cpu, percent)} />
        <Live title="GPU" ready={ready} value={now?.gpu ?? null} values={past.map((l) => l.gpu)} format={percent} calm={40} hot={95} peak={known(peak?.gpu, percent)}
          missing={tr("The graphics driver does not report it", "O driver de vídeo não informa")} />
        <Live title="RAM" ready={ready} value={now ? share(now) : null} values={past.map(share)} format={percent} calm={50} hot={95} detail={now && size(now.ram_used)} peak={known(peak?.ram_used, size)}
          badge={!!ram?.freed && <motion.span key={ram.before} className="badge" initial={{ opacity: 0, scale: 0.8 }} animate={{ opacity: 1, scale: 1 }} transition={spring}>−{size(ram.freed)}</motion.span>} />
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
            <SwitchRow label={tr("Clean RAM", "Limpar RAM")} hint={tr("Once, as the game opens", "Uma vez, na abertura do jogo")} on={o.clean_ram} set={(clean_ram) => set({ clean_ram })} />
            <SwitchRow label={tr("Save the processor for CS2", "Deixar o processador para o CS2")} hint={tr("While you play, the browser and other open programs use less processor. Nothing is closed, and all goes back to normal when CS2 closes. Discord, Steam and recorders do not change", "Enquanto você joga, o navegador e outros programas abertos usam menos processador. Nada é fechado, e tudo volta ao normal quando o CS2 fecha. Discord, Steam e gravadores não mudam")} on={o.calm_others} set={(calm_others) => set({ calm_others })} />
            {windows && windows.overclock !== null && <SwitchRow label={tr("Graphics card overclock", "Overclock da placa de vídeo")} hint={tr("AMD's own automatic one, undone when CS2 closes. AMD's warranty does not cover damage from overclocking", "O automático da AMD, desfeito quando o CS2 fecha. A garantia da AMD não cobre dano por overclock")} on={o.overclock} set={(overclock) => set({ overclock })} />}
          </Group>
        </div>
        <div>
          <Group title="Windows" note={tr("The app only shows them. You change them in Windows.", "O app só mostra. Quem muda é você, no Windows.")}>
            {windowsRow(tr("Game Mode", "Modo de Jogo"), tr("Gives the game priority over other programs", "Dá prioridade ao jogo sobre os outros programas"), windows?.game_mode, "game_mode")}
            {windowsRow(tr("GPU scheduling", "Agendamento de GPU"), tr("The graphics card manages its own memory", "A placa de vídeo cuida da própria memória"), windows?.gpu_scheduling, "graphics")}
            {windowsRow(tr("High performance", "Alto desempenho"), tr("The power plan that does not slow the processor down", "O plano de energia que não reduz o processador"), windows?.high_power, "power")}
          </Group>
          {windows?.cpu_overclock && <Group title={tr("Processor", "Processador")}>
            <Row label={tr("Processor overclock", "Overclock do processador")} hint={tr("AMD's automatic one. It is on all the time, not only in CS2, and the PC restarts to turn it on or off", "O automático da AMD. Vale o tempo todo, não só no CS2, e o PC reinicia para ligar ou desligar")}>
              <Button aria-label={tr("Processor overclock: how to turn it on", "Overclock do processador: como ligar")} onClick={() => setCpu(true)}>{tr("Turn on or off", "Ligar ou desligar")}</Button>
            </Row>
          </Group>}
        </div>
      </div>

      <section className="stat-block" aria-label={tr("Old recordings", "Gravações antigas")}>
        <header>
          <div><h2>{tr("Old recordings", "Gravações antigas")}</h2><small>{tr("Clips, replays and what was left of recordings that stopped halfway", "Clipes, replays e sobras de gravações que pararam no meio")} · {!old ? tr("Checking…", "Verificando…") : old.length ? `${size(bytes(old))} · ${files(old.length)}` : tr("No old recording on this PC", "Nenhuma gravação antiga neste PC")}</small></div>
          {!!old?.length && <div className="actions">
            <Button look="plain" disabled={!!busy} onClick={() => setPicked(chosen.length === old.length ? [] : old.map((f) => f.path))}>{chosen.length === old.length ? tr("Clear selection", "Limpar seleção") : tr("Select all", "Selecionar tudo")}</Button>
            <Button aria-busy={busy === "old"} disabled={!!busy || !chosen.length} onClick={deleteOld} icon={busy === "old" ? <LoaderCircle size={15} className="spin" aria-hidden /> : <Trash2 size={15} aria-hidden />}>
              {busy === "old" ? tr("Moving…", "Movendo…") : chosen.length ? tr(`Move ${size(bytes(chosen))} to the Recycle Bin`, `Mover ${size(bytes(chosen))} para a Lixeira`) : tr("Move to the Recycle Bin", "Mover para a Lixeira")}
            </Button>
          </div>}
        </header>
        {!!old?.length && <div className="list old-files">
          {old.map((f) => {
            const on = picked.includes(f.path);
            return (
              <div key={f.path} className="old-file">
                <button type="button" role="checkbox" aria-checked={on} className="moment" title={f.path} disabled={!!busy} onClick={() => setPicked(on ? picked.filter((p) => p !== f.path) : [...picked, f.path])}>
                  <span className="check" aria-hidden><Check size={12} strokeWidth={3.5} /></span>
                  <span className="row-text"><span className="ellipsis">{f.name}</span><small>{KIND[f.kind]} · {when(f.date)}</small></span>
                  <span className="length">{size(f.bytes)}</span>
                </button>
                {f.kind !== "take" && <button type="button" title={tr("Watch", "Assistir")} aria-label={tr(`Watch ${f.name}`, `Assistir ${f.name}`)} onClick={(e) => play(entry(f), e.currentTarget)}><Play size={15} fill="currentColor" /></button>}
                <button type="button" title={tr("Show in folder", "Mostrar na pasta")} aria-label={tr(`Show ${f.name} in its folder`, `Mostrar ${f.name} na pasta`)} onClick={() => attempt(() => api.reveal(f.path))}><FolderOpen size={15} /></button>
              </div>
            );
          })}
        </div>}
      </section>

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

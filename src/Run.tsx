import { ChevronRight, FolderOpen, TriangleAlert } from "lucide-react";
import { motion } from "motion/react";
import { useEffect, useRef, useState } from "react";
import { api, type Outcome } from "./api";
import { Button, spring, useTry } from "./ui";
import { tr } from "./i18n";

export type RunState = {
  active: boolean; cancelling: boolean; text: string; log: string[]; done: number; total: number;
  first: { at: number; done: number } | null; // first progress report of this run: the base of the time estimate
  error: string; cancelled: boolean; result: Outcome | null;
  shorts: boolean; // of a video already made: CS2 does not open
  again: () => void;
};

export function Ring({ value, size, width }: { value: number; size: number; width: number }) {
  const r = (size - width) / 2, c = 2 * Math.PI * r;
  return (
    <svg width={size} height={size} className="ring" aria-hidden>
      <circle cx={size / 2} cy={size / 2} r={r} strokeWidth={width} className="ring-track" />
      <motion.circle cx={size / 2} cy={size / 2} r={r} strokeWidth={width} className="ring-value" strokeDasharray={c} strokeLinecap="round"
        initial={false} animate={{ strokeDashoffset: c * (1 - Math.max(value, 0.004)) }} transition={{ ...spring, duration: 0.8 }} />
    </svg>
  );
}

function remaining(run: RunState) {
  const made = run.first ? run.done - run.first.done : 0;
  if (!run.active || !run.first || made < 2 || run.done >= run.total) return "";
  const min = Math.round(((Date.now() - run.first.at) / made) * (run.total - run.done) / 6e4);
  return min < 1 ? tr("Less than 1 minute left", "Falta menos de 1 minuto") : tr(`About ${min} min left`, `Faltam cerca de ${min} min`);
}

export function Run({ run, cancel, back }: { run: RunState; cancel: () => void; back: () => void }) {
  const [details, setDetails] = useState(false);
  const log = useRef<HTMLPreElement>(null);
  const attempt = useTry();
  useEffect(() => { log.current?.scrollTo({ top: log.current.scrollHeight }); }, [run.log.length, details]);
  const leave = <Button onClick={back}>{run.shorts ? tr("Back to the video", "Voltar ao vídeo") : tr("Back to the match", "Voltar à partida")}</Button>;
  const value = run.total ? run.done / run.total : 0;
  const clipPercent = Math.floor((run.done % 1) * 100);

  return (
    <div className="page run-page">
      <div className="run-center">
        {run.error && !run.cancelled ? <>
          <span className="run-icon"><TriangleAlert size={34} /></span>
          <h1>{run.shorts ? tr("The Shorts were not finished", "Os Shorts não ficaram prontos") : tr("The video was not finished", "O vídeo não ficou pronto")}</h1>
          <p role="alert">{run.error}</p>
          <div className="actions">{leave}<Button look="primary" onClick={run.again}>{tr("Try again", "Tentar de novo")}</Button></div>
        </> : run.error ? <>
          <h1>{run.shorts ? tr("Shorts canceled", "Shorts cancelados") : tr("Recording canceled", "Gravação cancelada")}</h1>
          <p>{run.shorts ? tr("The ones that were ready are in Videos.", "Os que já estavam prontos aparecem em Vídeos.") : tr("The finished clips are kept and will be used next time.", "Os clipes prontos ficam guardados e serão aproveitados na próxima vez.")}</p>
          <div className="actions">{leave}<Button look="primary" onClick={run.again}>{run.shorts ? tr("Try again", "Tentar de novo") : tr("Continue recording", "Continuar gravando")}</Button></div>
        </> : run.result?.script ? <>
          <h1>{tr("Script ready", "Roteiro pronto")}</h1>
          <p>{tr("Follow the script to record each clip in OBS.", "Siga o roteiro para gravar cada clipe no OBS.")}</p>
          <div className="actions">
            <Button icon={<FolderOpen size={15} />} onClick={() => attempt(() => api.reveal(run.result!.script!))}>{tr("Show in folder", "Mostrar na pasta")}</Button>
            <Button look="primary" onClick={() => attempt(() => api.open(run.result!.script!))}>{tr("Open script", "Abrir roteiro")}</Button>
          </div>
        </> : <>
          <div className="ring-box" role="progressbar" aria-label={tr("Progress of the video", "Progresso do vídeo")} aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(value * 100)}>
            <Ring value={value} size={196} width={10} />
            <strong>{Math.round(value * 100)}<small>%</small></strong>
          </div>
          <h1 aria-live="polite">{run.cancelling ? tr("Canceling…", "Cancelando…") : run.text || tr("Getting ready…", "Preparando…")}</h1>
          <p>{clipPercent > 0 && !run.cancelling ? tr(`${clipPercent}% of this clip recorded`, `${clipPercent}% deste clipe gravado`) :
            remaining(run) || (run.shorts ? tr("With the clips already recorded. CS2 does not open.", "Com os clipes já gravados. O CS2 não abre.") : tr("CS2 records hidden. You can use the PC as usual.", "O CS2 grava escondido. Pode usar o PC normalmente."))}</p>
          <div className="actions"><Button onClick={cancel} disabled={run.cancelling}>{tr("Cancel", "Cancelar")}</Button></div>
        </>}
      </div>
      {!!run.log.length && (
        <div className="details">
          <button type="button" className="disclosure" aria-expanded={details} onClick={() => setDetails(!details)}>
            <motion.span animate={{ rotate: details ? 90 : 0 }} transition={spring}><ChevronRight size={14} /></motion.span>{tr("Details", "Detalhes")}
          </button>
          <motion.div initial={false} animate={{ height: details ? 168 : 0, opacity: details ? 1 : 0 }} transition={spring} style={{ overflow: "hidden" }}>
            <pre ref={log} tabIndex={details ? 0 : -1}>{run.log.join("\n")}</pre>
          </motion.div>
        </div>
      )}
    </div>
  );
}

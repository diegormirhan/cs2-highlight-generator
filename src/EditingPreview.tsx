import { ChevronRight, Play, Scissors, Square } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import type { KillGap, Settings } from "./api";
import { locale, tr } from "./i18n";
import mirage from "./maps/mirage.webp";
import ancient from "./maps/ancient.webp";

const time = (s: number) => s.toLocaleString(locale, { maximumFractionDigits: 2 }) + " s";

function GapTrack({ before, span, cut }: { before: number; span: number; cut: number }) {
  const cursor = useRef<HTMLSpanElement>(null);
  const sound = useRef<AudioContext | null>(null);
  const [playing, setPlaying] = useState(false);
  const [failed, setFailed] = useState(false);
  const kept = span - cut;
  function stop() {
    const ctx = sound.current;
    sound.current = null;
    if (ctx) void ctx.close();
    cursor.current?.getAnimations().forEach(a => a.cancel());
  }
  useEffect(() => stop, []);
  async function toggle() {
    if (sound.current) { stop(); setPlaying(false); return; }
    setFailed(false);
    try {
      const ctx = new AudioContext();
      sound.current = ctx;
      setPlaying(true);
      await ctx.resume();
      if (sound.current !== ctx) return;
      // The demo has no recorded audio yet. Two short cues mark the actual edit times.
      const start = ctx.currentTime + 0.03;
      for (const [at, hz] of [[start, 660], [start + kept, 880]]) {
        const tone = ctx.createOscillator(), gain = ctx.createGain();
        tone.frequency.value = hz;
        gain.gain.setValueAtTime(0, at);
        gain.gain.linearRampToValueAtTime(0.18, at + 0.008);
        gain.gain.exponentialRampToValueAtTime(0.0001, at + 0.19);
        tone.connect(gain).connect(ctx.destination);
        tone.start(at);
        tone.stop(at + 0.2);
        if (at > start) tone.onended = () => {
          if (sound.current === ctx) { stop(); setPlaying(false); }
        };
      }
      const at = before / kept;
      cursor.current?.animate([
        { left: "0%" },
        { left: before / span * 100 + "%", offset: at },
        { left: (before + cut) / span * 100 + "%", offset: at },
        { left: "100%" },
      ], { delay: 30, duration: kept * 1000, fill: "both" });
    } catch {
      stop();
      setPlaying(false);
      setFailed(true);
    }
  }
  return <>
  <button type="button" className="gap-play" onClick={toggle} disabled={kept <= 0}
    aria-label={playing ? tr("Stop preview", "Parar simulação") : tr("Play two audio cues, one per kill", "Ouvir dois sinais, um por kill")}>
    {playing ? <Square size={14} fill="currentColor"/> : <Play size={14} fill="currentColor" />}
    <span className="gap-track">
      <span style={{ flex: before }} />
      {cut > 0 && <i style={{ flex: cut }} />}
      <span style={{ flex: Math.max(0, span - before - cut) }} />
      <span className="gap-cursor" ref={cursor} style={{opacity: playing ? 1 : 0}} />
    </span>
  </button>
  <small>{failed ? tr("Could not play audio. Try again.", "Não foi possível tocar o áudio. Tente de novo.")
    : kept > 0 ? tr("Preview · One beep per kill", "Simulação · Um bip por kill") : tr("Simultaneous kills", "Kills simultâneas")}</small>
  </>;
}

export function GapPreview({ settings: s, gaps = [] }: { settings: Settings; gaps?: KillGap[] }) {
  const [index, setIndex] = useState(0);
  if (s.mode === "match" || s.play_length !== "cuts") {
    return <div className="edit-preview"><small>{tr("Continuous playback. This setting applies to cuts only.", "Sem cortes neste modo. Este ajuste só vale para jogadas com cortes.")}</small></div>;
  }
  // Start with a gap that the control can change, rather than two overlapping clips.
  const ordered = [...gaps].sort((a, b) => Math.abs(a.span - s.pre - s.post - 3) - Math.abs(b.span - s.pre - s.post - 3));
  const i = index % (ordered.length || 1);
  const gap = ordered[i];
  const span = gap?.span ?? s.pre + s.post + 3;
  const cut = gap?.cut ?? (s.join_gap >= 3 ? 0 : 3);
  const before = cut ? Math.max(0, Math.min(span - cut, gap?.before ?? s.post)) : span;
  const space = Math.max(0, span - s.post - s.pre);
  const label = gap ? (gaps.some(g => g.match !== gap.match) ? tr("Match ", "Partida ") + (gap.match + 1) + " · " : "") + "R" + gap.round : tr("Example", "Exemplo");
  return <div className="edit-preview">
    <div className="gap-caption">
      <span>{label} · {time(span)} {tr("between kills", "entre kills")}</span>
      {gaps.length > 1 && <button type="button" onClick={() => setIndex(i + 1)} aria-label={tr("Next pair of kills", "Próximo par de kills")}>{i + 1}/{gaps.length}<ChevronRight size={14}/></button>}
    </div>
    <div className="gap-result" aria-live="polite">
      {cut > 0 ? <><Scissors size={13}/> {tr(`Skip ${time(cut)} · ${time(span-cut)} in the video`, `Pula ${time(cut)} · Ficam ${time(span-cut)} no vídeo`)}</>
        : tr(`No cut · Keep all ${time(span)}`, `Sem corte · Mantém os ${time(span)}`)}
    </div>
    <small>{cut > 0 ? tr("The striped section is skipped.", "A parte listrada sai do vídeo.")
      : space === 0 ? tr(`The ${time(s.post)} after the first kill and ${time(s.pre)} before the next already cover the interval.`,
        `Os ${time(s.post)} após a primeira kill e os ${time(s.pre)} antes da próxima já cobrem o intervalo.`)
      : space <= s.join_gap ? tr(`The gap is ${time(space)}, within the ${time(s.join_gap)} limit.`, `Sobram ${time(space)}, dentro do limite de ${time(s.join_gap)}.`)
      : tr("The edit keeps these kills together.", "A edição preserva as duas kills no mesmo trecho.")}</small>
    <GapTrack key={[i, span, cut, before, s.join_gap].join("-")} before={before} span={span} cut={cut} />
  </div>;
}

export function TransitionPreview({ seconds }: { seconds: number }) {
  const scene = useRef<HTMLImageElement>(null);
  const [replay, setReplay] = useState(0);
  useEffect(() => {
    if (!replay && document.documentElement.classList.contains("still")) return; // "Fewer animations": only when asked
    const animation = scene.current?.animate([{ opacity: 0 }, { opacity: 1 }], {
      delay: 550, duration: seconds * 1000, fill: "both",
    });
    return () => animation?.cancel();
  }, [seconds, replay]);
  return <div className="edit-preview">
    <button type="button" className="transition-preview" onClick={() => setReplay(n => n + 1)}>
      <img src={mirage} alt="" />
      <img ref={scene} src={ancient} alt="" />
      <span><Play size={13} fill="currentColor"/>{seconds ? <>{tr("Dissolve example", "Exemplo de fusão")} · {time(seconds)}</> : tr("Straight cut", "Corte seco")}</span>
    </button>
  </div>;
}

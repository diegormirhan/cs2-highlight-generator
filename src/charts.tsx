// The charts of the Stats page: plain SVG and HTML, one hue, and a tooltip everywhere.
import { type KeyboardEvent, type ReactNode, useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { animate, motion, useInView, useReducedMotion } from "motion/react";
import { locale, tr } from "./i18n";

const ease = [0.32, 0.72, 0, 1] as const;
/** Charts below the fold draw themselves when they are reached. */
function useSeen<T extends Element>() {
  const ref = useRef<T>(null);
  return [ref, useInView(ref, { once: true, amount: 0.25 })] as const;
}

/** A number that runs to its new value when a filter changes it. */
export function Num({ value, format, duration = 0.7 }: { duration?: number; value: number; format: (n: number) => string }) {
  const still = useReducedMotion();
  const [shown, setShown] = useState(still ? value : 0);
  const at = useRef(shown);
  useEffect(() => {
    if (still) return setShown(value);
    const run = animate(at.current, value, { duration, ease, onUpdate: (v) => { at.current = v; setShown(v); } });
    return () => run.stop();
  }, [value, still, duration]);
  return <>{format(shown)}</>;
}

/** Parts of a whole around a figure. */
export function Ring({ parts, label, children, duration = 0.8 }: { duration?: number; parts: { share: number; color: string }[]; label: string; children: ReactNode }) {
  const gap = parts.filter((p) => p.share > 0).length > 1 ? 0.012 : 0;
  let from = 0;
  return (
    <div className="dial" role="img" aria-label={label}>
      <svg viewBox="0 0 120 120" aria-hidden>
        <circle cx="60" cy="60" r="53" className="dial-track" />
        {parts.map((p, i) => {
          const start = from;
          from += p.share;
          if (duration === 0) return p.share > 0 && (
            <circle key={i} cx="60" cy="60" r="53" stroke={p.color} pathLength={1} transform="rotate(-90 60 60)"
              strokeDasharray={`${Math.max(0.002, p.share - gap)} 1`} strokeDashoffset={-start} />
          );
          return p.share > 0 && (
            <motion.circle key={i} cx="60" cy="60" r="53" stroke={p.color} pathLength={1} transform="rotate(-90 60 60)" initial={{ strokeDasharray: "0 1", strokeDashoffset: -start }}
              animate={{ strokeDasharray: `${Math.max(0.002, p.share - gap)} 1`, strokeDashoffset: -start }} transition={{ duration, ease }} />
          );
        })}
      </svg>
      <div>{children}</div>
    </div>
  );
}

function useWidth() {
  const ref = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(0);
  useLayoutEffect(() => {
    const watch = new ResizeObserver(([e]) => setWidth(e.contentRect.width));
    watch.observe(ref.current!);
    return () => watch.disconnect();
  }, []);
  return [ref, width] as const;
}

const path = (points: [number, number][]) => points.map(([x, y], i) => `${i ? "L" : "M"}${x.toFixed(1)} ${y.toFixed(1)}`).join("");

/** The shape of a trend. Under the pointer it hands over the place, so that the big number above can follow.
    `range`: fixed limits instead of the ones of the values. `room`: how many values fill the width; fewer stay at the right end. */
export function Spark({ values, at = null, setAt, range, room = values.length }: { values: number[]; at?: number | null; setAt?: (i: number | null) => void; range?: [number, number]; room?: number }) {
  const id = useId();
  if (values.length < 2) return null;
  const [lo, hi] = range ?? [Math.min(...values), Math.max(...values)], span = hi - lo || 1;
  const x = (i: number) => ((i + room - values.length) / (room - 1)) * 400, y = (v: number) => 84 - ((v - lo) / span) * 70;
  const line = path(values.map((v, i) => [x(i), y(v)]));
  return (
    <div className="spark" aria-hidden onPointerLeave={() => setAt?.(null)} onPointerMove={(e) => {
      if (!setAt) return;
      const b = e.currentTarget.getBoundingClientRect();
      setAt(Math.min(values.length - 1, Math.max(0, Math.round(((e.clientX - b.left) / b.width) * (values.length - 1)))));
    }}>
      <svg viewBox="0 0 400 96" preserveAspectRatio="none">
        <defs><linearGradient id={id} x1="0" y1="0" x2="0" y2="1"><stop offset="0" stopColor="var(--chart)" stopOpacity=".26" /><stop offset="1" stopColor="var(--chart)" stopOpacity="0" /></linearGradient></defs>
        <path d={`${line}L400 96L${x(0)} 96Z`} fill={`url(#${id})`} />
        <path d={line} fill="none" stroke="var(--chart)" strokeWidth="2" vectorEffect="non-scaling-stroke" strokeLinejoin="round" />
      </svg>
      {at !== null && at < values.length && <><i style={{ left: `${x(at) / 4}%` }} /><b style={{ left: `${x(at) / 4}%`, top: `${y(values[at]) / 0.96}%` }} /></>}
    </div>
  );
}

/** Round steps that cover the range. */
function ticks(lo: number, hi: number) {
  const raw = (hi - lo) / 5 || 1, size = 10 ** Math.floor(Math.log10(raw));
  const step = [1, 2, 2.5, 5, 10].map((k) => k * size).find((s) => s >= raw)!;
  const out = [];
  for (let t = Math.floor(lo / step) * step; out.length < 9; t += step) {
    out.push(Math.round(t * 1e6) / 1e6);
    if (t >= hi - 1e-9) break;
  }
  return out;
}

const HEIGHT = 250, LEFT = 44, RIGHT = 12, TOP = 12, BOTTOM = 28;

/** One dot per match, the line of the last ones, and a reference. Follows the pointer or the arrow keys. */
export function Evolution({ dots, line, base, baseLabel, dates, format, label, tip }: {
  dots: number[] | null; line: (number | null)[]; base: number; baseLabel: string; dates: number[]; format: (n: number) => string; label: string; tip: (i: number) => ReactNode;
}) {
  const [box, width] = useWidth();
  const [over, setOver] = useState<number | null>(null);
  const n = line.length, at = over !== null && over < n ? over : null;
  const all = [...(dots ?? []), ...line.filter((v) => v !== null), base];
  const marks = ticks(Math.min(...all), Math.max(...all)), lo = marks[0], hi = marks.at(-1)!;
  const x = (i: number) => LEFT + (n > 1 ? i / (n - 1) : 0.5) * Math.max(1, width - LEFT - RIGHT);
  const y = (v: number) => TOP + (1 - (v - lo) / (hi - lo || 1)) * (HEIGHT - TOP - BOTTOM);
  const points = line.flatMap((v, i): [number, number][] => (v === null ? [] : [[x(i), y(v)]]));
  const places = [...new Set([0, 0.25, 0.5, 0.75, 1].map((p) => Math.round(p * (n - 1))))];
  const keys = (e: KeyboardEvent) => {
    const d = { ArrowLeft: -1, ArrowRight: 1 }[e.key];
    if (d) { e.preventDefault(); setOver(Math.min(n - 1, Math.max(0, (at ?? n) + d))); }
  };
  return (
    <div ref={box} className="evolution" tabIndex={0} role="img" aria-label={tr(`${label}. Use the arrow keys to see each match.`, `${label}. Use as setas para ver cada partida.`)} onKeyDown={keys} onBlur={() => setOver(null)}
      onPointerLeave={() => setOver(null)} onPointerMove={(e) => {
        const p = (e.clientX - e.currentTarget.getBoundingClientRect().left - LEFT) / Math.max(1, width - LEFT - RIGHT);
        setOver(Math.min(n - 1, Math.max(0, Math.round(p * (n - 1)))));
      }}>
      {width > 0 && (
        <svg width={width} height={HEIGHT} aria-hidden>
          {marks.map((t) => <g key={t}><line x1={LEFT} x2={width - RIGHT} y1={y(t)} y2={y(t)} className="grid-line" /><text x={LEFT - 10} y={y(t) + 4} textAnchor="end">{format(t)}</text></g>)}
          {places.map((i) => (
            <text key={i} x={x(i)} y={HEIGHT - 6} textAnchor={n === 1 ? "middle" : i === 0 ? "start" : i === n - 1 ? "end" : "middle"}>{new Date(dates[i]).toLocaleDateString(locale, { day: "2-digit", month: "short" }).replace(".", "")}</text>
          ))}
          <line x1={LEFT} x2={width - RIGHT} y1={y(base)} y2={y(base)} className="base-line" />
          {dots?.map((v, i) => <circle key={i} cx={x(i)} cy={y(v)} r={n > 120 ? 2.5 : 4} className="dot" />)}
          {points.length > 1 && <motion.path key={`${label}${n}${dates[0]}`} d={path(points)} className="line" initial={{ pathLength: 0 }} animate={{ pathLength: 1 }} transition={{ duration: 0.8, ease: "easeOut" }} />}
          {at !== null && <>
            <line x1={x(at)} x2={x(at)} y1={TOP} y2={HEIGHT - BOTTOM} className="cross" />
            {line[at] !== null && <circle cx={x(at)} cy={y(line[at]!)} r="5" className="here" />}
            {dots && <circle cx={x(at)} cy={y(dots[at])} r="4" className="dot on" />}
          </>}
        </svg>
      )}
      {at !== null && <div className="tip" style={{ left: Math.min(Math.max(x(at), 96), width - 96), top: TOP }}>{tip(at)}</div>}
      <div className="legend">
        {dots && <span><i className="k-dot" />{tr("Each match", "Cada partida")}</span>}
        {points.length > 1 && <span><i className="k-line" />{tr("Average of the last 20", "Média das últimas 20")}</span>}
        <span><i className="k-base" />{baseLabel}</span>
      </div>
    </div>
  );
}

/** Columns that share a baseline. `strong`: the side of the reference that counts as good. */
export function Columns({ list, label }: { list: { name: string; value: number; strong: boolean; tip: string }[]; label: string }) {
  const top = Math.max(1, ...list.map((c) => c.value)), best = list.findIndex((c) => c.value === top);
  const [over, setOver] = useState<number | null>(null);
  const [box, seen] = useSeen<HTMLDivElement>();
  return (
    <div ref={box} className="histogram" role="img" aria-label={`${label}: ${list.map((c) => c.tip).join("; ")}`} onPointerLeave={() => setOver(null)}>
      {list.map((c, i) => (
        <div key={c.name} onPointerEnter={() => setOver(i)} className={over !== null && over !== i ? "dim" : ""}>
          <span>
            {i === (over ?? best) && <em>{c.value}</em>}
            <motion.b className={c.strong ? "strong" : ""} initial={{ height: 0 }} animate={{ height: seen ? `${(100 * c.value) / top}%` : 0 }} transition={{ duration: 0.6, delay: i * 0.025, ease }} />
          </span>
          <small>{c.name}</small>
        </div>
      ))}
      {over !== null && <div className="tip" style={{ left: `${(100 * (over + 0.5)) / list.length}%`, top: -8 }}>{list[over].tip}</div>}
    </div>
  );
}

/** Thin bar of a share from 0 to 1. */
export function Meter({ share }: { share: number }) {
  const [box, seen] = useSeen<HTMLSpanElement>();
  return <span ref={box} className="meter" aria-hidden><motion.i initial={{ width: 0 }} animate={{ width: seen ? `${100 * Math.min(1, share)}%` : 0 }} transition={{ duration: 0.7, ease }} /></span>;
}

/** Weekday by time of day: the size is how much was played, the strength of the colour is the value. */
export function Bubbles({ rows, columns, cells, tip }: { rows: string[]; columns: string[]; cells: ({ value: number; count: number } | null)[][]; tip: (row: number, column: number) => string }) {
  const [over, setOver] = useState<[number, number] | null>(null);
  const [box, seen] = useSeen<HTMLTableElement>();
  const known = cells.flat().filter((c) => c !== null), most = Math.max(...known.map((c) => c.count));
  const mean = known.reduce((t, c) => t + c.value * c.count, 0) / known.reduce((t, c) => t + c.count, 0);
  return (
    <div className="bubbles" onPointerLeave={() => setOver(null)}>
      <table ref={box}>
        <thead><tr><th aria-label={tr("Time of day", "Horário")} />{columns.map((c) => <th key={c} scope="col">{c}</th>)}</tr></thead>
        <tbody>{rows.map((r, i) => (
          <tr key={r}><th scope="row">{r}</th>{cells[i].map((c, j) => (
            <td key={j} aria-label={tip(i, j)} onPointerEnter={() => setOver(c && [i, j])}>
              {c ? <motion.i initial={{ scale: 0 }} animate={{ scale: seen ? 0.24 + 0.76 * Math.sqrt(c.count / most) : 0 }} transition={{ duration: 0.5, delay: (i + j) * 0.025, ease }}
                style={{ background: `color-mix(in srgb, var(--chart) ${Math.round(Math.min(100, Math.max(22, 61 + ((c.value - mean) / 0.3) * 39)))}%, var(--bubble))` }} /> : null}
            </td>
          ))}</tr>
        ))}</tbody>
      </table>
      <p role="status">{over ? tip(...over) : tr("Larger circle, more matches. Stronger color, better rating.", "Círculo maior, mais partidas. Cor mais forte, rating melhor.")}</p>
    </div>
  );
}

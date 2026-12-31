// The user's numbers in one page: every match Steam lists, with what only the demos of this PC tell and the totals of the account.
import { type ReactNode, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { ArrowDownToLine, ClockArrowRight, RefreshCw, X } from "lucide-react";
import { api, type Career, type MatchStats, type Past, watchShown, type WeaponStats } from "./api";
import { Bubbles, Columns, Evolution, Meter, Num, Ring, Spark } from "./charts";
import { Coach } from "./Coach";
import { MapTile } from "./Matches";
import { Button, Segmented, Select, useNotify, useTry } from "./ui";
import { locale, tr } from "./i18n";

type Sum = Omit<MatchStats, "name" | "map" | "date" | "score" | "premier" | "rating" | "swing">;

const num = (n: number, digits = 0) => (Number.isFinite(n) ? n : 0).toLocaleString(locale, { minimumFractionDigits: digits, maximumFractionDigits: digits });
const pct = (a: number, b: number, digits = 0) => (b ? `${num((100 * a) / b, digits)}%` : "–");
const ratio = (a: number, b: number) => a / Math.max(1, b);

function add(list: MatchStats[]): Sum {
  const out: Sum = {
    rounds: 0, kills: 0, deaths: 0, assists: 0, headshots: 0, damage: 0, utility: 0, flashed: 0, kast: 0, openings: 0, opening_deaths: 0, trades: 0,
    multi: [0, 0, 0, 0], clutches: 0, clutches_lost: 0, wallbangs: 0, smokes: 0, shots: 0, hits: 0, head_hits: 0, weapons: {},
  };
  for (const m of list) {
    for (const k of Object.keys(out) as (keyof Sum)[]) if (k !== "multi" && k !== "weapons") out[k] += m[k];
    m.multi.forEach((n, i) => { out.multi[i] += n; });
    for (const [name, w] of Object.entries(m.weapons)) {
      const to = (out.weapons[name] ??= { kills: 0, headshots: 0, damage: 0, shots: 0, hits: 0 });
      for (const k of Object.keys(to) as (keyof WeaponStats)[]) to[k] += w[k];
    }
  }
  return out;
}

/** CS2's own colors for the Premier rating. */
const tier = (n: number) => ["#b1c3d9", "#5e98d7", "#4b69ff", "#8847ff", "#d32ce6", "#eb4b4b", "#ffd700"][Math.min(6, Math.floor(n / 5000))];

const result = (m: { score: [number, number] }) => Math.sign(m.score[0] - m.score[1]);
const RESULT = { "1": [tr("W", "V"), tr("Win", "Vitória"), "won"], "0": [tr("D", "E"), tr("Draw", "Empate"), ""], "-1": [tr("L", "D"), tr("Loss", "Derrota"), "lost"] } as Record<string, [string, string, string]>; // the last one is the class

const Cell = ({ label, value, note }: { label: string; value: string; note?: ReactNode }) => (
  <div className="stat"><dt>{label}</dt><dd>{value}</dd>{note && <small>{note}</small>}</div>
);
const Fact = ({ label, value, note }: { label: string; value: string; note: string }) => <div><dt>{label}<small>{note}</small></dt><dd>{value}</dd></div>;
const Block = ({ title, note, side, children }: { title: string; note?: string; side?: ReactNode; children: ReactNode }) => (
  <section className="stat-block"><header><div><h2>{title}</h2>{note && <small>{note}</small>}</div>{side}</header>{children}</section>
);

const tierText = (n: number) => `light-dark(color-mix(in oklab, ${tier(n)} var(--tier, 72%), #000), color-mix(in oklab, ${tier(n)} var(--tier, 72%), #fff))`;

/** HLTV's Rating 3.0. The demo gives it; without one it is worked out from the scoreboard, with weights fitted on the ten
    players of each demo of this PC (`rating_data` in rating.rs). Off by 0.11 a match on average, and by nothing over many. */
function rating3(m: Past) {
  if (m.rating) return m.rating;
  const n = Math.max(1, roundsOf(m)), k = m.kills / n;
  return Math.max(0, 0.762 + 0.777 * k + 0.433 * k * k - (0.708 * m.deaths) / n + (0.333 * m.assists) / n);
}
const rating = (list: Past[]) => total(list, (m) => rating3(m) * roundsOf(m)) / Math.max(1, total(list, roundsOf));
const total = <T,>(list: T[], of: (m: T) => number) => list.reduce((t, m) => t + of(m), 0);
const roundsOf = (m: Past) => m.score[0] + m.score[1];
const hours = (s: number) => (s < 3600 ? `${Math.round(s / 60)} min` : `${num(s / 3600)} h`);
const day = (ms: number) => new Date(ms).toLocaleDateString(locale);
const many = (n: number) => (n === 1 ? tr("1 match", "1 partida") : tr(`${num(n)} matches`, `${num(n)} partidas`));
const share = (list: Past[], r: number) => ratio(list.filter((m) => result(m) === r).length, list.length);
const headshots = (list: Past[]) => ratio(total(list, (m) => Math.round((m.kills * m.hs) / 100)), total(list, (m) => m.kills));
const perRound = (of: (m: Past) => number) => (list: Past[]) => total(list, of) / Math.max(1, total(list, roundsOf));
const each = (of: (m: Past) => number) => (list: Past[]) => ratio(total(list, of), list.length);

type Metric = { name: string; of: (list: Past[]) => number; say: (n: number) => string; single: boolean };
const dec = (digits: number) => (n: number) => num(n, digits), part = (n: number) => `${num(100 * n)}%`;
const METRICS = {
  rating: { name: "Rating 3.0", of: rating, say: dec(2), single: true },
  kd: { name: "K/D", of: (l) => ratio(total(l, (m) => m.kills), total(l, (m) => m.deaths)), say: dec(2), single: true },
  kills: { name: "Kills", of: each((m) => m.kills), say: dec(0), single: true },
  hs: { name: "Headshots", of: headshots, say: part, single: true },
  wins: { name: tr("Wins", "Vitórias"), of: (l) => share(l, 1), say: part, single: false },
} satisfies Record<string, Metric>;

const SPANS: [string, string][] = [["all", tr("All time", "Todo o período")], ["7", tr("Last 7 days", "Últimos 7 dias")], ["30", tr("Last 30 days", "Últimos 30 dias")], ["90", tr("Last 90 days", "Últimos 90 dias")], ["20m", tr("Last 20 matches", "Últimas 20 partidas")]];
const MODES: [string, string][] = [["all", tr("All modes", "Todos os modos")], ["premier", "Premier"], ["comp", tr("Competitive", "Competitivo")]];
const WEEK = [tr("Mon", "Seg"), tr("Tue", "Ter"), tr("Wed", "Qua"), tr("Thu", "Qui"), tr("Fri", "Sex"), tr("Sat", "Sáb"), tr("Sun", "Dom")], DAYS = [tr("Monday", "Segunda"), tr("Tuesday", "Terça"), tr("Wednesday", "Quarta"), tr("Thursday", "Quinta"), tr("Friday", "Sexta"), tr("Saturday", "Sábado"), tr("Sunday", "Domingo")], TIMES = [tr("Night", "Madrugada"), tr("Morning", "Manhã"), tr("Afternoon", "Tarde"), tr("Evening", "Noite")];

/** The last matches against all the ones shown. `less`: lower is better. */
function Recent({ list, of, say, less }: { list: Past[]; of: (l: Past[]) => number; say: (n: number) => string; less?: boolean }) {
  if (list.length < 40) return null;
  const now = of(list.slice(-20)), before = of(list), up = now > before;
  if (say(now) === say(before)) return <>{say(now)} {tr("in the last 20", "nas últimas 20")}</>;
  return <><b className={up !== !!less ? "good" : ""}>{up ? "▲" : "▼"} {say(now)}</b> {tr("in the last 20", "nas últimas 20")}</>;
}

function Cards({ list, premier }: { list: Past[]; premier: { rating: number; wins: number } | null }) {
  const [at, setAt] = useState<number | null>(null);
  const first = Math.min(9, Math.max(0, list.length - 2)); // a trend of one or two matches says nothing
  const rolling = list.map((_, i) => list.slice(Math.max(0, i - 19), i + 1)).slice(first);
  const over = at !== null && at < rolling.length ? at : null, shown = over === null ? list : rolling[over];
  const next = premier && Math.min(35000, (Math.floor(premier.rating / 5000) + 1) * 5000);
  return (
    <div className="trio">
      <section className="tile">
        <h2>{premier ? "Premier" : "K/D"}</h2>
        {premier && next ? <>
          <Ring parts={[{ share: premier.rating >= 30000 ? 1 : (premier.rating % 5000) / 5000, color: tier(premier.rating) }]} label={`Premier ${num(premier.rating)}`}>
            <strong style={{ color: tierText(premier.rating) }}><Num value={premier.rating} format={dec(0)} /></strong><small>{num(premier.wins)} {tr("wins", "vitórias")}</small>
          </Ring>
          <p>{premier.rating >= 30000 ? tr("Highest tier", "Faixa mais alta") : tr(`${num(next - premier.rating)} to go to ${num(next)}`, `Faltam ${num(next - premier.rating)} para ${num(next)}`)}</p>
        </> : <strong><Num value={METRICS.kd.of(list)} format={dec(2)} /></strong>}
      </section>
      <section className="tile main">
        <h2>Rating 3.0</h2>
        <strong>{over === null ? <Num value={rating(list)} format={dec(2)} /> : num(rating(shown), 2)}</strong>
        <dl className="under">
          <div><dd>{num(METRICS.kd.of(shown), 2)}</dd><dt>K/D</dt></div>
          <div><dd>{num(perRound((m) => m.kills)(shown), 2)}</dd><dt>{tr("Kills per round", "Kills por round")}</dt></div>
          <div><dd>{part(headshots(shown))}</dd><dt>Headshots</dt></div>
        </dl>
        <p className="recent">{over === null ? <Recent list={list} of={rating} say={dec(2)} /> : tr(`20 matches up to ${day(list[first + over].date)}`, `20 partidas até ${day(list[first + over].date)}`)}</p>
        <Spark values={rolling.map(rating)} at={over} setAt={setAt} />
      </section>
      <section className="tile">
        <h2>{tr("Wins", "Vitórias")}</h2>
        <Ring parts={[{ share: share(list, 1), color: "var(--chart)" }, { share: share(list, 0), color: "var(--mute)" }]} label={tr(`${part(share(list, 1))} wins`, `${part(share(list, 1))} de vitórias`)}>
          <strong><Num value={share(list, 1)} format={part} /></strong>
          <small>{num(list.filter((m) => result(m) === 1).length)} {tr("of", "de")} {num(list.length)}</small>
        </Ring>
        <div className="form" aria-label={tr("Last 5 matches, most recent first", "Últimas 5 partidas, da mais recente para a mais antiga")}>
          <span title={tr("Most recent first", "Da mais recente para a mais antiga")}><ClockArrowRight size={16} aria-hidden /></span>
          {list.slice(-5).reverse().map((m) => <b key={m.date} className={RESULT[result(m)][2]} title={`${m.map}, ${m.score.join(" : ")}`} aria-label={RESULT[result(m)][1]}>{RESULT[result(m)][0]}</b>)}
        </div>
      </section>
    </div>
  );
}

function Over({ list }: { list: Past[] }) {
  const [id, setId] = useState<keyof typeof METRICS>("rating");
  const metric: Metric = METRICS[id];
  const line = list.map((_, i) => (i < Math.min(9, list.length - 1) ? null : metric.of(list.slice(Math.max(0, i - 19), i + 1))));
  const base = id === "rating" ? 1 : metric.of(list);
  return (
    <Block title={tr("Progress", "Evolução")} side={<Segmented label="O que mostrar" value={id} set={setId} options={Object.entries(METRICS).map(([k, m]) => [k as keyof typeof METRICS, m.name])} />}>
      <div className="panel">
        <Evolution label={tr(`${metric.name} match by match`, `${metric.name} partida a partida`)} dots={metric.single ? list.map((m) => metric.of([m])) : null} line={line} base={base} dates={list.map((m) => m.date)} format={metric.say}
          baseLabel={id === "rating" ? tr("1.00, the HLTV average", "1,00, a média da HLTV") : tr(`Your average, ${metric.say(base)}`, `Sua média, ${metric.say(base)}`)} tip={(i) => {
            const m = list[i];
            return <>
              <strong>{m.map} <b className={`score ${RESULT[result(m)][2]}`}>{m.score.join(" : ")}</b></strong>
              <span>{m.kills} / {m.deaths} / {m.assists} · {day(m.date)}</span>
              {metric.single && <span>{metric.name} <b>{metric.say(metric.of([m]))}</b>{id === "rating" && !m.rating && tr(" estimated", " estimado")}</span>}
              {line[i] !== null && <span>{tr("Last 20", "Últimas 20")} <b>{metric.say(line[i]!)}</b></span>}
            </>;
          }} />
      </div>
    </Block>
  );
}

function Spread({ list }: { list: Past[] }) {
  const STEP = 0.25, last = 8; // the last column takes everything above
  const counts = Array.from({ length: last + 1 }, () => 0);
  for (const m of list) counts[Math.min(last, Math.floor(rating([m]) / STEP + 1e-9))]++;
  return (
    <Block title={tr("Rating per match", "Rating por partida")} note={tr(`${part(ratio(total(counts.slice(4), (c) => c), list.length))} of the matches at 1.00 or more, highlighted`, `${part(ratio(total(counts.slice(4), (c) => c), list.length))} das partidas em 1,00 ou mais, em destaque`)}>
      <div className="panel">
        <Columns label={tr("Matches by rating", "Partidas por faixa de rating")} list={counts.map((value, i) => {
          const from = num(i * STEP, 2), name = i === last ? `${from}+` : from;
          return { name, value, strong: i >= 4, tip: `${i === last ? tr(`Rating ${from} or more`, `Rating ${from} ou mais`) : tr(`Rating from ${from} to ${num((i + 1) * STEP, 2)}`, `Rating de ${from} a ${num((i + 1) * STEP, 2)}`)}: ${many(value)}` };
        })} />
      </div>
    </Block>
  );
}

function When({ list }: { list: Past[] }) {
  const cells = TIMES.map((_, t) => WEEK.map((_, d) => {
    const l = list.filter((m) => { const at = new Date(m.date); return Math.floor(at.getHours() / 6) === t && (at.getDay() + 6) % 7 === d; });
    return l.length ? { value: rating(l), count: l.length } : null;
  }));
  const tip = (t: number, d: number) => {
    const c = cells[t][d];
    return `${DAYS[d]}, ${[tr("at night", "de madrugada"), tr("in the morning", "de manhã"), tr("in the afternoon", "à tarde"), tr("in the evening", "à noite")][t]}: ${c ? tr(`rating ${num(c.value, 2)} in ${many(c.count)}`, `rating ${num(c.value, 2)} em ${many(c.count)}`) : tr("no matches", "nenhuma partida")}`;
  };
  // a good day of two matches is luck
  const best = cells.flatMap((row, t) => row.map((c, d) => ({ t, d, c }))).filter(({ c }) => c && c.count >= 8).sort((a, b) => b.c!.value - a.c!.value)[0];
  return (
    <Block title={tr("When you play best", "Quando você joga melhor")} note={best ? tip(best.t, best.d) : tr("Rating by day and time", "Rating por dia e horário")}>
      <div className="panel"><Bubbles rows={TIMES} columns={WEEK} cells={cells} tip={tip} /></div>
    </Block>
  );
}

function Maps({ list, map, choose }: { list: Past[]; map: string; choose: (m: string) => void }) {
  const maps = [...new Set(list.map((m) => m.map))].map((name) => ({ name, l: list.filter((m) => m.map === name) })).sort((a, b) => b.l.length - a.l.length);
  return (
    <Block title={tr("Maps", "Mapas")} note={tr("Choose a map to see the page for it alone", "Escolha um mapa para ver a página só com ele")}>
      <div className="map-cards">
        {maps.map(({ name, l }) => (
          <button key={name} type="button" aria-pressed={map === name} onClick={() => choose(map === name ? "all" : name)}>
            <MapTile map={name} />
            <span><strong>{name}</strong><small>{many(l.length)}</small></span>
            <Meter share={share(l, 1)} />
            <span><b>{part(share(l, 1))}<small> {tr("wins", "vitórias")}</small></b><b><small>rating </small>{num(rating(l), 2)}</b></span>
          </button>
        ))}
      </div>
    </Block>
  );
}

function Weapons({ career }: { career: Career }) {
  const guns = Object.entries(career.weapons).sort((a, b) => b[1].kills - a[1].kills).slice(0, 10), top = guns[0]?.[1].kills;
  return !!top && (
    <Block title={tr("Weapons", "Armas")} note={tr("Your whole account, with every mode since CS:GO. The filters do not change these numbers", "Toda a sua conta, com todos os modos desde o CS:GO. Os filtros não mudam estes números")}>
      <div className="board">
        <div className="board-head"><span>{tr("Weapon", "Arma")}</span><span>Kills</span><span /><span>{tr("Accuracy", "Precisão")}</span></div>
        {/* fewer hits than kills: Steam lost part of them */}
        {guns.map(([name, w]) => <div key={name}><span>{name}</span><Meter share={w.kills / top} /><b>{num(w.kills)}</b><span>{w.hits < w.kills ? "–" : pct(w.hits, w.shots)}</span></div>)}
      </div>
    </Block>
  );
}

function Numbers({ list }: { list: Past[] }) {
  const most = list.reduce((a, b) => (b.kills > a.kills ? b : a)), best = list.reduce((a, b) => (rating([b]) > rating([a]) ? b : a));
  const seconds = total(list, (m) => m.seconds), twenty = list.filter((m) => m.kills >= 20).length;
  let run = 0, streak = 0;
  for (const m of list) { run = result(m) > 0 ? run + 1 : 0; streak = Math.max(streak, run); }
  const cell = (label: string, of: (l: Past[]) => number, say: (n: number) => string, less?: boolean) => <Cell label={label} value={say(of(list))} note={<Recent list={list} of={of} say={say} less={less} />} />;
  return (
    <Block title={tr("Numbers", "Números")}>
      <dl className="stats">
        {cell("K/D", METRICS.kd.of, dec(2))}
        {cell(tr("Kills per round", "Kills por round"), perRound((m) => m.kills), dec(2))}
        {cell(tr("Deaths per round", "Mortes por round"), perRound((m) => m.deaths), dec(2), true)}
        {cell("Headshots", headshots, part)}
        {cell(tr("Kills per match", "Kills por partida"), each((m) => m.kills), dec(1))}
        {cell(tr("Assists per match", "Assistências por partida"), each((m) => m.assists), dec(1))}
        {cell(tr("MVPs per match", "MVPs por partida"), each((m) => m.mvps), dec(1))}
        <Cell label={tr("Matches with 20 kills or more", "Partidas com 20 kills ou mais")} value={num(twenty)} note={tr(`${part(ratio(twenty, list.length))} of all`, `${part(ratio(twenty, list.length))} do total`)} />
        <Cell label={tr("Most kills", "Recorde de kills")} value={num(most.kills)} note={`${most.map}, ${most.score.join(" : ")}, ${day(most.date)}`} />
        <Cell label={tr("Best rating", "Melhor rating")} value={num(rating([best]), 2)} note={`${best.map}, ${best.score.join(" : ")}, ${day(best.date)}`} />
        <Cell label={tr("Longest winning streak", "Maior sequência de vitórias")} value={num(streak)} />
        <Cell label={tr("Time in matches", "Tempo em partidas")} value={seconds ? hours(seconds) : "–"} note={seconds ? tr(`${hours(ratio(seconds, list.length))} per match`, `${hours(ratio(seconds, list.length))} por partida`) : undefined} />
      </dl>
    </Block>
  );
}

/** What only a demo tells: damage, trades, clutches. */
function Deep({ list, of, side }: { list: MatchStats[]; of: number; side: ReactNode }) {
  const s = add(list), swing = total(list, (m) => m.swing * m.rounds) / Math.max(1, s.rounds);
  return (
    <Block title={tr("Impact", "Impacto")} note={list.length ? tr(`From the ${num(list.length)} demos on this PC, among the ${many(of)} of the filter. Steam does not give these numbers`, `Das ${num(list.length)} demos deste PC, entre as ${many(of)} do filtro. A Steam não informa estes números`) : tr("These numbers exist only in the demos, and no match of the filter has one on this PC", "Estes números só existem nas demos, e nenhuma partida do filtro tem demo neste PC")} side={side}>
      {!!list.length && (
        <dl className="facts">
          <Fact label="Round Swing" note={tr("How much you changed the chance of winning each round", "Quanto você mudou a chance de vencer cada round")} value={`${swing > 0 ? "+" : ""}${num(swing, 1)}%`} />
          <Fact label={tr("Opening duels", "Duelos de abertura")} note={tr(`${num(s.openings)} first kills`, `${num(s.openings)} primeiras kills`)} value={pct(s.openings, s.openings + s.opening_deaths)} />
          <Fact label={tr("Damage per round", "Dano por round")} note="ADR" value={num(ratio(s.damage, s.rounds), 1)} />
          <Fact label="Clutches" note={tr(`${num(s.clutches)} of ${num(s.clutches + s.clutches_lost)}`, `${num(s.clutches)} de ${num(s.clutches + s.clutches_lost)}`)} value={pct(s.clutches, s.clutches + s.clutches_lost)} />
          <Fact label="KAST" note={tr("Rounds you contributed to", "Rounds em que você contribuiu")} value={pct(s.kast, s.rounds, 1)} />
          <Fact label={tr("Trades", "Trocas")} note={tr("Avenged a teammate within 5 s", "Vingou um aliado em até 5 s")} value={num(s.trades)} />
          <Fact label={tr("Accuracy", "Precisão")} note={tr("Shots that hit", "Tiros que acertaram")} value={pct(s.hits, s.shots, 1)} />
          <Fact label={tr("Rounds with several kills", "Rounds com várias kills")} note="2K, 3K, 4K, Ace" value={s.multi.map((n) => num(n)).join(" · ")} />
        </dl>
      )}
    </Block>
  );
}

function List({ list }: { list: Past[] }) {
  const [shown, setShown] = useState(10);
  return (
    <div className="stat-tables past">
      <Block title={tr("Matches", "Partidas")}>
        <table>
          <thead><tr><th>{tr("Map", "Mapa")}</th><th>{tr("Score", "Placar")}</th><th>K / D / A</th><th>HS</th><th>Rating</th><th>{tr("Date", "Data")}</th></tr></thead>
          <tbody>{list.slice().reverse().slice(0, shown).map((m) => (
            <tr key={m.date}>
              <td><span className="map-cell"><MapTile map={m.map} />{m.map}<small>{m.premier ? "Premier" : tr("Competitive", "Competitivo")}</small></span></td>
              <td><b className={`score ${RESULT[result(m)][2]}`} title={RESULT[result(m)][1]}>{m.score.join(" : ")}</b></td>
              <td>{m.kills} / {m.deaths} / {m.assists}</td><td>{m.hs}%</td><td>{num(rating([m]), 2)}</td><td>{day(m.date)}</td>
            </tr>
          ))}</tbody>
        </table>
        {list.length > shown && <Button className="more" onClick={() => setShown(shown + 50)}>{tr("Show more", "Mostrar mais")}</Button>}
      </Block>
    </div>
  );
}

/** Steam's page, and the last matches it does not list yet. */
const listed = (k: Awaited<ReturnType<typeof api.stats>> | null) => [...(k?.history ?? []), ...(k?.recent ?? []).filter((r) => !k!.history.some((m) => m.date === r.date))];

/** The demo of a match: Steam and the demo may disagree on when it started. */
type Played = { date: number; map: string; score: [number, number]; deaths: number };
const same = (a: Played, b: Played) => a.map === b.map && a.score.join() === b.score.join() && a.deaths === b.deaths && Math.abs(a.date - b.date) < 3 * 3600e3;
const fromDemo = (m: MatchStats): Past => ({
  date: m.date, premier: !!m.premier, map: m.map, score: m.score, kills: m.kills, assists: m.assists, deaths: m.deaths, mvps: 0, hs: Math.round(100 * ratio(m.headshots, m.kills)), seconds: 0, rating: m.rating,
});

export function Stats({ matches }: { matches?: () => void }) {
  const [known, setKnown] = useState<Awaited<ReturnType<typeof api.stats>> | null>(null);
  const [problem, setProblem] = useState("");
  const [work, setWork] = useState("");
  const [reading, setReading] = useState("");
  const [waiting, setWaiting] = useState<string[]>([]); // in the history, not downloaded
  const [mode, setMode] = useState("all");
  const [map, setMap] = useState("all");
  const [span, setSpan] = useState("all");
  const here = useRef(true), counting = useRef(false);
  const attempt = useTry(), notify = useNotify();

  /** Counts the demos that are new. A damaged one is skipped. */
  const load = async () => {
    const first = await api.stats();
    if (here.current) setKnown(first);
    if (matches && !counting.current) {
      counting.current = true;
      void count(first.missing).catch((e) => { if (here.current) { setWork(""); setProblem(String(e)); } }).finally(() => { counting.current = false; });
    }
    return first;
  };
  const count = async (missing: string[]) => {
    for (const [i, path] of missing.entries()) {
      if (!here.current) return;
      setWork(tr(`Reading demo ${i + 1} of ${missing.length}…`, `Lendo a demo ${i + 1} de ${missing.length}…`));
      if (await api.addStats(path).then(() => true, () => false)) {
        const now = await api.stats();
        if (here.current) setKnown(now);
      }
    }
    const demos = await api.demos();
    if (here.current) { setWaiting(demos.filter((d) => !d.ready).map((d) => d.path)); setWork(""); }
  };
  useEffect(() => {
    here.current = true;
    load().catch((e) => { setProblem(String(e)); setKnown((k) => k ?? { career: null, premier: null, history: [], recent: [], matches: [], missing: [] }); setWork(""); });
    // What came while nobody was looking: the numbers on the page stay until the new ones are here.
    let first = true;
    const stop = watchShown((shown) => {
      if (shown && !first) void load().catch(() => {});
      first = false;
    });
    return () => { here.current = false; stop(); };
  }, []);

  const download = () => attempt(async () => {
    try {
      for (const [i, path] of waiting.entries()) {
        if (!here.current) return;
        setWork(tr(`Downloading demo ${i + 1} of ${waiting.length}…`, `Baixando a demo ${i + 1} de ${waiting.length}…`));
        await api.downloadDemo(path);
      }
    } finally {
      if (here.current) { setWork(""); await load(); }
    }
  });

  /** Steam's page, which asks for the sign-in the first time, and Valve's service: the last matches, their demos and the rating. */
  const sync = () => attempt(async () => {
    setReading(tr("Opening Steam…", "Abrindo a Steam…"));
    const off = listen<number>("history", ({ payload }) => setReading(tr(`Reading your matches… ${num(payload)}`, `Lendo suas partidas… ${num(payload)}`)));
    const before = listed(known).length;
    const done = await Promise.allSettled([api.refreshHistory(), api.refreshMatches()]);
    void off.then((f) => f());
    if (!here.current) return;
    setReading("");
    const more = listed(await load()).length - before;
    const found = more > 0 ? tr(more === 1 ? "1 new match added." : `${more} new matches added.`,
      more === 1 ? "1 partida nova adicionada." : `${more} partidas novas adicionadas.`) : "";
    const historyFailed = done[0].status === "rejected";
    const matchesFailed = done[1].status === "rejected";
    if (historyFailed || matchesFailed) {
      const message = historyFailed && matchesFailed ? tr("Couldn’t update matches.", "Não foi possível atualizar as partidas.")
        : historyFailed ? tr("Steam history update incomplete.", "A atualização do histórico da Steam ficou incompleta.")
        : tr("Couldn’t refresh recent matches.", "Não foi possível atualizar as partidas recentes.");
      notify({ text: [found, message, tr("Try again later.", "Tente novamente mais tarde.")].filter(Boolean).join(" "), kind: "error" });
    } else notify(found || tr("Matches are up to date.", "Suas partidas estão em dia."));
  });

  const demos = known?.matches ?? [], history = known?.history ?? [], all = listed(known);
  const every = [...all.map((m) => ({ ...m, rating: demos.find((d) => same(m, d))?.rating })), ...demos.filter((d) => !all.some((m) => same(m, d))).map(fromDemo)].sort((a, b) => a.date - b.date);
  const inMode = every.filter((m) => mode === "all" || m.premier === (mode === "premier"));
  const since = Date.now() - Number(span) * 864e5;
  const inSpan = (l: Past[]) => (span === "all" ? l : span === "20m" ? l.slice(-20) : l.filter((m) => m.date >= since));
  const list = inSpan(inMode.filter((m) => map === "all" || m.map === map));
  const maps = [...new Set(every.map((m) => m.map))].sort();
  const deep = demos.filter((d) => list.some((m) => same(m, d)));
  const exact = list.filter((m) => m.rating).length;
  const filtered = mode !== "all" || map !== "all" || span !== "all";
  const clear = () => { setMode("all"); setMap("all"); setSpan("all"); };

  return (
    <div className="page">
      <header className="page-head">
        <h1>Stats</h1>
        {!!every.length && (
          <div className="actions">
            {filtered && <Button look="plain" icon={<X size={15} />} onClick={clear}>{tr("Clear", "Limpar")}</Button>}
            <Select label={tr("Mode", "Modo")} value={mode} set={setMode} options={MODES} />
            <Select label={tr("Map", "Mapa")} value={map} set={setMap} options={[["all", tr("All maps", "Todos os mapas")], ...maps.map((m): [string, string] => [m, m])]} />
            <Select label={tr("Period", "Período")} value={span} set={setSpan} options={SPANS} />
          </div>
        )}
      </header>

      {!known && <div className="trio" aria-busy>{[0, 1, 2].map((i) => <div key={i} className="tile skeleton" />)}</div>}
      {known && !history.length && (
        <div className={every.length ? "invite" : "empty"}>
          <h2>{reading || tr("See all your matches", "Veja todas as suas partidas")}</h2>
          <p role="status">{reading ? tr("It may take a few minutes the first time.", "Pode levar alguns minutos na primeira vez.") : problem || tr("Steam keeps your account's Premier and Competitive history, even without the demos. Sign in once on its page for the app to read it. Your password does not go through the app.", "A Steam guarda o histórico de Premier e Competitivo da sua conta, mesmo sem as demos. Entre uma vez na página dela para o app ler. Sua senha não passa pelo app.")}</p>
          {!reading && <Button look="primary" onClick={sync}>{tr("Sign in to Steam", "Entrar na Steam")}</Button>}
        </div>
      )}
      {!!every.length && !list.length && <div className="empty"><h2>{tr("No matches with these filters", "Nenhuma partida com estes filtros")}</h2><Button onClick={clear}>{tr("Clear filters", "Limpar filtros")}</Button></div>}
      {!!list.length && <>
        <Cards list={list} premier={known!.premier} />
        {!!history.length && (
          <div className="stats-note">
            <small role="status">{reading || tr(`${many(list.length)}, from ${day(list[0].date)} to ${day(list.at(-1)!.date)}`, `${many(list.length)}, de ${day(list[0].date)} a ${day(list.at(-1)!.date)}`)}</small>
            {!reading && <Button look="plain" icon={<RefreshCw size={14} />} onClick={sync}>{tr("Look for new matches", "Buscar partidas novas")}</Button>}
          </div>
        )}
        <Over list={list} />
        <div className="pair"><Spread list={list} /><When list={list} /></div>
        <Coach />
        <Numbers list={list} />
        <Maps list={inSpan(inMode)} map={map} choose={setMap} />
        <Deep list={deep} of={list.length} side={work ? <small role="status">{work}</small>
          : waiting.length ? <Button look="plain" icon={<ArrowDownToLine size={15} />} title="Uns 250 MB cada" onClick={download}>{waiting.length === 1 ? "Baixar mais 1 demo" : `Baixar mais ${waiting.length} demos`}</Button>
          : demos.length || !matches ? null : <Button look="plain" onClick={matches}>{tr("See matches", "Ver partidas")}</Button>} />
        {known!.career && <Weapons career={known!.career} />}
        <List list={list} />
        <p className="note">Rating 3.0 {exact ? tr(`calculated in ${many(exact)} with a demo on this PC`, `calculado em ${many(exact)} com demo neste PC`) : ""}{exact && exact < list.length ? " e " : ""}{exact < list.length ? tr(`estimated in ${many(list.length - exact)}, from kills, deaths, assists and rounds`, `estimado em ${many(list.length - exact)}, por kills, mortes, assistências e rounds`) : ""}{tr(". HLTV does not publish the formula: this one follows what it explains and may differ a little from theirs.", ". A HLTV não divulga a fórmula: este cálculo segue o que ela explica e pode diferir um pouco do dela.")}</p>
      </>}
    </div>
  );
}

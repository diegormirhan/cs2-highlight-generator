import { invoke } from "@tauri-apps/api/core";
import { ArrowDown, ArrowUp, Equal, RotateCw } from "lucide-react";
import { useEffect, useState } from "react";
import { day, when } from "./api";
import { locale, tr } from "./i18n";
import { type Moment, MatchReport, type Tip, TipGroups, Trend } from "./MatchReport";
import { Button } from "./ui";

type Measure = { id: string; name: string; what: string; unit: "%" | "ms" | "°" | ""; better: "more" | "less"; mine: number | null; lobby: number | null;
  spread: [worst: number, best: number] | null; enough: boolean; missing?: number | null; line: { date: number; value: number }[] };
type Score = { id: "aim" | "duels"; value: number; low: number; high: number; matches: number };
type Coach = { matches: number; since: number; tips: Tip[]; measures: Measure[]; recent?: Measure[] | null; scores: Score[] };

const PRACTICE: Record<string, string> = {
  crosshair: tr("Before peeking, put the crosshair at head height on the next angle.", "Antes de abrir um ângulo, alinhe a mira à altura da cabeça onde o adversário pode aparecer."),
  damage_time: tr("Clear one angle at a time so you can fire as soon as you see the target.", "Abra um ângulo por vez. Deixe a mira pronta para disparar assim que o alvo aparecer."),
  accuracy: tr("Try short bursts and reset your aim between them.", "Use rajadas curtas e volte a alinhar a mira entre elas."),
  heads: tr("Keep your aim at head height as you move between corners.", "Mantenha a mira na altura da cabeça ao passar de uma esquina para outra."),
  spray: tr("Practice the first ten bullets against a wall, then repeat on moving targets.", "Treine as dez primeiras balas na parede e repita em alvos móveis."),
  stopping: tr("Practice stopping before the first bullet after each strafe.", "Treine sair da cobertura, frear e só então disparar a primeira bala."),
  openings: tr("Ask for a flash before taking the first duel.", "Peça uma flash antes de disputar o primeiro duelo."),
  trades: tr("Stay close enough to return fire as your teammate peeks.", "Acompanhe a entrada do colega para conseguir trocar a kill imediatamente."),
  lead: tr("Play in pairs with a numbers advantage and avoid solo peeks.", "Em vantagem numérica, jogue em dupla e evite abrir sozinho."),
};

function Scores({ data }: { data: Coach }) {
  const recent = data.recent ?? data.measures;
  // Use the middle half of the lobby as the unit, so degrees and milliseconds can be compared.
  const edge = (m: Measure) => ((m.mine! - m.lobby!) * (m.better === "more" ? 1 : -1)) /
    (Math.abs(m.spread![1] - m.spread![0]) || 1);
  const aim = recent.filter(m => AIM.includes(m.id) && place(m)).sort((a,b) => edge(b) - edge(a));
  const strength = aim.find(m => place(m)?.[0] === "up");
  const focus = aim.at(-1) !== strength ? aim.at(-1) : undefined;
  if (!data.scores?.length && !aim.length) return null;
  return <section className="co-scores">
    <h2>{tr("Recent form", "Desempenho recente")}</h2>
    {!!data.scores?.length && <>
      <p>{tr("Estimated percentile among players in up to 15 recent matches. 50 is the median. Only matches with enough data count.",
        "O percentil mostra sua posição entre os jogadores de até 15 partidas recentes. A mediana é 50. Só entram partidas com dados suficientes.")}</p>
      <div className="co-tips">{data.scores.map(s => <article key={s.id} className="panel">
        <h3>{s.id === "aim" ? tr("Aim", "Mira") : tr("Duels", "Duelos")}</h3>
        <strong>{s.value}</strong>
        <small>{s.id === "aim" ? tr("Accuracy, spray, headshots, stopping, crosshair placement and time to hit", "Precisão, spray, tiros na cabeça, parada, posição da mira e tempo até acertar")
          : tr("Kills and damage per round, direct fights and opening duels", "Kills e dano por round, confrontos diretos e primeiros duelos")}</small>
        <p>{tr(`Above roughly ${s.value}% of the players in this sample.`, `Acima de cerca de ${s.value}% dos jogadores desta amostra.`)}</p>
        <small>{tr(`${s.matches} matches · 90% estimate interval ${s.low}–${s.high}`, `${s.matches} partidas · Intervalo de 90% da estimativa entre ${s.low} e ${s.high}`)}</small>
      </article>)}</div>
    </>}
    {!!aim.length && <div className="co-brief panel">
      <h3>{tr("Your aim", "Sua mira")}</h3>
      {[strength, focus].map(m => m && <p key={m.id}>
        <strong>{m === strength ? tr("Strong point · ", "Ponto forte · ") : place(m)?.[0] === "up" ? tr("Refine · ","Para refinar · ") : tr("Training focus · ", "Foco de treino · ")}{m.name}</strong>
        {" · "}{show(m,m.mine!)} {tr("vs. a median of ","contra uma mediana de ")}{show(m,m.lobby!)}. {PRACTICE[m.id]}
      </p>)}
      {strength && aim.every(m => place(m)?.[0] === "up") && aim.length > 1 && <p>{tr("All comparable aim metrics are above the median. Keep them consistent across matches.", "Todas as métricas de mira comparáveis estão acima da mediana. Tente manter essa regularidade de uma partida para outra.")}</p>}
    </div>}
  </section>;
}

/** These go along with how well one plays, as measured in the matches; the others are only numbers to follow. */
const AIM = ["crosshair", "damage_time", "accuracy", "heads", "spray", "stopping"];
const TELL = [...AIM, "openings", "trades", "lead"];

function show(m: Measure, v: number) {
  const digits = m.unit === "°" || m.id === "he" ? 1 : m.unit || m.id === "unused" ? 0 : 2;
  const n = v.toLocaleString(locale, { minimumFractionDigits: digits, maximumFractionDigits: digits });
  return m.id === "unused" ? "$" + n : n + (m.unit === "ms" ? " ms" : m.unit);
}

/** Where I am among the others, with the best always at the right. */
function place(m: Measure): ["up" | "same" | "down", string] | null {
  if (!m.enough || m.mine == null || m.lobby == null || !m.spread) return null;
  const sign = m.better === "more" ? 1 : -1;
  const [mine, middle, worst, best] = [m.mine, m.lobby, ...m.spread].map((v) => v * sign);
  if (mine > best) return ["up", tr("Among the best", "Entre os melhores")];
  if (mine < worst) return ["down", tr("Behind most", "Atrás da maioria")];
  if (Math.abs(mine - middle) <= (best - worst) * 0.1) return ["same", tr("Like the others", "Igual aos outros")];
  return mine > middle ? ["up", tr("Better than most", "Melhor que a maioria")] : ["down", tr("A little behind", "Um pouco atrás")];
}

function Row({ m }: { m: Measure }) {
  const line = m.line.slice(-10), sign = m.better === "more" ? 1 : -1; // up is always better
  const where = place(m), Icon = where && { up: ArrowUp, same: Equal, down: ArrowDown }[where[0]];
  return <article className="co-measure">
    <div><h3>{m.name}</h3>{m.what && <p>{m.what}</p>}
      <small>{m.better === "more" ? tr("Higher is better","Quanto maior, melhor") : tr("Lower is better","Quanto menor, melhor")}</small>
      {where && PRACTICE[m.id] && <p className="co-drill">{PRACTICE[m.id]}</p>}</div>
    {!m.enough || m.mine == null ? <small>{m.missing === 1 ? tr("Needs 1 more play to compare", "Falta 1 lance para comparar") : m.missing ? tr(`Needs ${m.missing} more plays to compare`, `Faltam ${m.missing} lances para comparar`) : tr("Too few plays", "Poucos lances")}</small> : <>
      <div>
        <div className="co-now"><strong>{show(m, m.mine)}</strong>{where && Icon && <span className={where[0]}><Icon size={14} strokeWidth={2.5} aria-hidden />{where[1]}</span>}</div>
        {m.lobby != null && <small>{tr("Other players’ median", "Mediana dos outros jogadores")} · {show(m, m.lobby)}</small>}
        {m.spread && <small>{tr("Middle 50%", "Metade dos jogadores fica entre")} · {show(m,Math.min(...m.spread))} – {show(m,Math.max(...m.spread))}</small>}
      </div>
      {line.length > 1 ? <div><div className="co-chart-label"><small>{tr("Latest", "Última")} · {show(m,line.at(-1)!.value)}</small>
        {m.lobby != null && <small>{tr("Median","Mediana")} · {show(m,m.lobby)}</small>}</div><Trend values={line.map((v, i) => [i, v.value * sign])} base={m.lobby == null ? undefined : m.lobby * sign} label={tr(`${m.name}, last ${line.length} matches`, `${m.name}, últimas ${line.length} partidas`)} pointLabel={(i) => when(line[i].date) + " · " + show(m, line[i].value)} />
        <div className="co-chart-label"><small>{day(line[0].date)}</small><small>{day(line.at(-1)!.date)}</small></div></div> : <span />}
    </>}
  </article>;
}

export function Coach({ matches }: { matches: () => void }) {
  const [data, setData] = useState<Coach>();
  const [error, setError] = useState("");
  const [count, reload] = useState(0);
  const [focus, setFocus] = useState<Moment>();
  useEffect(() => {
    let live = true;
    invoke<Coach>("coach").then((v) => live && setData(v), (e) => live && setError(String(e)));
    return () => { live = false; };
  }, [count]);
  const loading = !data && !error;
  const see = (m: Moment) => (m.match != null ? setFocus(m) : matches());
  const [tell, rest] = [true, false].map((yes) => data?.measures.filter((m) => TELL.includes(m.id) === yes) ?? []);
  if (focus) return <MatchReport focus={focus} close={() => setFocus(undefined)} />;
  return <div className="page mr-coach">
    <header className="page-head">
      <div><h1>{tr("Analysis", "Análise")}</h1>
        {!!data?.matches && <small>{data.matches} {data.matches === 1 ? tr("match since", "partida desde") : tr("matches since", "partidas desde")} {day(data.since)}</small>}</div>
      <Button disabled={loading} icon={<RotateCw size={15} />} onClick={() => { setData(undefined); setError(""); reload(count + 1); }}>{tr("Refresh", "Atualizar")}</Button>
    </header>
    {loading && <p role="status">{tr("Analyzing matches…", "Analisando partidas…")}</p>}
    {error && <p role="alert">{error}</p>}
    {data && (data.matches > 0 ? <>
      <Scores data={data} />
      <TipGroups tips={data.tips} see={see} />
      {tell.length > 0 && <>
        <h2>{tr("Your full history", "Seu histórico completo")}</h2>
        <p>{tr("Each dot is one of your last 10 matches with data. Higher points mean better play, even when a lower value is better. The dashed line marks the other players’ median across your history.",
          "Cada ponto representa uma partida, da mais antiga à mais recente, até as últimas 10 com dados. Quanto mais alto o ponto, melhor o desempenho, mesmo quando o objetivo é diminuir o tempo ou o ângulo. A linha pontilhada marca a mediana dos outros jogadores em todo o histórico.")}</p>
        {(["down","up","same"] as const).map(group => {
          const rows = tell.filter(m => (place(m)?.[0] ?? "same") === group);
          return rows.length > 0 && <section className="mr-measures" key={group}>
            <h2>{group === "down" ? tr("Needs improvement","Precisa melhorar") : group === "up" ? tr("Great","Ótimo") : tr("Near the median or not enough data","Perto da mediana ou sem dados suficientes")}</h2>
            {rows.map(m => <Row key={m.id} m={m}/>)}
          </section>;
        })}
      </>}
      {rest.length > 0 && <details className="co-rest"><summary>{tr(`Only to follow · ${rest.length}`, `Outras métricas · ${rest.length}`)}</summary>
        <p>{tr("In your matches, these did not go along with playing better or worse.", "Estas métricas dão contexto à partida. Sozinhas, elas não indicam se você jogou bem ou mal.")}</p>
        <div className="mr-measures">{rest.map((m) => <Row key={m.id} m={m} />)}</div></details>}
    </> : <div className="empty"><h2>{tr("No matches analyzed yet", "Nenhuma partida analisada")}</h2>
      <p>{tr("Download a match and open its report.", "Baixe uma partida e abra o painel dela.")}</p>
      <Button onClick={matches}>{tr("See matches", "Ver partidas")}</Button></div>)}
  </div>;
}

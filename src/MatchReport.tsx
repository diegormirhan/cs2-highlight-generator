import { invoke } from "@tauri-apps/api/core";
import { ChevronLeft, CircleCheck, Crosshair, Handshake, Play, Skull, Star, Target, TrendingUp } from "lucide-react";
import { MapTile } from "./Matches";
import { useEffect, useState, type ReactNode } from "react";
import { type Demo, mmss, when } from "./api";
import { locale, tr } from "./i18n";
import { Rounds } from "./RoundReplay";
import { Button, Segmented } from "./ui";
import "./report.css";

export type Report = {
  full: boolean;
  can_download: boolean;
  map: string; date: number; premier: boolean | null; score: [number, number];
  me: string | null;
  mine: { kills: number; deaths: number; assists: number; mvps: number; hs: number; seconds: number } | null;
  players: Player[]; rounds: RoundReport[];
  duels: { id: string; kills: number; deaths: number }[];
  weapons: { weapon: string; name: string; kills: number; shots: number; hits: number; heads: number; damage: number }[];
  body: { head: number; chest: number; stomach: number; arms: number; legs: number } | null;
  nades: { round: number; t: number; burst: number; gone: number | null; kind: "smoke"|"flash"|"he"|"molotov"|"decoy"; by: string; from: [number, number, number]; to: [number, number, number]; enemies: number; mates: number; blind: number; damage: number }[];
  radar: { image: string; x: number; y: number; scale: number; lower: [image: string, top: number] | null } | null;
  tips: Tip[];
};
type Player = { id: string; name: string; mine: boolean; me: boolean; kills: number; deaths: number; assists: number | null; adr: number; hs: number | null; kast: number; rating: number; swing: number;
  opening: [number, number]; trades: number; traded: number; clutches: [number, number]; multi: [number, number, number, number];
  utility: number; flashed: number; blind: number; unused: number };
export type RoundReport = { n: number; side: "T"|"CT"; won: boolean; reason: "elimination"|"bomb"|"defuse"|"time"|null; equip: [number, number]; buy: ["pistol"|"eco"|"force"|"full", "pistol"|"eco"|"force"|"full"];
  seconds: number; plant: number | null; bomb: [number, number] | null; clutch: { by: string; against: number; won: boolean } | null;
  /** Second, x, y, z, where they look (degrees) and health, 4 times a second until they die. */
  paths: { id: string; at: [number, number, number, number, number, number][] }[];
  chance: [number, number][];
  kills: { t: number; tick: number; by: string | null; victim: string; assist: string | null; weapon: string; head: boolean; wall: boolean; smoke: boolean; blind: boolean; opening: boolean; trade: boolean; swing: number; from: [number, number] | null; at: [number, number] | null; z?: number | null }[] };
type Tip = { id: string; kind: "fix" | "keep"; title: string; text: string; count: number; cost: number | null;
  value: string; usual: string | null; moments: { match?: number; round: number; tick: number; t: number; note: string }[] };

export type { Tip };
export type Moment = Tip["moments"][number];
const missing = tr("No data", "Sem dados");
export const fmt = (x: number | null, unit = "", digits = 1) =>
  x == null ? missing : x.toLocaleString(locale, { maximumFractionDigits: digits }) + unit;
export const player = (r: Report, id: string | null) => r.players.find(p => p.id === id)?.name ?? id ?? tr("World", "Ambiente");

/** A line of values, with a point for each. `base`: the value to compare them with. */
export function Trend({ values, base, label, pointLabel }: { values: [number, number][]; base?: number; label: string; pointLabel: (i: number) => string }) {
  if (!values.length) return null;
  const [start, end] = [values[0][0], values.at(-1)![0]];
  const all = values.map((v) => v[1]).concat(base ?? []), low = Math.min(...all), high = Math.max(...all);
  const x = (v: number) => (100 * (v - start)) / (end - start || 1), y = (v: number) => (high === low ? 50 : 100 - (100 * (v - low)) / (high - low));
  return <div className="mr-trend" role="img" aria-label={label}>
    <svg viewBox="0 0 100 100" preserveAspectRatio="none" aria-hidden>
      {base != null && <path d={`M0 ${y(base)}H100`} stroke="var(--text-2)" strokeDasharray="4 4" />}
      <polyline fill="none" stroke="var(--chart)" strokeWidth={2} points={values.map(([t, v]) => x(t) + "," + y(v)).join(" ")} />
    </svg>
    {values.map(([t, v], i) => <i key={i} style={{ left: x(t) + "%", top: y(v) + "%" }} title={pointLabel(i)} />)}
  </div>;
}

/** The names of the two groups, in a match and in the Analysis tab. */
export const GROUPS = { fix: tr("Needs improvement", "Precisa melhorar"), keep: tr("Great", "Ótimo") };

/** The plays behind a tip, each opening the replay of its round. */
export function Plays({ moments, see }: { moments: Moment[]; see: (m: Moment) => void }) {
  if (!moments.length) return null;
  return <details><summary>{moments.length === 1 ? tr("See the play", "Ver o lance") : tr(`See ${moments.length} plays`, `Ver ${moments.length} lances`)}</summary>
    {moments.map((m, i) => <button key={i} className="mr-event" onClick={() => see(m)}>
      <Play size={14}/><strong>R{m.round} · {mmss(m.t)}</strong><span>{m.match && when(m.match)} {m.note}</span>
    </button>)}</details>;
}

function Tips({ tips, see }: { tips: Tip[]; see: (m: Moment) => void }) {
  return <>{tips.map(tip => <article className="panel" key={tip.id}>
    <small>{tip.value}
      {tip.usual != null && " · " + tr("Your usual ", "Seu normal ") + tip.usual}
      {tip.cost != null && tr(" · Cost you about ", " · Custou cerca de ") + fmt(tip.cost) + (tip.cost === 1 ? " round" : " rounds")}</small>
    <h3>{tip.title}</h3><p>{tip.text}</p>
    <Plays moments={tip.moments} see={see} />
  </article>)}</>;
}

function TipGroups({ tips, see }: { tips: Tip[]; see: (m: Moment) => void }) {
  return <div className="mr-tips">
    {(["fix", "keep"] as const).map(kind => {
      const list = tips.filter(tip => tip.kind === kind);
      return <section key={kind} className={kind}>
        <h2>{kind === "fix" ? <TrendingUp size={18}/> : <CircleCheck size={18}/>}
          {GROUPS[kind]}
          <small>{list.length}</small>
        </h2>
        {list.length ? <Tips tips={list} see={see}/> : <p>{kind === "fix" ? tr("Nothing here was clearly worse than the other players and cost you rounds.", "Nada aqui foi claramente pior que os outros jogadores a ponto de custar rounds.")
          : tr("No plays here clearly better than the other players’.", "Nenhum lance aqui foi claramente melhor que os dos outros jogadores.")}</p>}
      </section>;
    })}
  </div>;
}

/** A column is its name, or the name and what it means. */
type Column = string | [name: string, meaning: string];
function Table({ title, columns, rows, marked, team }: { title: string; columns: Column[]; rows: ReactNode[][]; marked?: number; team?: boolean }) {
  if (!rows.length) return null;
  return <section className="panel"><h3>{team != null && <i className={team ? "ally" : "enemy"} />}{title}</h3>
    <div className="mr-scroll"><table aria-label={title}>
      <thead><tr>{columns.map((c,i) => <th key={i} scope="col" title={Array.isArray(c) ? c[1] : undefined}>{Array.isArray(c) ? c[0] : c}</th>)}</tr></thead>
      <tbody>{rows.map((row,i) => <tr key={i} className={i === marked ? "mr-me" : undefined}>
        {row.map((v,j) => <td key={j} title={!j && typeof v === "string" ? v : undefined}>{v ?? missing}</td>)}</tr>)}</tbody>
    </table></div>
  </section>;
}

/** With the same decimals all along a column. */
const even = (x: number | null, unit = "", digits = 0) => x == null ? missing : x.toLocaleString(locale, { minimumFractionDigits: digits, maximumFractionDigits: digits }) + unit;
const share = (a: number, of: number) => of ? even(100 * a / of, "%") : "–";
const times = (n: number | null) => n === 0 ? "–" : n;

function Score({ r }: { r: Report }) {
  const [tab, set] = useState<"score" | "duels" | "utility" | "guns">("score");
  const cols: Record<string, Column[]> = {
    score: ["K", "D", "A", ["ADR", tr("Damage per round", "Dano por round")], ["HS", tr("Kills with a headshot", "Kills na cabeça")],
      ["KAST", tr("Rounds with a kill, an assist, alive at the end or avenged", "Rounds em que você matou, deu assistência, sobreviveu ou foi vingado")], ["Rating", tr("1.00 is the average player", "1,00 é a média")],
      [tr("Impact", "Impacto"), tr("How much each round changed the team's chance of winning it, on average", "Quanto mudou, em média, a chance do time de vencer cada round")]],
    duels: [[tr("Openings", "Aberturas"), tr("First kills and first deaths of a round", "Primeiras kills e primeiras mortes do round")], [tr("Trades", "Trocas"), tr("Teammates avenged", "Companheiros vingados")],
      [tr("Avenged", "Vingado"), tr("Deaths a teammate avenged", "Mortes vingadas por um companheiro")], ["Clutches", tr("Won and lost", "Vencidos e perdidos")], "2K", "3K", "4K", "5K"],
    utility: [[tr("Damage", "Dano"), tr("With HE grenades and fire", "Com HE e fogo")], [tr("Blinded", "Cegou"), tr("Opponents blinded by flashes", "Adversários que ficaram cegos com as flashes")], tr("Time blinded", "Tempo cegando"),
      [tr("Not used", "Não usadas"), tr("What the grenades lost on dying cost", "Quanto custaram as granadas perdidas ao morrer")]],
  };
  // Without a demo only the kills, deaths, assists and headshots are known.
  const known = <T,>(row: T[]) => r.full ? row : [...row.slice(0, 3), row[4]];
  return <>
    {r.full && <div className="mr-toggle"><Segmented label={tr("Scoreboard", "Placar")} value={tab} set={set}
      options={[["score",tr("Scoreboard","Placar")],["duels",tr("Duels","Duelos")],["utility",tr("Grenades","Granadas")], ...(r.weapons.length ? [["guns",tr("Your weapons","Suas armas")] as ["guns", string]] : [])]}/></div>}
    <div className="mr-tables">
    {tab !== "guns" && [true, false].map(mine => {
      const team = r.players.filter(p => p.mine === mine);
      return <Table team={mine} key={String(mine)} title={mine ? tr("Your team","Seu time") : tr("Opponents","Adversários")}
        columns={[tr("Player","Jogador"), ...known(cols[tab])]} marked={team.findIndex(p => p.me)}
        rows={team.map(p => [p.name, ...known<ReactNode>(tab === "score" ? [p.kills,p.deaths,p.assists ?? missing,even(p.adr),even(p.hs,"%"),even(p.kast,"%"),even(p.rating,"",2),even(p.swing," pp",1)]
          : tab === "duels" ? [p.opening?.join(" / "),p.trades,p.traded,p.clutches?.join(" / "), ...p.multi.map(times)]
          : [p.utility,p.flashed,even(p.blind," s",1),p.unused == null ? null : "$" + even(p.unused)])])} />;
    })}
    {tab === "duels" && <Table title={tr("You against each one", "Você contra cada um")} columns={[tr("Opponent","Adversário"), tr("You killed", "Você matou"), tr("Killed you", "Matou você")]}
      rows={r.duels.map(d => [player(r,d.id), d.kills, d.deaths])} />}
    {tab === "guns" && <>
      <Table title={tr("Your weapons","Suas armas")} columns={[tr("Weapon","Arma"),"Kills",tr("Damage","Dano"),tr("Shots","Tiros"),[tr("Accuracy","Precisão"),tr("Shots that hit","Tiros que acertaram")],[tr("Head","Cabeça"),tr("Hits to the head","Acertos na cabeça")]]}
        rows={r.weapons.map(w => [w.name || w.weapon,w.kills,w.damage,w.shots,share(w.hits,w.shots),share(w.heads,w.hits)])}/>
      {r.body && <Table title={tr("Where you hit","Onde você acertou")} columns={[tr("Part","Parte"),tr("Hits","Acertos"),"%"]}
        rows={([[tr("Head","Cabeça"),r.body.head],[tr("Chest","Peito"),r.body.chest],[tr("Stomach","Abdômen"),r.body.stomach],[tr("Arms","Braços"),r.body.arms],[tr("Legs","Pernas"),r.body.legs]] as [string, number][])
          .map(([part, n], _, all) => [part, n, share(n, all.reduce((sum, x) => sum + x[1], 0))])}/>}
    </>}
    </div>
  </>;
}

function Details({ r, focus }: { r: Report; focus?: Moment }) {
  const [tab,setTab]=useState<"overview" | "rounds" | "tips">(focus?"rounds":"overview");
  const [moment,setMoment]=useState(focus);
  return <>
    <Segmented label={tr("Report","Painel")} value={tab} set={t => { if (t !== tab) setMoment(undefined); setTab(t); }}
      options={[["overview",tr("Overview","Visão geral")],["rounds",tr("Rounds & replay","Rounds e replay")],["tips",tr("Tips","Dicas")]]}/>
    {tab!=="tips" && <div className="mr-content" key={tab}>
      {tab==="overview" ? <Score r={r}/> : <Rounds r={r} focus={moment}/>}
    </div>}
    {/* Kept while hidden: after a play, the list is where it was, with its tip open. */}
    <div className="mr-content" hidden={tab!=="tips"}><TipGroups tips={r.tips} see={m => { setMoment(m); setTab("rounds"); }}/></div>
  </>;
}

export function MatchReport({ demo, focus, close, download, highlights, percent }: {
  demo?: Demo; focus?: Moment; close: () => void; download?: () => void; highlights?: () => void; percent?: number;
}) {
  const [data,setData]=useState<Report>();
  const [error,setError]=useState("");
  const [attempt,retry]=useState(0);
  const path=demo?.ready ? demo.path : undefined, date=demo?.date ?? focus?.match;
  useEffect(()=>{
    let live=true;
    setError("");
    setData(undefined);
    invoke<Report>("match_report", path ? {demo:path} : {date})
      .then(r=>live && setData(r), e=>live && setError(String(e)));
    return ()=>{live=false};
  },[path,date,attempt]);
  const mine=data?.mine ?? demo?.info;
  const score=data?.score ?? demo?.info?.score;
  const canDownload=!path && download && demo?.can_download && (data?.can_download ?? true);
  const map = data?.map ?? demo?.info?.map;
  return <section className="page mr-sheet" onKeyDown={e => { if (e.key === "Escape") close(); }}>
        <header>
          <button type="button" className="back" autoFocus onClick={close}><ChevronLeft size={18}/>{tr("Back","Voltar")}</button>
          {map && <MapTile map={map}/>}
          <div className="mr-title"><h1>{map ?? tr("Match report","Painel da partida")}
            {score && <span>{score.join(" – ")}</span>}</h1>
            <small>{date && when(date)} {data?.premier && " · Premier"} {mine?.seconds != null && " · "+mmss(mine.seconds)}</small>
          </div>
          <div className="actions">
            {path && highlights && <Button look="primary" onClick={highlights}>{tr("Make highlights","Vídeo dos melhores rounds")}</Button>}
            {canDownload && <Button look="primary" onClick={download} disabled={percent!=null}>{percent==null ? tr("Download and analyze","Baixar e analisar") : percent+"%"}</Button>}
          </div>
        </header>
        {mine && <div className="mr-summary">{([
          [Crosshair,"Kills",mine.kills], [Skull,tr("Deaths","Mortes"),mine.deaths],
          [Handshake,tr("Assists","Assistências"),mine.assists], [Star,"MVPs",mine.mvps],
          [Target,"HS",fmt(data?.players.find(p => p.me)?.hs ?? mine.hs,"%")]
        ] as const).map(([Icon,label,value]) =>
          <div key={label}><small><Icon size={15} aria-hidden/>{label}</small><strong>{value ?? missing}</strong></div>)}</div>}
        {error ? <div className="mr-content"><p role="alert">{error}</p><div><Button onClick={()=>retry(attempt+1)}>{tr("Try again","Tentar de novo")}</Button></div></div>
          : !data ? <p role="status">{tr("Reading the match…","Lendo a partida…")}</p>
          : <>
            {!path && (demo || !data.full) && <small>{data.full ? tr("Saved report. The demo is no longer on this PC.","Painel salvo. A demo não está mais neste PC.")
              : canDownload ? tr("Download the demo for all players, rounds and replays.","Baixe a demo para ver os jogadores, os rounds e os replays.")
              : tr("The replay is no longer available for download. Only saved data is shown.","A demo não está mais disponível para baixar. Só os dados salvos aparecem aqui.")}</small>}
            {data.full ? <Details r={data} focus={focus}/> : data.players.length > 0 && <div className="mr-content"><Score r={data}/></div>}
          </>}
  </section>;
}

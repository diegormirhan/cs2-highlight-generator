// A round seen from above: the radar of CS2 with everyone on it, the timeline and what happened.
import { Bomb, ChevronLeft, ChevronRight, Pause, Play } from "lucide-react";
import { type CSSProperties, type KeyboardEvent, useEffect, useMemo, useRef, useState } from "react";
import { mmss } from "./api";
import { tr } from "./i18n";
import { fmt, type Moment, player, type Report, type RoundReport } from "./MatchReport";
import { Button, Segmented } from "./ui";

const BOMB = 40; // seconds until it explodes
const reason = { elimination: tr("Elimination", "Eliminação"), bomb: tr("Bomb exploded", "Bomba explodiu"), defuse: tr("Bomb defused", "Bomba desarmada"), time: tr("Time ran out", "Tempo esgotado") };
const buys = { eco: tr("Eco", "Eco"), force: tr("Force buy", "Forçada"), full: tr("Full buy", "Completa"), pistol: tr("Pistol", "Pistol") };
const kinds = { smoke: "Smoke", flash: "Flash", he: "HE", molotov: "Molotov", decoy: tr("Decoy", "Isca") };
const won = (r: RoundReport) => (r.won ? tr("Won", "Vitória") : tr("Lost", "Derrota")) + (r.reason ? " · " + reason[r.reason] : "");

type Walk = RoundReport["paths"][number];
type Spot = { x: number; y: number; z: number; yaw: number; hp: number };

/** Where somebody is, between two of the pictures the engine keeps (4 a second). Null: not in the round any more. */
function spot({ at }: Walk, t: number): Spot | null {
  const last = at.at(-1);
  if (!last || t > last[0] + 0.3) return null;
  let i = at.findLastIndex((a) => a[0] <= t);
  if (i < 0) i = 0;
  const a = at[i], b = at[i + 1] ?? a, f = b === a ? 0 : Math.min(1, Math.max(0, (t - a[0]) / (b[0] - a[0] || 1)));
  const turn = ((b[4] - a[4] + 540) % 360) - 180; // the short way around
  return { x: a[1] + (b[1] - a[1]) * f, y: a[2] + (b[2] - a[2]) * f, z: a[3], yaw: a[4] + turn * f, hp: a[5] };
}

/** The part of the radar where the match was, square and with some room around: the pictures have wide empty borders. */
function frame(r: Report): [x: number, y: number, size: number] {
  const radar = r.radar!;
  let [x0, y0, x1, y1] = [1024, 1024, 0, 0];
  for (const { at } of r.rounds.flatMap((round) => round.paths)) {
    for (const a of at) {
      const x = (a[1] - radar.x) / radar.scale, y = (radar.y - a[2]) / radar.scale;
      x0 = Math.min(x0, x); x1 = Math.max(x1, x); y0 = Math.min(y0, y); y1 = Math.max(y1, y);
    }
  }
  if (x1 <= x0 || y1 <= y0) return [0, 0, 1024];
  const size = Math.min(1024, Math.max(x1 - x0, y1 - y0) + 90);
  const from = (a: number, b: number) => Math.min(1024 - size, Math.max(0, (a + b - size) / 2));
  return [from(x0, x1), from(y0, y1), size];
}

function Radar({ r, round, t }: { r: Report; round: RoundReport; t: number }) {
  const radar = r.radar;
  const [x0, y0, size] = useMemo(() => (radar ? frame(r) : [0, 0, 1024]), [r]);
  const [floor, setFloor] = useState<"me" | "up" | "down">("me");
  const box = useRef<HTMLDivElement>(null);
  const [wide, setWide] = useState(640);
  useEffect(() => {
    const see = new ResizeObserver(([e]) => setWide(Math.max(200, Math.min(e.contentRect.width, e.contentRect.height))));
    if (box.current) see.observe(box.current);
    return () => see.disconnect();
  }, []);
  if (!radar) return <p className="rp-none">{tr("CS2 on this PC has no radar for this map.", "O CS2 deste PC não tem o radar deste mapa.")}</p>;

  const px = (v: number) => (v - radar.x) / radar.scale, py = (v: number) => (radar.y - v) / radar.scale;
  const u = size / wide; // one pixel of the screen: the marks keep their size whatever the one of the window
  const mine = (id: string | null) => r.players.some((p) => p.id === id && p.mine);
  const side = (id: string | null) => (mine(id) ? "ally" : "enemy");
  const dead = (id: string) => round.kills.some((k) => k.victim === id && k.t <= t);
  const spots = round.paths.map((w) => ({ id: w.id, at: dead(w.id) ? null : spot(w, t) })).sort((a, b) => Number(a.id === r.me) - Number(b.id === r.me)); // me over the others
  const below = (z: number) => !!radar.lower && z < radar.lower[1];
  const ref = round.paths.find((w) => w.id === r.me) ?? round.paths[0];
  const seen = floor === "me" ? below((ref && (spot(ref, t) ?? { z: ref.at.at(-1)?.[3] ?? 0 }))?.z ?? 0) : floor === "down";
  const over = (z: number) => (below(z) === seen ? 1 : 0.3);
  // Names one over the other cannot be read: mine first, then the ones that still fit.
  const names: { id: string; text: string; x: number; y: number; w: number; z: number }[] = [];
  for (const { id, at } of [...spots].sort((a, b) => Number(b.id === r.me) - Number(a.id === r.me))) {
    if (!at) continue;
    const text = player(r, id).slice(0, 14), x = px(at.x), y = py(at.y) + 23 * u, w = text.length * 6.4 * u;
    if (names.every((n) => Math.abs(n.x - x) > (n.w + w) / 2 || Math.abs(n.y - y) > 12 * u)) names.push({ id, text, x, y, w, z: at.z });
  }

  return <div className="rp-radar" ref={box}>
    <svg viewBox={`${x0} ${y0} ${size} ${size}`} role="img" aria-label={tr(`Round ${round.n} from above, at ${mmss(t)}`, `Round ${round.n} visto de cima, em ${mmss(t)}`)}>
      <image href={seen ? radar.lower![0] : radar.image} width="1024" height="1024" />

      {r.nades.filter((g) => g.round === round.n && t >= g.t).map((g, i) => {
        const to = [px(g.to[0]), py(g.to[1])], area = (units: number) => units / radar.scale;
        const title = <title>{kinds[g.kind]} · {player(r, g.by)}</title>;
        if (t < g.burst) { // in the air: a straight line, as the demo has no path of it
          const f = (t - g.t) / (g.burst - g.t || 1), from = [px(g.from[0]), py(g.from[1])];
          const now = [from[0] + (to[0] - from[0]) * f, from[1] + (to[1] - from[1]) * f];
          return <g key={i} className={"rp-nade " + g.kind}>{title}
            <line x1={from[0]} y1={from[1]} x2={now[0]} y2={now[1]} strokeWidth={1.5 * u} /><circle cx={now[0]} cy={now[1]} r={3.5 * u} /></g>;
        }
        const age = t - g.burst;
        if (g.kind === "smoke" || g.kind === "molotov") {
          const left = (g.gone ?? round.seconds) - t;
          if (left <= 0) return null;
          return <circle key={i} className={"rp-area " + g.kind} cx={to[0]} cy={to[1]} r={area(g.kind === "smoke" ? 144 : 120) * Math.min(1, 0.35 + age * 1.3)} opacity={Math.min(1, left / 1.5)} strokeWidth={1.5 * u}>{title}</circle>;
        }
        if (age > 0.7 || g.kind === "decoy") return null;
        return <circle key={i} className={"rp-burst " + g.kind} cx={to[0]} cy={to[1]} r={area(60) + age * area(260)} opacity={1 - age / 0.7} strokeWidth={3 * u}>{title}</circle>;
      })}

      {round.bomb && round.plant != null && t >= round.plant && <g className="rp-bomb" transform={`translate(${px(round.bomb[0])} ${py(round.bomb[1])}) scale(${u})`}>
        <title>{tr("Bomb planted", "Bomba plantada")}</title>
        <circle r={9 + 9 * ((t - round.plant) % 1)} opacity={1 - ((t - round.plant) % 1)} className="rp-pulse" />
        <rect x={-7} y={-5} width={14} height={10} rx={2.5} />
      </g>}

      {round.kills.map((k, i) => k.at && k.t <= t && <g key={i}>
        <title>{mmss(k.t)} · {player(r, k.by)} → {player(r, k.victim)}</title>
        {k.from && t - k.t < 1.2 && <line className={"rp-shot " + side(k.by)} x1={px(k.from[0])} y1={py(k.from[1])} x2={px(k.at[0])} y2={py(k.at[1])} strokeDasharray={`${u} ${4 * u}`} strokeWidth={2 * u} opacity={1 - (t - k.t) / 1.2} />}
        <path className={"rp-dead " + side(k.victim)} transform={`translate(${px(k.at[0])} ${py(k.at[1])}) scale(${u})`} d="M-5 -5L5 5M-5 5L5 -5" opacity={(t - k.t < 1.2 ? 1 : 0.55) * (k.z == null ? 1 : over(k.z))} />
      </g>)}

      {spots.map(({ id, at }) => at && <g key={id} className={"rp-man " + side(id) + (id === r.me ? " me" : "")} transform={`translate(${px(at.x)} ${py(at.y)}) scale(${u})`} opacity={over(at.z)}>
        <title>{player(r, id)} · {at.hp} HP</title>
        <path className="rp-look" transform={`rotate(${-at.yaw})`} d="M0 0L34 -15A37 37 0 0 1 34 15Z" />
        <circle r={8.5} />
        <circle className="rp-hp" r={10.5} pathLength={100} strokeDasharray={`${at.hp} 100`} transform="rotate(-90)" />
      </g>)}
      {names.map((n) => <text key={n.id} className="rp-name" x={n.x} y={n.y} fontSize={11 * u} strokeWidth={3 * u} opacity={over(n.z)}>{n.text}</text>)}
    </svg>
    {radar.lower && <Segmented label={tr("Floor", "Andar")} value={floor} set={setFloor}
      options={[["me", tr("My floor", "Meu andar")], ["up", tr("Upper", "Superior")], ["down", tr("Lower", "Inferior")]]} />}
  </div>;
}

/** Name and health of the five of a team, as the round is now. */
function Team({ r, round, t, mine }: { r: Report; round: RoundReport; t: number; mine: boolean }) {
  const all = r.players.filter((p) => p.mine === mine && round.paths.some((w) => w.id === p.id)).map((p) => {
    const dead = round.kills.some((k) => k.victim === p.id && k.t <= t);
    return { ...p, hp: dead ? 0 : spot(round.paths.find((w) => w.id === p.id)!, t)?.hp ?? 0 };
  });
  return <div className={"rp-team " + (mine ? "ally" : "enemy")}>
    <header><strong>{mine ? tr("Your team", "Seu time") : tr("Opponents", "Adversários")}</strong><output>{all.filter((p) => p.hp).length}</output></header>
    <small>{buys[round.buy[mine ? 0 : 1]]} · ${fmt(round.equip[mine ? 0 : 1])}</small>
    <ul>{all.map((p) => <li key={p.id} className={(p.hp ? "" : "gone") + (p.me ? " me" : "")} style={{ "--hp": p.hp + "%" } as CSSProperties}>
      <span className="ellipsis">{p.name}</span><output>{p.hp || "–"}</output>
    </li>)}</ul>
  </div>;
}

/** Position each kill on the same time scale as the replay cursor. */
function Timeline({ r, round, t, end, seek, toggle }: { r: Report; round: RoundReport; t: number; end: number; seek: (t: number) => void; toggle: () => void }) {
  const x = (v: number) => (100 * Math.max(0, Math.min(end, v))) / end;
  const mine = (id: string) => r.players.some((p) => p.id === id && p.mine);
  const key = (e: KeyboardEvent) => {
    if (e.key === " ") toggle();
    else if (e.key === "ArrowLeft" || e.key === "ArrowRight") seek(Math.min(end, Math.max(0, t + (e.key === "ArrowLeft" ? -2 : 2))));
    else return;
    e.preventDefault();
  };
  return <div className="rp-line">
    <div className="rp-progress" style={{ width: x(t) + "%" }} />
    {round.plant != null && <i className="rp-plant" style={{ left: x(round.plant) + "%" }}><Bomb size={12} aria-hidden /></i>}
    {round.kills.map((k, i) => <i key={i} className={"rp-kill " + (mine(k.victim) ? "ally" : "enemy")} style={{ left: x(k.t) + "%" }} title={`${mmss(k.t)} · ${player(r, k.by)} → ${player(r, k.victim)}`} />)}
    <input type="range" min={0} max={end} step={0.05} value={t} onChange={(e) => seek(e.target.valueAsNumber)} onKeyDown={key}
      aria-label={tr("Time in the round", "Tempo do round")} aria-valuetext={mmss(t)} />
  </div>;
}

function Events({ r, round, t, jump }: { r: Report; round: RoundReport; t: number; jump: (t: number) => void }) {
  const [tab, setTab] = useState<"kills" | "nades">("kills");
  const now = useRef<HTMLButtonElement>(null);
  const who = (id: string | null) => <b className={"rp-who " + (r.players.some((p) => p.id === id && p.mine) ? "ally" : id ? "enemy" : "")}>{player(r, id)}</b>;
  const blown = (k: RoundReport["kills"][number]) => round.reason === "bomb" && round.plant != null && k.t >= round.plant + BOMB - 1;
  const kills = round.kills.map((k) => ({ t: k.t, key: k.tick + k.victim, body: <><span>{k.by ? <>{who(k.by)} {k.assist && <>+ {who(k.assist)} </>}→ {who(k.victim)}</> : <>{who(k.victim)} {tr("died", "morreu")}</>}
    <small>{[k.by ? k.weapon : blown(k) ? tr("Bomb", "Bomba") : tr("Fall or own grenade", "Queda ou granada própria"), k.head && "HS", k.wall && tr("Wallbang", "Varado"), k.smoke && tr("Through smoke", "Pela smoke"), k.blind && tr("Blind", "Cego"), k.opening && tr("Opening", "Abertura"), k.trade && tr("Trade", "Troca")].filter(Boolean).join(" · ")}</small></span>
    <output title={tr("How much it changed the chance of winning the round", "Quanto mudou a chance de vencer o round")}>{fmt(Math.abs(k.swing) * 100, "%", 0)}</output></> }));
  const plant = round.plant == null ? [] : [{ t: round.plant, key: "plant", body: <span>{tr("Bomb planted", "Bomba plantada")}</span> }];
  const nades = r.nades.filter((g) => g.round === round.n).map((g, i) => ({ t: g.t, key: "g" + i, body: <span>{who(g.by)} · {kinds[g.kind]}
    <small>{[g.enemies > 0 && tr(`${g.enemies} blinded for ${fmt(g.blind, " s")}`, `${g.enemies} ${g.enemies > 1 ? "cegos" : "cego"} por ${fmt(g.blind, " s")}`), g.mates > 0 && tr(`${g.mates} ${g.mates > 1 ? "teammates" : "teammate"}`, `${g.mates} ${g.mates > 1 ? "aliados" : "aliado"}`), g.damage > 0 && tr(`${g.damage} damage`, `${g.damage} de dano`)].filter(Boolean).join(" · ")}</small></span> }));
  const list = tab === "kills" ? [...kills, ...plant].sort((a, b) => a.t - b.t) : nades;
  const last = list.findLastIndex((e) => e.t <= t);
  useEffect(() => { now.current?.scrollIntoView({ block: "nearest" }); }, [last, tab]);
  return <div className="rp-events">
    <Segmented label={tr("Events", "Eventos")} value={tab} set={setTab} options={[["kills", tr("Kills", "Kills")], ["nades", tr("Grenades", "Granadas") + ` ${nades.length}`]]} />
    <div>{list.map((e, i) => <button type="button" key={e.key} ref={i === last ? now : undefined} aria-current={i === last || undefined} className={e.t > t ? "later" : ""} onClick={() => jump(e.t)}>
      <time>{mmss(e.t)}</time>{e.body}
    </button>)}
      {!list.length && <p>{tr("Nothing in this round.", "Nada neste round.")}</p>}</div>
  </div>;
}

function Replay({ r, round, at, start }: { r: Report; round: RoundReport; at?: number; start: boolean }) {
  const end = Math.max(1, round.seconds, ...round.kills.map((k) => k.t));
  const [t, seek] = useState(at == null ? 0 : Math.min(end, Math.max(0, at - 3)));
  const [playing, setPlaying] = useState(start || at != null);
  const [speed, setSpeed] = useState<"1" | "2" | "4">("1");
  useEffect(() => {
    if (!playing) return;
    let last = performance.now(), id = requestAnimationFrame(function step(now) {
      const passed = (Math.max(0, now - last) / 1000) * Number(speed);
      last = now;
      seek((v) => Math.min(end, v + passed));
      id = requestAnimationFrame(step);
    });
    return () => cancelAnimationFrame(id);
  }, [playing, speed, end]);
  useEffect(() => { if (t >= end) setPlaying(false); }, [t, end]);
  const toggle = () => { if (t >= end) seek(0); setPlaying(t >= end || !playing); };
  const jump = (to: number) => { seek(Math.max(0, to - 2)); setPlaying(true); };
  const chance = round.chance.findLast((v) => v[0] <= t)?.[1];
  const left = round.plant != null && t >= round.plant ? BOMB - (t - round.plant) : null;
  return <div className="rp">
    <Radar r={r} round={round} t={t} />
    <aside>
      <div className="rp-head"><h3>Round {round.n} · {round.side}</h3><small>{won(round)}{round.clutch && ` · ${player(r, round.clutch.by)} ${round.clutch.won ? tr("won", "venceu") : tr("lost", "perdeu")} 1x${round.clutch.against}`}</small></div>
      <div className="rp-teams"><Team r={r} round={round} t={t} mine /><Team r={r} round={round} t={t} mine={false} /></div>
      <Events r={r} round={round} t={t} jump={jump} />
    </aside>
    <footer>
      <Button aria-label={playing ? tr("Pause", "Pausar") : tr("Play", "Reproduzir")} onClick={toggle} icon={playing ? <Pause size={16} /> : <Play size={16} />} />
      <div className="rp-time"><output>{mmss(t)} <small>/ {mmss(end)}</small></output>
        <small>{left != null && left > 0 && t < end ? tr(`Bomb ${Math.ceil(left)} s`, `Bomba ${Math.ceil(left)} s`) : chance != null && tr(`${fmt(chance * 100, "%", 0)} to win`, `${fmt(chance * 100, "%", 0)} de chance`)}</small></div>
      <Timeline r={r} round={round} t={t} end={end} seek={(v) => { setPlaying(false); seek(v); }} toggle={toggle} />
      <Segmented label={tr("Speed", "Velocidade")} value={speed} set={setSpeed} options={[["1", "1x"], ["2", "2x"], ["4", "4x"]]} />
    </footer>
  </div>;
}

export function Rounds({ r, focus }: { r: Report; focus?: Moment }) {
  const [{ index, at, start }, go] = useState({ index: Math.max(0, r.rounds.findIndex((x) => x.n === focus?.round)), at: focus?.t, start: false });
  const round = r.rounds[index];
  if (!round) return <p>{tr("The demo has no round data.", "A demo não tem dados dos rounds.")}</p>;
  const pick = (i: number) => go({ index: i, at: undefined, start: true });
  return <div className="rp-page">
    <nav aria-label="Rounds">
      <Button look="plain" disabled={!index} aria-label={tr("Previous round", "Round anterior")} onClick={() => pick(index - 1)} icon={<ChevronLeft size={16} />} />
      <div>{r.rounds.map((x, i) => <button type="button" key={x.n} aria-current={index === i || undefined} className={(x.won ? "won" : "lost") + (i && x.side !== r.rounds[i - 1].side ? " turn" : "")}
        aria-label={`Round ${x.n}, ${x.side}, ${won(x)}`} title={`${x.side} · ${won(x)}`} onClick={() => pick(i)}>{x.n}</button>)}</div>
      <Button look="plain" disabled={index === r.rounds.length - 1} aria-label={tr("Next round", "Próximo round")} onClick={() => pick(index + 1)} icon={<ChevronRight size={16} />} />
    </nav>
    {focus?.round === round.n && at != null && <p className="rp-note">{mmss(focus.t)} · {focus.note}</p>}
    <Replay key={index} r={r} round={round} at={at} start={start} />
  </div>;
}

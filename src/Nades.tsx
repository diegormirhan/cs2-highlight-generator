import { invoke } from "@tauri-apps/api/core";
import { Bomb, Check, ChevronLeft, Cloud, Copy, ExternalLink, Flame, Layers, Minus, Plus, type LucideIcon, RefreshCw, Search, Star, Zap } from "lucide-react";
import { type CSSProperties, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { locale, tr } from "./i18n";
import { useKept } from "./kept";
import { MapTile } from "./Matches";
import { Button, Segmented, Select, useTry } from "./ui";
import "./Nades.css";

type Place = { x: number; y: number; levels: number[] | null };
type Radar = { image: string; ratio: number; level: number };
type Nade = {
  targets?: Place[] | null; from?: Place | null; to?: Place | null; from_name?: string | null; to_name?: string | null;
  id: string; map: string; name: string; kind: string; side: string; technique: string;
  movement: string; videos: string[]; light?: string[];
};
type Details = {
  position?: string | null; flight?: number | null;
  youtube?: { id: string; start: number; end: number | null }[];
  side?: string; technique?: string; movement?: string;
};
const kinds: Record<string, string> = { smoke: "Smoke", flashbang: "Flashbang", molotov: "Molotov", hegrenade: "HE", combination: "Exec" };
const icons: Record<string, LucideIcon> = { smoke: Cloud, flashbang: Zap, molotov: Flame, hegrenade: Bomb, combination: Layers };
const sides: Record<string, string> = { t: tr("T", "TR"), ct: "CT", both: tr("Both sides", "Ambos os lados"), unknown: tr("Not specified", "Não informado") };
const throws: Record<string, string> = {
  left: tr("Left click", "Botão esquerdo"), right: tr("Right click", "Botão direito"), both: tr("Both buttons", "Os dois botões"),
  both_jump: tr("Both buttons + jump", "Os dois botões + pulo"),
  left_jump: tr("Left click + jump", "Botão esquerdo + pulo"), right_jump: tr("Right click + jump", "Botão direito + pulo"),
};
const moves: Record<string, string> = {
  stationary: tr("Standing still", "Parado"), walking: tr("Walking", "Andando"), running: tr("Running", "Correndo"),
  crouched_stationary: tr("Crouched", "Agachado"), crouched_walking: tr("Crouch walking", "Andando agachado"),
};
const words = (text: string) => text.replaceAll("_", " ").replace(/^./, c => c.toUpperCase());
const plain = (s: string) => s.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase();
const favoriteKey = "nade-favorites";
const key = ({ map, id }: Nade) => map + "/" + id;
const external = (n: Nade) => !n.videos.length;
/** The 1080p takes half of the processor of the 1440p, which matters beside a match: the bigger one only where it is seen. */
const films = (n: Nade, compact: boolean) => {
  const wide = innerWidth * devicePixelRatio * (innerHeight > innerWidth ? 0.9 : 0.5);
  // WebView2 can decode these 1922px WebM clips on the CPU. Prefer the lighter MP4 in the overlay.
  if (compact) {
    const mp4First = (urls: string[]) => [...urls].sort((a, b) => Number(b.endsWith(".mp4")) - Number(a.endsWith(".mp4")));
    return [...mp4First(n.light ?? []), ...mp4First(n.videos)];
  }
  return wide > 1300 || !n.light?.length ? n.videos : [...n.light, ...n.videos];
};

function Player({ nade, compact }: { nade: Nade; compact: boolean }) {
  const [clip, setClip] = useState<Details | null>();
  const [error, setError] = useState("");
  const [copied, setCopied] = useState(false);
  const [retry, setRetry] = useState(0);
  const [source, setSource] = useState(0);
  const [videos] = useState(() => films(nade, compact));
  const attempt = useTry();
  useEffect(() => {
    if (external(nade) && !nade.id.startsWith("community_")) { setClip({}); return; }
    let live = true;
    const token = crypto.getRandomValues(new Uint32Array(1))[0] || 1;
    let pending = true;
    invoke<Details>("nade_details", { map: nade.map, id: nade.id, token })
      .then(v => { if (live) setClip(v); })
      .catch(() => { if (live) setClip(null); })
      .finally(() => { pending = false; });
    return () => {
      live = false;
      if (pending) void invoke("nade_cancel", { token }).catch(() => {});
    };
  }, [retry, nade.id, nade.map]);
  useEffect(() => {
    if (!copied) return;
    const timer = setTimeout(() => setCopied(false), 1500);
    return () => clearTimeout(timer);
  }, [copied]);
  const position = clip?.position;
  const video = clip?.youtube?.[source];
  const side = clip?.side === "any" ? "both" : clip?.side || nade.side;
  const technique = clip?.technique || nade.technique;
  const movement = clip?.movement || nade.movement;
  const open = () => attempt(() => invoke("nade_source", { map: nade.map, id: nade.id }));
  return <section className="nade-detail">
    {external(nade) ? <div className="nade-screen">
      {video ? <iframe key={source} title={nade.name} allowFullScreen allow="autoplay; encrypted-media; picture-in-picture"
        referrerPolicy="strict-origin-when-cross-origin"
        src={`https://www.youtube.com/embed/${video.id}?autoplay=1&mute=1&playsinline=1&start=${video.start}${video.end ? "&end=" + video.end : ""}`} />
        : <span role="status">{clip === undefined ? tr("Loading video…", "Carregando vídeo…") : tr("Video unavailable", "Vídeo indisponível")}</span>}
    </div> : <div className="nade-screen">
      {error ? <div role="alert"><p>{error}</p><Button onClick={() => { setError(""); setSource(0); }}>{tr("Try again", "Tentar de novo")}</Button></div>
        : <video key={source} src={videos[source]} controls autoPlay muted loop playsInline aria-label={nade.name}
          onError={() => {
            if (source + 1 < videos.length) setSource(source + 1);
            else setError(tr("This video could not be played.", "Não foi possível reproduzir este vídeo."));
          }} />}
    </div>}
    <h2>{nade.name}</h2>
    <div className="actions">
      {clip?.youtube && clip.youtube.length > 1 && <Select label={tr("Video", "Vídeo")} value={String(source)}
        options={clip.youtube.map((_, i) => [String(i), tr("Video ", "Vídeo ") + (i+1)])} set={v => setSource(Number(v))}/>}
      {!external(nade) && <Button look="primary" disabled={!position} icon={copied ? <Check size={15}/> : <Copy size={15}/>}
        onClick={() => position && attempt(() => navigator.clipboard.writeText(position).then(() => setCopied(true)))}>
        {copied ? tr("Copied", "Copiado") : tr("Copy position", "Copiar posição")}
      </Button>}
      <Button look="plain" icon={<ExternalLink size={14}/>} onClick={open}>{error ? tr("Open on site", "Abrir no site") : "csnades.gg"}</Button>
    </div>
    {!external(nade) && clip === undefined && <small role="status">{tr("Loading position…", "Carregando posição…")}</small>}
    {clip === null && <div className="actions" role="alert">
      <small>{external(nade) ? tr("Could not load the video.", "Falha ao carregar o vídeo.") : tr("Could not load the position.", "Falha ao carregar a posição.")}</small>
      <Button onClick={() => { setClip(undefined); setRetry(n => n + 1); }}>{tr("Try again", "Tentar de novo")}</Button>
    </div>}
    {!external(nade) && clip && !position && <small>{tr("No console position available.", "Posição indisponível para esta jogada.")}</small>}
    <dl>
      <div><dt>{tr("Type", "Tipo")}</dt><dd>{kinds[nade.kind] ?? words(nade.kind)}</dd></div>
      <div><dt>{tr("Side", "Lado")}</dt><dd>{sides[side] ?? side}</dd></div>
      {technique && <div><dt>{tr("Throw", "Arremesso")}</dt><dd>{throws[technique] ?? words(technique)}</dd></div>}
      {movement && <div><dt>{tr("Movement", "Movimento")}</dt><dd>{moves[movement] ?? words(movement)}</dd></div>}
      {clip?.flight != null && <div><dt>{tr("Flight time", "Tempo de voo")}</dt><dd>{clip.flight.toLocaleString(locale, { maximumFractionDigits: 2 })} s</dd></div>}
    </dl>
  </section>;
}

/** Lineups that land on the same spot share a dot. */
type Spot = { key: string; x: number; y: number; level: number; kind: string; side: string; nades: Nade[] };
const NEAR = 18; // thousandths of the radar
const level = (p: Place) => p.levels?.[0] ?? 1;

function spots(nades: Nade[]): Spot[] {
  const all: Spot[] = [];
  for (const n of nades) {
    const point = n.kind === "combination" ? n.from : n.to;
    if (!point) continue;
    const { x, y } = point;
    const same = all.find((s) => s.kind === n.kind && s.side === n.side && s.level === level(point) && Math.abs(s.x - x) < NEAR && Math.abs(s.y - y) < NEAR);
    if (same) same.nades.push(n);
    else all.push({ key: n.id, x, y, level: level(point), kind: n.kind, side: n.side, nades: [n] });
  }
  return all;
}

const at = (p: { x: number; y: number }) => ({ left: p.x / 10 + "%", top: p.y / 10 + "%" });

/** The map from above: where each one lands and, for the chosen one, where it is thrown from. */
function Radar({ radars, all, open, setOpen, picked, pick, over }: {
  radars: Radar[]; all: Spot[]; open?: Spot; setOpen: (s?: Spot) => void; picked?: Nade; pick: (n?: Nade) => void; over: string;
}) {
  const [floor, setFloor] = useState(radars[0].level);
  const wanted = open?.level;
  useEffect(() => { if (wanted && radars.some((r) => r.level === wanted)) setFloor(wanted); }, [wanted, open?.key]);
  const radar = radars.find((r) => r.level === floor) ?? radars[0];
  const from = open?.nades.filter(n => n.from && n.to) ?? [];
  const execs = open?.nades.filter(n => n.targets?.length && (!picked || picked === n)) ?? [];
  const view = useRef<HTMLDivElement>(null);
  const [zoom, setZoom] = useState(1);
  const drag = useRef<{ x: number; y: number; left: number; top: number } | null>(null);
  const target = useRef({ left:0, top:0 });
  const resize = useCallback((next:number, event?:WheelEvent) => {
    const el = view.current!;
    const rect = el.getBoundingClientRect();
    const x = event ? event.clientX - rect.left : el.clientWidth / 2;
    const y = event ? event.clientY - rect.top : el.clientHeight / 2;
    // Read before the canvas shrinks and the browser clamps the old offset.
    target.current = { left:(el.scrollLeft + x) * next / zoom - x, top:(el.scrollTop + y) * next / zoom - y };
    setZoom(next);
  }, [zoom]);
  useLayoutEffect(() => {
    const el = view.current!;
    el.scrollTo(target.current);
    const wheel = (event: WheelEvent) => {
      if (!event.deltaY || event.ctrlKey || drag.current) return;
      // Let the page scroll down to the video in portrait at minimum zoom.
      if (event.deltaY > 0 && zoom === 1) return;
      event.preventDefault();
      const next = Math.max(1, Math.min(4, zoom + (event.deltaY < 0 ? .5 : -.5)));
      if (next !== zoom) resize(next, event);
    };
    el.addEventListener("wheel", wheel, {passive:false});
    return () => el.removeEventListener("wheel", wheel);
  }, [zoom, resize]);
  return <div className="nade-map" style={{ "--ratio": radar.ratio } as CSSProperties}>
    <div ref={view} className="nade-viewport" data-zoomed={zoom > 1}
      onPointerDown={e => {
        if (zoom === 1 || e.button !== 0 || (e.target as Element).closest("button")) return;
        const el = e.currentTarget;
        drag.current = { x: e.clientX, y: e.clientY, left: el.scrollLeft, top: el.scrollTop };
        el.setPointerCapture(e.pointerId);
      }}
      onPointerMove={e => {
        const d = drag.current;
        if (d) e.currentTarget.scrollTo(d.left + d.x - e.clientX, d.top + d.y - e.clientY);
      }}
      onLostPointerCapture={() => { drag.current = null; }}>
    <div className="nade-canvas" style={{ width: zoom * 100 + "%", height: zoom * 100 + "%" }}>
    <div className={"nade-radar" + (open ? " open" : "")} style={{ "--zoom": zoom } as CSSProperties} onClick={() => { setOpen(); pick(); }}>
      <img src={radar.image} alt="" draggable={false} />
      <svg viewBox="0 0 1000 1000" preserveAspectRatio="none" aria-hidden>
        {open && from.map((n) => <line key={n.id} className={n.side + (picked && picked !== n ? " faint" : "")} x1={n.from!.x} y1={n.from!.y} x2={n.to!.x} y2={n.to!.y} />)}
        {execs.map(n => n.targets!.map((target, i) => <g key={n.id + i}>
          <line className={n.side} x1={n.from!.x} y1={n.from!.y} x2={target.x} y2={target.y} />
          <circle cx={target.x} cy={target.y} r={9 / zoom} fill="white" stroke="black" vectorEffect="non-scaling-stroke" />
        </g>))}
      </svg>
      {all.filter((s) => s.level === floor).map((s) => {
        const Icon = icons[s.kind] ?? Bomb;
        const name = `${kinds[s.kind] ?? words(s.kind)}, ${sides[s.side] ?? s.side}: ${s.nades[0].to_name ?? s.nades[0].name}` + (s.nades.length > 1 ? `, ${s.nades.length}` : "");
        return <button key={s.key} type="button" className={`nade-dot ${s.side}` + (open === s ? " on" : "") + (s.nades.some((n) => n.id === over) ? " over" : "")} style={at(s)} title={name} aria-label={name} aria-pressed={open === s}
          onClick={(e) => { e.stopPropagation(); setOpen(s); pick(s.nades.length === 1 ? s.nades[0] : undefined); }}>
          <Icon size={14} strokeWidth={2.5} aria-hidden />{s.nades.length > 1 && <small>{s.nades.length}</small>}
        </button>;
      })}
      {from.map((n) => <button key={n.id} type="button" className={`nade-from ${n.side}` + (picked === n ? " on" : "")} style={at(n.from!)} title={n.from_name ?? n.name} aria-label={tr("Thrown from ", "Lançada de ") + (n.from_name ?? n.name)} aria-pressed={picked === n}
        onClick={(e) => { e.stopPropagation(); pick(n); }} />)}
    </div>
    </div></div>
    <div className="nade-zoom">
      <button disabled={zoom <= 1} aria-label={tr("Zoom out", "Diminuir zoom")} onClick={() => resize(zoom - .5)}><Minus size={15} /></button>
      <button aria-label={tr("Reset zoom", "Restaurar zoom")} onClick={() => resize(1)}>{zoom * 100}%</button>
      <button disabled={zoom >= 4} aria-label={tr("Zoom in", "Aumentar zoom")} onClick={() => resize(zoom + .5)}><Plus size={15} /></button>
    </div>
    {radars.length > 1 && <Segmented label={tr("Floor", "Andar")} value={String(floor)} set={(v) => setFloor(Number(v))}
      options={radars.map((r) => [String(r.level), r.level === 1 ? tr("Upper", "Superior") : tr("Lower", "Inferior")])} />}
  </div>;
}

/** One map: its radar, the filters, and beside them the list or the lineup chosen. */
function MapPage({ map, back, mode }: { map: string; back: () => void; mode?: string }) {
  const [list, setList] = useState<Nade[]>();
  const [radars, setRadars] = useState<Radar[]>();
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(true);
  const [count, again] = useState(0);
  const [query, setQuery] = useKept("query", "");
  const [side, setSide] = useKept("side", "all");
  const [kind, setKind] = useKept("kind", mode === "exec" ? "combination" : "all");
  const [onlyStars, setOnlyStars] = useKept("stars", mode === "favorites");
  const [stars, setStars] = useState(() => new Set<string>(JSON.parse(localStorage.getItem(favoriteKey) ?? "[]")));
  const [open, setOpen] = useState<Spot>();
  const [picked, pick] = useState<Nade>();
  const [last, keep] = useKept("nade", "");
  const [over, see] = useState("");
  const panel = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const sync = (e: StorageEvent) => {
      if (e.key === favoriteKey) setStars(new Set(JSON.parse(e.newValue ?? "[]")));
    };
    window.addEventListener("storage", sync);
    return () => window.removeEventListener("storage", sync);
  }, []);
  useEffect(() => {
    let live = true;
    setError("");
    setBusy(true);
    invoke<{ list: Nade[]; problem: string | null }>("nade_list", { map, refresh: count > 0 }).then(({ list, problem }) => { if (live) { setError(problem ?? ""); setList(list.map((n) => (external(n) ? { ...n, name: words(n.name) } : n))); } }, (e) => live && setError(String(e)))
      .finally(() => live && setBusy(false));
    invoke<Radar[]>("nade_radars", { map }).then((r) => live && setRadars(r), () => live && setRadars((r) => r ?? [])); // the list still works without the picture
    return () => { live = false; };
  }, [map, count]);
  useEffect(() => {
    panel.current?.scrollTo(0, 0);
    if (matchMedia("(orientation: portrait)").matches && (picked || open)) {
      panel.current?.querySelector(picked ? ".nade-screen" : ".nade-list h2")?.scrollIntoView({ block: "center" });
    }
  }, [picked?.id, open?.key]);

  const star = (n: Nade) => {
    const next = new Set(stars);
    if (!next.delete(key(n))) next.add(key(n));
    setStars(next);
    localStorage.setItem(favoriteKey, JSON.stringify([...next]));
  };
  const search = plain(query.trim());
  const some = useMemo(() => (list ?? []).filter((n) => (!onlyStars || stars.has(key(n))) && (side === "all" || n.side === side || n.side === "both" || n.side === "unknown")
    && (!search || plain([n.name, kinds[n.kind], moves[n.movement], throws[n.technique]].join(" ")).includes(search))), [list, onlyStars, stars, side, search]);
  const rows = useMemo(() => some.filter((n) => kind === "all" || n.kind === kind), [some, kind]);
  const all = useMemo(() => spots(rows), [rows]);
  // A filter may take away what was open; a refresh brings the same ones as new objects.
  // The first list brings back the lineup the overlay was closed on.
  useEffect(() => {
    const n = rows.find((x) => x.id === (picked?.id ?? last));
    setOpen((o) => all.find((s) => o ? s.nades.some((n) => o.nades.some((x) => x.id === n.id)) : n && s.nades.includes(n)));
    pick(n);
  }, [all]);
  useEffect(() => { if (list) keep(picked?.id ?? ""); }, [picked?.id]);
  const clear = () => { setOpen(undefined); pick(undefined); };
  const choose = (n: Nade) => { setOpen(all.find((s) => s.nades.includes(n))); pick(n); };
  const shown = open && (!picked || open.nades.length > 1) ? open.nades : rows;
  const filter = tr("Search by place", "Buscar por local");

  return <div className="page nades" onKeyDown={(e) => { if (e.key === "Escape" && !mode) clear(); }}>
    <button type="button" className="back" onClick={back}><ChevronLeft size={18} />{tr("Maps", "Mapas")}</button>
    <header className="page-head">
      <h1>{words(map)}</h1>
      <div className="actions">
        <label className="search"><Search size={14} aria-hidden /><input type="search" value={query} placeholder={filter} aria-label={filter} onChange={(e) => setQuery(e.target.value)} /></label>
        <Button look="plain" title={tr("Refresh the list", "Atualizar a lista")} aria-label={tr("Refresh the list", "Atualizar a lista")} disabled={busy} icon={<RefreshCw size={15} className={busy ? "spin" : ""} />} onClick={() => again(count + 1)} />
      </div>
    </header>
    <div className="nade-filters">
      <Segmented label={tr("Side", "Lado")} value={side} set={setSide} options={[["all", tr("Both sides", "Os dois lados")], ["t", sides.t], ["ct", "CT"]]} />
      <div className="nade-kinds">
        {Object.keys(icons).map((k) => {
          const Icon = icons[k], n = some.filter((x) => x.kind === k).length;
          return <button key={k} type="button" aria-pressed={kind === k} disabled={!n && kind !== k} onClick={() => setKind(kind === k ? "all" : k)}><Icon size={15} aria-hidden />{kinds[k]}<small>{n}</small></button>;
        })}
        <button type="button" aria-pressed={onlyStars} onClick={() => setOnlyStars(!onlyStars)}><Star size={15} fill={onlyStars ? "currentColor" : "none"} aria-hidden />{tr("Favorites", "Favoritas")}</button>
      </div>
    </div>
    {error && <div role="alert" className="actions nade-alert">{error}<Button onClick={() => again(count + 1)}>{tr("Try again", "Tentar de novo")}</Button></div>}
    {!error && !list && <div className="empty" role="status">{tr("Loading nades…", "Carregando nades…")}</div>}
    {list && <div className={"nade-layout" + (picked ? " playing" : "")}>
      {radars?.length ? <Radar radars={radars} all={all} open={open} setOpen={setOpen} picked={picked} pick={pick} over={over} />
        : <div className="nade-map">{radars && <p>{tr("The map did not load. The list works without it.", "O mapa não carregou. A lista funciona sem ele.")}</p>}</div>}
      <div className="nade-panel" ref={panel}>
        {picked && <div className="nade-picked">
          <button type="button" className="back" onClick={open && open.nades.length > 1 ? () => pick(undefined) : clear}><ChevronLeft size={16} />{open && open.nades.length > 1 ? tr(`The ${open.nades.length} for this spot`, `As ${open.nades.length} deste ponto`) : tr("All nades", "Todas as nades")}</button>
          <Player key={key(picked)} nade={picked} compact={!!mode} />
        </div>}
        <div className="nade-list">
          {shown !== rows && open && <>
            <button type="button" className="back" onClick={clear}><ChevronLeft size={16} />{tr("All nades", "Todas as nades")}</button>
            <h2>{open.nades[0].to_name ?? kinds[open.kind]}</h2>
          </>}
          {!rows.length && <div className="empty">{tr("No nades with these filters.", "Nenhuma nade com esses filtros.")}<br /><Button onClick={() => { setQuery(""); setKind("all"); setSide("all"); setOnlyStars(false); }}>{tr("Clear filters", "Limpar filtros")}</Button></div>}
          {shown.map((n) => {
            const Icon = icons[n.kind] ?? Bomb;
            return <div className="nade-row" key={n.id} onPointerEnter={() => see(n.id)} onPointerLeave={() => see("")}>
              <button type="button" aria-pressed={n === picked} onClick={() => choose(n)}>
                <span className={"nade-mark " + n.side}><Icon size={13} strokeWidth={2.5} aria-hidden /></span>
                <span><strong title={n.name}>{n.name}</strong><small>{kinds[n.kind] ?? words(n.kind)} · {external(n) ? tr("Community", "Comunidade") : sides[n.side] ?? n.side}</small></span>
              </button>
              <button type="button" className="star" aria-pressed={stars.has(key(n))} aria-label={tr(`Favorite ${n.name}`, `Favoritar ${n.name}`)} onClick={() => star(n)}><Star size={16} /></button>
            </div>;
          })}
        </div>
      </div>
    </div>}
  </div>;
}

export function Nades({ mode }: { mode?: string }) {
  const [maps, setMaps] = useState<{ name: string; count: number }[]>();
  const [map, setMap] = useKept("map", mode && mode !== "maps" ? localStorage.getItem("last-nade-map") ?? "" : "");
  const [error, setError] = useState("");
  const [count, again] = useState(0);
  useEffect(() => {
    let live = true;
    setError("");
    if (map) return;
    invoke<{ name: string; count: number }[]>("nade_maps", { refresh: count > 0 }).then((m) => live && setMaps([...m].sort((a, b) => b.count - a.count)), (e) => live && setError(String(e)));
    return () => { live = false; };
  }, [count, map]);
  if (map) return <MapPage key={map} mode={mode} map={map} back={() => setMap("")} />;
  return <div className="page nades">
    <header className="page-head"><h1>Nades</h1></header>
    {error && <div role="alert" className="actions nade-alert">{error}<Button onClick={() => again(count + 1)}>{tr("Try again", "Tentar de novo")}</Button></div>}
    {!error && !maps && <div className="empty" role="status">{tr("Loading maps…", "Carregando mapas…")}</div>}
    <div className="map-cards nade-maps">{maps?.map((m) => <button key={m.name} type="button" onClick={() => { localStorage.setItem("last-nade-map", m.name); setMap(m.name); }}>
      <MapTile map={words(m.name)} />
      <span><strong>{words(m.name)}</strong><small>{m.count} nades</small></span>
    </button>)}</div>
  </div>;
}

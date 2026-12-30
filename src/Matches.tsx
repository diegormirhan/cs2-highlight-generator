import { listen } from "@tauri-apps/api/event";
import { open as pickFile } from "@tauri-apps/plugin-dialog";
import { ChartNoAxesColumn, Check, ChevronRight, Film, FolderOpen, RotateCw, Search, Star } from "lucide-react";
import { type ComponentProps, Fragment, lazy, Suspense, useEffect, useRef, useState } from "react";
import { api, watchShown, type Demo, mmss, type Settings, type Summary, time, when } from "./api";
import { Ring } from "./Run";
import { VideoSettings } from "./SettingsPage";
import { Button, Day, Options, Segmented, useNotify, useTry } from "./ui";
import { tr } from "./i18n";

const MatchReport = lazy(() => import("./MatchReport").then(m => ({ default: m.MatchReport })));
export const Report = (p: ComponentProps<typeof MatchReport>) => <Suspense fallback={<div className="empty" role="status">{tr("Loading…","Carregando…")}</div>}><MatchReport {...p} /></Suspense>;
const summaries = new Map<string, Summary | "bad">(); // each takes ~1 s: kept while the app is open
// The initial list and Steam refresh can request the same demo concurrently.
const pending = new Map<string, Promise<Summary | "bad">>();
const downloads = new Map<string, number>(); // percent of each one going on, kept when the user looks at another page
type Tab = "ready" | "favorites" | "history";
let lastTab: Tab = "ready"; // kept when the user looks at another page
let lastPicked: string[] | null = null; // matches marked for a compilation; null = not choosing
/** The video started: the next one begins with nothing marked. */
export const unpick = () => { lastPicked = null; };
let asked = false; // Steam is asked once when the app opens, then by the button

const EMPTY: Record<Tab, [string, string]> = {
  ready: [tr("No downloaded matches", "Nenhuma partida baixada"), tr("Download one of your last matches to make a video.", "Baixe uma das suas últimas partidas para gerar um vídeo.")],
  favorites: [tr("No favorites", "Nenhum favorito"), tr("Click the star of a downloaded match to keep it here.", "Clique na estrela de uma partida baixada para guardar aqui.")],
  history: [tr("No other matches", "Nenhuma outra partida"), tr("All the matches the app knows are in Downloaded.", "Todas as partidas que o app conhece estão em Baixadas.")],
};

/** CS2's own picture of each map. */
const PHOTOS = import.meta.glob<string>("./maps/*.webp", { eager: true, import: "default" });

export function MapTile({ map }: { map: string }) {
  const photo = PHOTOS[`./maps/${map.split(" ")[0].toLowerCase()}.webp`];
  return photo ? <img className="map-tile" src={photo} alt="" draggable={false} /> : <span className="map-tile" aria-hidden>{map[0]}</span>;
}

export function Matches({ choose, settings, change }: { choose: (d: Demo[], s?: Summary, best?: boolean) => void; settings: Settings; change: (s: Partial<Settings>) => void }) {
  const [limit, setLimit] = useState(80);
  const [report, setReport] = useState<Demo | null>(null);
  const [demos, setDemos] = useState<Demo[] | null>(null);
  const [problem, setProblem] = useState("");
  const [steam, setSteam] = useState({ busy: false, problem: "" });
  const [code, setCode] = useState("");
  const [tab, setTab] = useState(lastTab);
  const [picked, setPicked] = useState(lastPicked);
  lastPicked = picked;
  const [, redraw] = useState(0);
  const notify = useNotify(), attempt = useTry();

  const here = useRef(true);
  useEffect(() => {
    here.current = true;
    const on = listen<[string, number]>("download", ({ payload: [path, percent] }) => {
      downloads.set(path, percent);
      redraw((n) => n + 1);
    });
    return () => { here.current = false; void on.then((off) => off()); };
  }, []);

  const load = () => api.demos().then((d) => { setProblem(""); setDemos(d); }, (e) => { setProblem(String(e)); setDemos([]); });
  const ask = async () => {
    asked = true;
    setSteam({ busy: true, problem: "" });
    const problem = await api.refreshMatches().then(() => "", String);
    setSteam({ busy: false, problem });
    await load();
  };
  useEffect(() => {
    void load();
    if (!asked) void ask();
    const on = listen("finished", () => void load()); // the matches of that video are marked
    return () => void on.then((off) => off());
  }, []);

  // Finish an in-flight summary, then leave the remaining demos for when the
  // user comes back. Recording and downloads run independently.
  const [visible, setVisible] = useState(false);
  useEffect(() => watchShown(setVisible), []);
  useEffect(() => {
    if (!visible) return;
    let live = true;
    (async () => {
      for (const d of demos ?? []) {
        if (!live) return;
        if (!d.ready || summaries.has(d.path)) continue;
        let request = pending.get(d.path);
        if (!request) {
          request = api.summary(d.path).catch(() => "bad" as const);
          pending.set(d.path, request);
        }
        summaries.set(d.path, await request);
        pending.delete(d.path);
        if (live) redraw((n) => n + 1);
      }
    })();
    return () => { live = false; };
  }, [demos, visible]);

  const download = (d: Demo) => attempt(async () => {
    if (downloads.has(d.path)) return;
    downloads.set(d.path, 0);
    redraw((n) => n + 1);
    const done = await api.downloadDemo(d.path).finally(() => { downloads.delete(d.path); redraw((n) => n + 1); });
    if (here.current) setReport(current => current?.path === d.path ? done : current);
    notify(tr(`The match${d.info?.map ? ` on ${d.info.map}` : ""} was downloaded.`, `A partida${d.info?.map ? ` na ${d.info.map}` : ""} foi baixada.`));
    if (here.current) await load();
  });
  const pick = (d: Demo) => {
    if (!d.ready) return open(d);
    const s = summaries.get(d.path);
    choose([d], s === "bad" ? undefined : s);
  };
  const find = () => attempt(async () => {
    if (!code.trim()) return;
    const path = await api.findByCode((demos ?? []).filter((d) => !d.path.startsWith("history-")).map((d) => d.path), code);
    const d = demos?.find((x) => x.path === path);
    if (d) pick(d);
    else notify({ text: tr("That match is not on the list. Refresh the list, or download it in CS2 under Watch > Your Matches.", "Essa partida não está na lista. Atualize a lista ou baixe-a no CS2 em Assistir > Suas partidas."), kind: "error" });
  });
  const browse = () => attempt(async () => {
    const p = await pickFile({ filters: [{ name: tr("CS2 demo", "Demo do CS2"), extensions: ["dem", "bz2"] }] });
    if (typeof p === "string") pick(await api.openDemo(p));
  });

  const favorite = (d: Demo) => d.ready && settings.favorites.includes(d.name);
  const star = (d: Demo) => change({ favorites: favorite(d) ? settings.favorites.filter((n) => n !== d.name) : [...settings.favorites, d.name] });
  const shown = demos?.filter((d) => (tab === "favorites" ? favorite(d) : d.ready === (tab === "ready"))) ?? [];
  const count = (ready: boolean) => demos?.filter((d) => d.ready === ready).length ?? 0;
  const show = (t: Tab) => { lastTab = t; setTab(t); };
  const choosing = tab !== "history" ? picked : null;
  const chosen = (demos ?? []).filter((d) => d.ready && choosing?.includes(d.path)).sort((a, b) => a.date - b.date);
  const mark = (path: string) => setPicked((p) => p && (p.includes(path) ? p.filter((x) => x !== path) : [...p, path]));

  const opener = useRef<Element | null>(null);
  const open = (d: Demo) => { opener.current = document.activeElement; setReport(d); };
  useEffect(() => { if (!report) (opener.current as HTMLElement | null)?.focus({ preventScroll: true }); }, [report]);

  // The list stays under the report, hidden, to be where it was on the way back.
  return <>
    {report && <Report key={report.path} demo={report} close={() => setReport(null)}
      download={() => download(report)} percent={downloads.get(report.path)}
      highlights={() => choose([report], undefined, true)} />}
    <div className={`page ${choosing ? "choosing" : ""}`} hidden={!!report}>
      <header className="page-head">
        <h1>{tr("Matches", "Partidas")}</h1>
        <div className="actions">
          <label className="search">
            <Search size={14} aria-hidden />
            <input value={code} onChange={(e) => setCode(e.target.value)} onKeyDown={(e) => e.key === "Enter" && find()}
              placeholder={tr("Share code of the match", "Share code da partida")} aria-label={tr("Share code of the match", "Share code da partida")} spellCheck={false} />
          </label>
          <Button look="plain" aria-label={tr("Look for new matches", "Buscar partidas novas")} title={tr("Look for new matches", "Buscar partidas novas")} disabled={steam.busy} onClick={ask} icon={<RotateCw size={15} className={steam.busy ? "spin" : ""} />} />
          <Options title={tr("Video settings", "Ajustes dos vídeos")}><VideoSettings settings={settings} change={change} /></Options>
          <Button onClick={browse} icon={<FolderOpen size={15} />}>{tr("Open file…", "Abrir arquivo…")}</Button>
        </div>
      </header>
      <p className="history-state" role="status">{steam.busy ? tr("Getting your last matches from Steam…", "Buscando suas últimas partidas na Steam…") : steam.problem}</p>

      {demos === null && <div className="list" aria-busy>{Array.from({ length: 6 }, (_, i) => <div key={i} className="match skeleton" />)}</div>}
      {demos?.length === 0 && (
        <div className="empty">
          <h2>{problem || tr("No matches yet", "Nenhuma partida ainda")}</h2>
          <p>{tr("Your last matches show up here while Steam is open. You can also open a .dem file from this PC.", "Suas últimas partidas aparecem aqui com a Steam aberta. Também dá para abrir um arquivo .dem deste PC.")}</p>
          <Button look="primary" onClick={browse}>{tr("Open file…", "Abrir arquivo…")}</Button>
        </div>
      )}
      {!!demos?.length && (
        <div className="tabs">
          <Segmented label={tr("Matches", "Partidas")} value={tab} set={show} options={[["ready", tr(`Downloaded  ${count(true)}`, `Baixadas  ${count(true)}`)], ["favorites", tr(`Favorites  ${demos.filter(favorite).length}`, `Favoritos  ${demos.filter(favorite).length}`)], ["history", tr(`History  ${count(false)}`, `Histórico  ${count(false)}`)]]} />
          {tab !== "history" && shown.length > 1 && <Button look="plain" onClick={() => setPicked(picked ? null : [])}>{picked ? tr("Cancel", "Cancelar") : tr("Select several", "Selecionar várias")}</Button>}
        </div>
      )}
      {!!demos?.length && !shown.length && (
        <div className="empty">
          <h2>{EMPTY[tab][0]}</h2>
          <p>{EMPTY[tab][1]}</p>
          {tab === "ready" && <Button look="primary" onClick={() => show("history")}>{tr("See history", "Ver histórico")}</Button>}
        </div>
      )}
      {!!shown.length && (
        <div className="list">
          {(tab === "history" ? shown.slice(0, limit) : shown).map((d, n) => {
            const s = summaries.get(d.path), bad = s === "bad";
            const info = typeof s === "object" ? s : undefined, i = d.info;
            const map = info?.map || i?.map, percent = downloads.get(d.path);
            return (
              <Fragment key={d.path}>
              <Day of={d.date} after={shown[n - 1]?.date} />
              <div className="match-row">
              <button type="button" className="match" disabled={bad || percent !== undefined} title={d.name} onClick={() => (choosing ? mark(d.path) : pick(d))}
                role={choosing ? "checkbox" : undefined} aria-checked={choosing ? choosing.includes(d.path) : undefined}>
                {choosing && <span className="check" aria-hidden><Check size={12} strokeWidth={3.5} /></span>}
                <MapTile map={map ?? ""} />
                <span className="match-name">
                  <strong>{bad ? tr("Unreadable match", "Partida ilegível") : map || (d.ready && !info ? tr("Reading…", "Lendo…") : tr("Match", "Partida"))}</strong>
                  <small>{time(d.date)}</small>
                </span>
                {(d.used.includes("*") || (!!map && d.used.includes(map))) && <span className="badge used" title={tr("It already went into a video", "Já entrou em um vídeo")}><Film size={12} aria-hidden />{tr("In a video", "Em vídeo")}</span>}
                {i && <span className="kd" title={tr("Kills and deaths", "Kills e mortes")}><strong>{i.kills}</strong> / {i.deaths}</span>}
                {i ? <span className="score" title={tr("Your team : opponents", "Seu time : adversário")}>{i.score.join(" : ")}</span>
                  : info && <span className="score" title={tr("CT : T", "CT : TR")}>{info.score.replace(" x ", " : ")}</span>}
                <span className="length">{i || info ? mmss(i?.seconds ?? info!.duration) : ""}</span>
                <span className="match-end" style={choosing ? undefined : { minWidth: d.ready ? 100 : 150 }}>
                  {choosing ? null : d.ready ? <ChevronRight size={16} className="chevron" aria-hidden />
                    : percent === undefined ? <span className="get"><ChartNoAxesColumn size={15} aria-hidden />{d.can_download ? tr("Report & download", "Painel e download") : tr("Report only", "Só painel")}</span>
                    : <span className="getting"><Ring value={percent / 100} size={20} width={3} />{percent}%</span>}
                </span>
              </button>
              {d.ready && !choosing && <button type="button" className="star" style={{ right: 78 }} disabled={bad} title={tr("Match report", "Painel da partida")} aria-label={tr("Match report", "Painel da partida") + " · " + (map ?? d.name)} onClick={() => open(d)}><ChartNoAxesColumn size={17}/></button>}
              {d.ready && !choosing && (
                <button type="button" className="star" aria-pressed={favorite(d)} aria-label={tr(`Favorite: ${map ?? d.name}, ${when(d.date)}`, `Favorita: ${map ?? d.name}, ${when(d.date)}`)} title={favorite(d) ? tr("Remove from favorites", "Tirar dos favoritos") : tr("Add to favorites", "Favoritar")} onClick={() => star(d)}>
                  <Star size={17} aria-hidden />
                </button>
              )}
              </div>
              </Fragment>
            );
          })}
        </div>
      )}
      {tab === "history" && shown.length > limit && <Button className="more" onClick={() => setLimit(limit + 80)}>{tr("Show older matches", "Mostrar partidas anteriores")}</Button>}
      {choosing && (
        <footer className="generate">
          <div>
            <strong role="status">{chosen.length ? tr(`${chosen.length} ${chosen.length === 1 ? "match" : "matches"}`, `${chosen.length} ${chosen.length === 1 ? "partida" : "partidas"}`) : tr("Select the matches", "Marque as partidas")}</strong>
            <small>{chosen.length > 1 ? tr("The best plays of all of them, in a single video", "As melhores jogadas de todas, em um vídeo só") : tr("Choose two or more for the compilation", "Escolha duas ou mais para o compilado")}</small>
          </div>
          <Button look="primary" disabled={chosen.length < 2} onClick={() => choose(chosen)}>{tr("Choose the plays", "Escolher as jogadas")}</Button>
        </footer>
      )}
    </div>
  </>;
}

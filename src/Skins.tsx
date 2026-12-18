import { Ban, Check, ChevronLeft, Search } from "lucide-react";
import { type ReactNode, useEffect, useRef, useState } from "react";
import { api, type Item, type Settings, type SkinData, type Skin } from "./api";
import { Button, Segmented, useTry } from "./ui";
import { tr } from "./i18n";

const TABS: [string, string][] = [
  ["knife", tr("Knives", "Facas")], ["gloves", tr("Gloves", "Luvas")], ["rifle", "Rifles"], ["sniperrifle", "Snipers"], ["pistol", tr("Pistols", "Pistolas")], ["smg", "SMGs"], ["heavy", tr("Heavy", "Pesadas")], ["agent", tr("Agents", "Agentes")],
];
const RARITY: Record<string, string> = {
  uncommon: "#5e98d9", rare: "#4b69ff", mythical: "#8847ff", legendary: "#d32ce6", ancient: "#eb4b4b", contraband: "#e4ae39", immortal: "#e4ae39",
};
let data: SkinData | null = null; // the game's list only changes with the game
let lastTab = "knife";

const plain = (s: string) => s.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase();
const paintOf = (line = "") => Number(line.match(/paint=(\d+)/)?.[1] ?? -1);

function Tile({ image, name, detail, color, on, pick }: { image?: string; name: string; detail?: ReactNode; color?: string; on?: boolean; pick: () => void }) {
  return (
    <button type="button" className="skin" aria-pressed={on} onClick={pick}>
      {image ? <img src={`http://skin.localhost/${image}`} alt="" loading="lazy" draggable={false} /> : <span className="no-skin"><Ban size={34} strokeWidth={1.5} aria-hidden /></span>}
      <strong className="ellipsis">{name}</strong>
      <small className="ellipsis">{color && detail && <i style={{ background: color }} />}{detail}</small>
      {on && <span className="skin-on"><Check size={13} strokeWidth={3} aria-hidden /></span>}
    </button>
  );
}

export function Skins({ settings, change }: { settings: Settings; change: (s: Partial<Settings>) => void }) {
  const [, loaded] = useState(0);
  const [problem, setProblem] = useState("");
  const [tab, setTab] = useState(lastTab);
  const [open, setOpen] = useState<Item | null>(null);
  const [text, setText] = useState("");
  const page = useRef<HTMLDivElement>(null);
  const attempt = useTry();
  useEffect(() => { if (!data) attempt(() => api.skins().then((d) => { data = d; loaded(1); }, (e) => { setProblem(String(e)); })); }, []);
  useEffect(() => { page.current?.scrollTo({ top: 0 }); setText(""); }, [tab, open]);

  const picks = settings.skins ?? data?.picks ?? {};
  const keyOf = (i: Item) => (i.kind === "gun" ? `gun ${i.def}` : i.kind);
  const set = (key: string, line: string | null) => {
    const next = { ...picks };
    if (line) next[key] = line; else delete next[key];
    change({ skins: next });
  };
  const chosen = (i: Item): Skin | undefined => {
    const line = picks[keyOf(i)];
    if (!line || (i.kind !== "gun" && !line.startsWith(`${i.def} `))) return;
    return i.skins.find((s) => s.paint === paintOf(line));
  };
  const choose = (i: Item, s: Skin) => set(keyOf(i), `${i.kind === "gun" ? "" : `${i.def} `}paint=${s.paint} wear=${s.wear.toFixed(6)} seed=0 stattrak=-1`);

  const items = data?.catalog.items.filter((i) => (tab === "heavy" ? ["shotgun", "machinegun"] : [tab]).includes(i.group)) ?? [];
  const found = (...names: string[]) => names.some((n) => plain(n).includes(plain(text.trim())));
  const search = (label: string) => (
    <label className="search"><Search size={14} aria-hidden /><input value={text} onChange={(e) => setText(e.target.value)} placeholder={label} aria-label={label} /></label>
  );

  return (
    <div className="page" ref={page}>
      {open ? <>
        <button type="button" className="back" onClick={() => setOpen(null)}><ChevronLeft size={16} aria-hidden />Skins</button>
        <header className="page-head"><h1>{open.name}</h1>{search(tr("Search skins", "Buscar skin"))}</header>
        <div className="skin-grid">
          {!text && <Tile image={open.image} name={tr("No change", "Sem trocar")} detail={tr("The one you used in the match", "A que você usou na partida")} on={!picks[keyOf(open)]} pick={() => set(keyOf(open), null)} />}
          {open.skins.filter((s) => found(s.name, s.en)).map((s) => (
            <Tile key={s.paint} image={s.image} name={s.name} detail={s.en === s.name ? "" : s.en} color={RARITY[s.rarity] ?? "#b0c3d9"} on={chosen(open) === s} pick={() => choose(open, s)} />
          ))}
        </div>
      </> : <>
        <header className="page-head">
          <div><h1>Skins</h1><p className="lead">{tr("What shows up in your hands in the next videos.", "O que aparece na sua mão nos próximos vídeos.")}</p></div>
          {tab === "agent" && search(tr("Search agents", "Buscar agente"))}
        </header>
        <div className="skin-tabs"><Segmented label={tr("Kind", "Tipo")} value={tab} set={(v) => { lastTab = v; setTab(v); }} options={TABS} /></div>
        {problem ? <div className="empty"><h2>{tr("Could not open the skins", "Não consegui abrir as skins")}</h2><p>{problem}</p><Button onClick={() => { setProblem(""); attempt(() => api.skins().then((d) => { data = d; loaded((n) => n + 1); }, (e) => setProblem(String(e)))); }}>{tr("Try again", "Tentar de novo")}</Button></div>
          : !data ? <div className="skin-grid">{Array.from({ length: 12 }, (_, i) => <span key={i} className="skin skeleton" />)}</div>
          : tab === "agent" ? ([["ct.agent", tr("When you are CT", "Quando você é CT"), true], ["t.agent", tr("When you are T", "Quando você é TR"), false]] as const).map(([key, title, ct]) => (
            <section key={key} className="skin-side">
              <h2>{title}</h2>
              <div className="skin-grid">
                {!text && <Tile name={tr("No change", "Sem trocar")} detail={tr("The one you used in the match", "O que você usou na partida")} on={!picks[key]} pick={() => set(key, null)} />}
                {data!.catalog.agents.filter((a) => a.ct === ct && found(a.name)).map((a) => {
                  const [name, group] = a.name.split(" | ");
                  return <Tile key={a.model} image={a.image} name={name} detail={group} color={RARITY[a.rarity]} on={picks[key] === a.model} pick={() => set(key, a.model)} />;
                })}
              </div>
            </section>
          ))
          : <div className="skin-grid">
            {items.map((i) => {
              const s = chosen(i);
              return <Tile key={i.def} image={s?.image || i.image || i.skins[0].image} name={i.name} detail={s?.name ?? (i.kind === "gun" ? tr("No change", "Sem trocar") : "")} color={s && (RARITY[s.rarity] ?? "#b0c3d9")} on={i.kind !== "gun" && !!s} pick={() => setOpen(i)} />;
            })}
          </div>}
        <p className="note">{tr("When you change a skin, the matches you already recorded are recorded again for the next video. A weapon you picked up from another player keeps that player's skin.", "Ao trocar uma skin, as partidas que você já gravou são gravadas de novo no próximo vídeo. Uma arma que você pegou de outro jogador continua com a skin dele.")}</p>
      </>}
    </div>
  );
}

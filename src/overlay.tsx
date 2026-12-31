import { type CSSProperties, lazy, Suspense, useEffect, useState } from "react";
import { createRoot } from "react-dom/client";
import { X } from "lucide-react";
import { keyName, type Settings } from "./api";
import { tr } from "./i18n";
import { leave, restore, useKept } from "./kept";
import { Notify } from "./ui";
import "./styles.css";
import { Dock, options, toggle, tools, type Options, type Tool } from "./Dock";

const Nades = lazy(() => import("./Nades").then(m => ({default: m.Nades})));
const Optimize = lazy(() => import("./Optimize").then(m => ({default: m.Optimize})));
const Strategies = lazy(() => import("./Strategies"));
const Stats = lazy(() => import("./Stats").then(m => ({default: m.Stats})));
const Replay = lazy(() => import("./Replay").then(m => ({default: m.Replay})));
const ClipSettings = lazy(() => import("./SettingsPage").then(m => ({default: m.ClipSettings})));
const loading = <p>{tr("Loading…", "Carregando…")}</p>;

function SettingsPanel({ page }: { page: "clips" | "replay" | "optimize" }) {
  const [settings, set] = useState<Settings>();
  const [channel] = useState(() => new BroadcastChannel("recorder-options"));
  useEffect(() => {
    channel.onmessage = e => set(e.data);
    channel.postMessage("read");
    return () => channel.close();
  }, [channel]);
  if (!settings) return loading;
  const change = (patch: Partial<Settings>) => {
    set(s => ({ ...s!, ...patch }));
    channel.postMessage(patch);
  };
  if (page === "optimize") return <Optimize settings={settings} change={change} />;
  return page === "replay" ? <Replay settings={settings} change={change} /> : <ClipSettings settings={settings} change={change} />;
}

function Overlay({ initial }: { initial: Options }) {
  const [last, set] = useKept<Tool | "bar">("page", "bar");
  const page = last !== "bar" && initial.hidden.includes(last) ? "bar" : last;
  const go = (next: Tool | "bar") => { leave(); set(next); };
  const [message, say] = useState("");
  const close = () => toggle().catch(e => say(String(e)));
  const choose = (id: Tool) => { say(""); go(page === id ? "bar" : id); };
  useEffect(() => {
    const escape = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !e.defaultPrevented && !e.repeat) {
        e.preventDefault(); // or the search box empties itself on the way out
        void close();
      }
    };
    window.addEventListener("keydown", escape);
    return () => window.removeEventListener("keydown", escape);
  }, []);
  const nades = ["maps","nades","favorites","exec"].includes(page);
  const panel = page === "notes" ? "" : page === "clips" || page === "replay" ? " ov-wide ov-recorder" : " ov-wide";
  return <Notify.Provider value={n => say(typeof n === "string" ? n : n.text)}>
    <main className="ov" style={{backgroundColor:`rgb(4 7 12 / ${initial.dim}%)`, "--size":initial.size} as CSSProperties} onClick={e => { if (e.target === e.currentTarget) void close(); }}>
      {page !== "bar" && <section className={"ov-panel" + panel}>
        <header><h2>{tools.find(([id]) => id === page)?.[1]}</h2><small>{keyName(initial.key)}</small>
          <button aria-label={tr("Close panel","Fechar painel")} onClick={() => go("bar")}><X size={17} /></button>
        </header>
        {page === "notes" && <textarea autoFocus spellCheck={false} aria-label={tr("Notes","Notas")} placeholder={tr("Write a note…", "Escreva uma nota…")} defaultValue={localStorage.getItem("ov-notes") ?? ""} maxLength={8000} onChange={e => localStorage.setItem("ov-notes", e.target.value)} />}
        <Suspense fallback={loading}>
          {nades && <Nades key={page} mode={page} />}
          {page === "strategies" && <Strategies />}
          {page === "stats" && <Stats />}
          {(page === "clips" || page === "replay" || page === "optimize") && <SettingsPanel page={page} />}
        </Suspense>
      </section>}
      {message && <button className="ov-note" onClick={() => say("")}>{message}</button>}
      <Dock hidden={initial.hidden} page={page} choose={choose} close={close} />
    </main>
  </Notify.Provider>;
}

document.documentElement.style.colorScheme = "dark";
const root = createRoot(document.getElementById("root")!);
Promise.all([options(), restore()]).then(([initial]) => root.render(<Overlay initial={initial} />),
  e => root.render(<button className="ov-note" onClick={() => void toggle()}>{String(e)} ×</button>));

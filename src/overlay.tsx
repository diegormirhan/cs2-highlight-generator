import { lazy, Suspense, useEffect, useState } from "react";
import { createRoot } from "react-dom/client";
import { X } from "lucide-react";
import { keyName, type Settings } from "./api";
import { tr } from "./i18n";
import { Notify } from "./ui";
import "./styles.css";
import { Dock, options, toggle, tools, type Options, type Tool } from "./Dock";
import { Nades } from "./Nades";

const Strategies = lazy(() => import("./Strategies"));
const Stats = lazy(() => import("./Stats").then(m => ({default: m.Stats})));
const Replay = lazy(() => import("./Replay").then(m => ({default: m.Replay})));
const ClipSettings = lazy(() => import("./SettingsPage").then(m => ({default: m.ClipSettings})));
const loading = <p>{tr("Loading…", "Carregando…")}</p>;

function Recorder({ replay }: { replay: boolean }) {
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
  return replay ? <Replay settings={settings} change={change} /> : <ClipSettings settings={settings} change={change} />;
}

function Overlay({ initial }: { initial: Options }) {
  const [page, set] = useState(initial.page !== "bar" && initial.hidden.includes(initial.page) ? "bar" : initial.page);
  const [message, say] = useState("");
  const close = () => toggle().catch(e => say(String(e)));
  const choose = (id: Tool) => { say(""); set(page === id ? "bar" : id); };
  useEffect(() => {
    const escape = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !e.defaultPrevented && !e.repeat) void close();
    };
    window.addEventListener("keydown", escape);
    return () => window.removeEventListener("keydown", escape);
  }, []);
  const nades = ["maps","nades","favorites","exec"].includes(page);
  return <Notify.Provider value={n => say(typeof n === "string" ? n : n.text)}>
    <main className="ov" style={{backgroundColor:`rgb(4 7 12 / ${initial.dim}%)`}} onClick={e => { if (e.target === e.currentTarget) void close(); }}>
      {page !== "bar" && <section className={"ov-panel" + (page === "notes" ? "" : nades || page === "strategies" || page === "stats" ? " ov-wide" : " ov-wide ov-recorder")}>
        <header><h2>{tools.find(([id]) => id === page)?.[1]}</h2><small>{keyName(initial.key)}</small>
          <button aria-label={tr("Close panel","Fechar painel")} onClick={() => set("bar")}><X size={17} /></button>
        </header>
        {nades && <Nades key={page} mode={page} />}
        {page === "notes" && <textarea autoFocus spellCheck={false} aria-label={tr("Notes","Notas")} placeholder={tr("Write a note…", "Escreva uma nota…")} defaultValue={localStorage.getItem("ov-notes") ?? ""} maxLength={8000} onChange={e => localStorage.setItem("ov-notes", e.target.value)} />}
        <Suspense fallback={loading}>
          {page === "strategies" && <Strategies />}
          {page === "stats" && <Stats />}
          {(page === "clips" || page === "replay") && <Recorder replay={page === "replay"} />}
        </Suspense>
      </section>}
      {message && <button className="ov-note" onClick={() => say("")}>{message}</button>}
      <Dock hidden={initial.hidden} page={page} choose={choose} close={close} />
    </main>
  </Notify.Provider>;
}

document.documentElement.style.colorScheme = "dark";
const root = createRoot(document.getElementById("root")!);
options().then(initial => root.render(<Overlay initial={initial} />),
  e => root.render(<button className="ov-note" onClick={() => void toggle()}>{String(e)} ×</button>));

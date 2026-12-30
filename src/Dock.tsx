import { invoke } from "@tauri-apps/api/core";
import { Waypoints, Gauge, Bomb, ChartNoAxesColumn, History, Layers, Map, Scissors, Star, StickyNote, X } from "lucide-react";
import { tr } from "./i18n";
import "./overlay.css";

export const tools = [
  ["maps", tr("Maps", "Mapas"), Map],
  ["nades", "Nades", Bomb],
  ["favorites", tr("Favorites", "Favoritas"), Star],
  ["exec", "Exec", Layers],
  ["strategies", tr("Strategies", "Estratégias"), Waypoints],
  ["notes", tr("Notes", "Notas"), StickyNote],
  ["stats", "Stats", ChartNoAxesColumn],
  ["clips", "Clips", Scissors],
  ["replay", "Replay Buffer", History],
  ["optimize", tr("Optimization", "Otimização"), Gauge],
] as const;
export type Tool = typeof tools[number][0];
export type Options = { on: boolean; key: string; page: Tool | "bar"; hidden: Tool[]; dim: number };
export const options = (next?: Options) => invoke<Options>("overlay_options", { next: next ?? null });
export const toggle = () => invoke<void>("overlay_toggle");

export function Dock({ page, hidden, choose, close }: { hidden: Tool[]; page: string; choose: (tool: Tool) => void; close: () => void }) {
  return <div className="ov-dock" role="group" aria-label="Overlay">
    {tools.filter(([id]) => !hidden.includes(id)).map(([id, name, Icon]) => <button key={id} aria-label={name} aria-pressed={id === page} onClick={() => choose(id)}>
      <Icon /><span>{name}</span>
    </button>)}
    <button aria-label={tr("Close", "Fechar")} onClick={close}><X /><span>Esc</span></button>
  </div>;
}

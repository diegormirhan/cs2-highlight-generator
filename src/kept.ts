import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";

// What the overlay had open. Its window is destroyed at each close, so the engine keeps this until the app quits.
// Outside the overlay there is nothing to restore and `useKept` is a plain state.
let kept: Record<string, unknown> | undefined;
const save = () => void invoke("overlay_place", { next: JSON.stringify(kept) }).catch(() => {});

export const restore = async () => { kept = JSON.parse(await invoke<string>("overlay_place", { next: null }) || "{}"); };
/** Another page starts clean: only the one left open comes back. */
export const leave = () => { kept = {}; };

export function useKept<T>(key: string, initial: T) {
  const state = useState<T>(() => kept && key in kept ? kept[key] as T : initial);
  const [value] = state;
  useEffect(() => {
    if (!kept || kept[key] === value) return;
    kept[key] = value;
    save();
  }, [key, value]);
  return state;
}

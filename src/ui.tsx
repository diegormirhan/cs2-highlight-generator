// Small set of controls on top of Radix (behavior, keyboard, accessibility) and Motion (springs).
import { open as pickFile } from "@tauri-apps/plugin-dialog";
import { Check, ChevronRight, ChevronsUpDown, Copy, Minus, Plus, Settings as Gear, X } from "lucide-react";
import { motion, type Transition } from "motion/react";
import { AlertDialog, Dialog, Select as RSelect, Slider as RSlider, Switch as RSwitch } from "radix-ui";
import { type ButtonHTMLAttributes, createContext, type ReactNode, useContext, useEffect, useId, useRef, useState } from "react";
import { api, day } from "./api";
import { locale, tr } from "./i18n";

export const spring: Transition = { type: "spring", bounce: 0, duration: 0.35 };

export type Note = { text: string; kind?: "error" | "info"; undo?: () => void };
export const Notify = createContext<(n: Note | string) => void>(() => {});
export const useNotify = () => useContext(Notify);

/** Runs `fn` and shows its error to the user. */
export function useTry() {
  const notify = useNotify();
  return (fn: () => Promise<unknown>) => void fn().catch((e) => notify({ text: String(e), kind: "error" }));
}

type ButtonProps = ButtonHTMLAttributes<HTMLButtonElement> & { look?: "primary" | "plain" | "danger"; icon?: ReactNode };
export const Button = ({ look, icon, children, className = "", ...p }: ButtonProps) => (
  <button type="button" className={`btn ${look ?? ""} ${className}`} {...p}>{icon}{children}</button>
);

export function Switch({ on, set, label, disabled }: { on: boolean; set: (v: boolean) => void; label: string; disabled?: boolean }) {
  return (
    <RSwitch.Root className="switch" checked={on} onCheckedChange={set} aria-label={label} disabled={disabled}>
      <RSwitch.Thumb className="thumb" />
    </RSwitch.Root>
  );
}

export function Segmented<T extends string>({ value, set, options, label }: { value: T; set: (v: T) => void; options: [T, string][]; label: string }) {
  const id = useId();
  return (
    <div className="segmented" role="radiogroup" aria-label={label}>
      {options.map(([v, text]) => (
        <button key={v} type="button" role="radio" aria-checked={v === value} onClick={() => set(v)}>
          {v === value && <motion.span layoutId={id} className="pill" transition={spring} />}
          <span>{text}</span>
        </button>
      ))}
    </div>
  );
}

export function Select({ value, set, options, label, placeholder, preview }: { preview?: (id: string) => ReactNode; value: string; set: (v: string) => void; options: [string, string][]; label: string; placeholder?: string }) {
  return (
    <RSelect.Root value={value} onValueChange={set}>
      <RSelect.Trigger className="select" aria-label={label}>
        <span className="ellipsis"><RSelect.Value placeholder={placeholder} /></span>
        <RSelect.Icon><ChevronsUpDown size={13} /></RSelect.Icon>
      </RSelect.Trigger>
      <RSelect.Portal>
        <RSelect.Content className="menu" position="popper" sideOffset={6} collisionPadding={12}>
          <RSelect.Viewport>
            {options.map(([v, text]) => (
              <RSelect.Item key={v} value={v} className="item">
                <span className="tick"><RSelect.ItemIndicator><Check size={14} strokeWidth={2.5} /></RSelect.ItemIndicator></span>
                {preview?.(v)}
                <RSelect.ItemText>{text}</RSelect.ItemText>
              </RSelect.Item>
            ))}
          </RSelect.Viewport>
        </RSelect.Content>
      </RSelect.Portal>
    </RSelect.Root>
  );
}

const br = (n: number) => n.toLocaleString(locale);

export function Stepper({ value, set, min, max, step = 1, unit = "", label }: {
  value: number; set: (v: number) => void; min: number; max: number; step?: number; unit?: string; label: string;
}) {
  const go = (d: number) => set(Math.min(max, Math.max(min, Math.round((value + d) * 100) / 100)));
  return (
    <div className="stepper" role="group" aria-label={label}>
      <output aria-live="polite">{br(value)}{unit}</output>
      <span>
        <button type="button" aria-label={tr(`Decrease: ${label}`, `Diminuir: ${label}`)} disabled={value <= min} onClick={() => go(-step)}><Minus size={13} /></button>
        <button type="button" aria-label={tr(`Increase: ${label}`, `Aumentar: ${label}`)} disabled={value >= max} onClick={() => go(step)}><Plus size={13} /></button>
      </span>
    </div>
  );
}

export function Slider({ value, set, min, max, step, label, format }: {
  value: number; set: (v: number) => void; min: number; max: number; step: number; label: string; format: (v: number) => string;
}) {
  return (
    <div className="slider-row">
      <RSlider.Root className="slider" value={[value]} onValueChange={([v]) => set(v)} min={min} max={max} step={step}>
        <RSlider.Track className="track"><RSlider.Range className="range" /></RSlider.Track>
        <RSlider.Thumb className="knob" aria-label={label} />
      </RSlider.Root>
      <output>{format(value)}</output>
    </div>
  );
}

/** Rounded list of settings, like System Settings. */
export const Group = ({ title, note, children }: { title?: string; note?: ReactNode; children: ReactNode }) => (
  <section className="group">
    {title && <h2>{title}</h2>}
    <div className="rows">{children}</div>
    {note && <p className="note">{note}</p>}
  </section>
);

/** Button with the settings of one tab, in a panel beside it. */
export const Options = ({ title, children }: { title: string; children: ReactNode }) => (
  <Dialog.Root>
    <Dialog.Trigger asChild><Button icon={<Gear size={15} aria-hidden />}>{tr("Settings", "Ajustes")}</Button></Dialog.Trigger>
    <Dialog.Portal>
      <Dialog.Overlay className="scrim" />
      <Dialog.Content className="drawer" aria-describedby={undefined} onEscapeKeyDown={(e) => { if ((e.target as Element).closest?.("[data-listening]")) e.preventDefault(); /* Esc gives up choosing a shortcut */ }}>
        <header><Dialog.Title>{title}</Dialog.Title><Dialog.Close asChild><Button look="plain" aria-label={tr("Close", "Fechar")} icon={<X size={18} />} /></Dialog.Close></header>
        <div>{children}</div>
      </Dialog.Content>
    </Dialog.Portal>
  </Dialog.Root>
);

/** Rows of a Group that stay closed until asked for. */
export const Fold = ({ label, hint, children }: { label: string; hint?: string; children: ReactNode }) => (
  <details className="fold">
    <summary className="row"><div className="row-text"><span>{label}</span>{hint && <small>{hint}</small>}</div><ChevronRight size={14} aria-hidden /></summary>
    {children}
  </details>
);

export const Row = ({ label, hint, children }: { label: string; hint?: string; children: ReactNode }) => (
  <div className="row">
    <div className="row-text"><span>{label}</span>{hint && <small>{hint}</small>}</div>
    {children}
  </div>
);

/** Title of a day in a list sorted by date: shows up where the day changes. */
export const Day = ({ of, after }: { of: number; after?: number }) => (after !== undefined && day(of) === day(after) ? null : <h2 className="day">{day(of)}</h2>);

/** Sizes of the whole app, in percent. */
export const ZOOMS = [80, 90, 100, 110, 125, 150];

/** The colors of the app; what each one changes is in styles.css, by `data-accent`. */
export const ACCENTS: Record<string, [name: string, sample: string]> = {
  orange: [tr("Orange", "Laranja"), "#ff9f0a"], yellow: [tr("Yellow", "Amarelo"), "#ffd60a"], green: [tr("Green", "Verde"), "#34d27b"], cyan: [tr("Cyan", "Ciano"), "#35cfe0"],
  blue: [tr("Blue", "Azul"), "#4aa8ff"], purple: [tr("Purple", "Roxo"), "#b18cff"], pink: [tr("Pink", "Rosa"), "#ff7eb6"], gray: [tr("Gray", "Cinza"), "#c7c7cf"],
};

export const SwitchRow = ({ label, hint, on, set, disabled }: { label: string; hint?: string; on: boolean; set: (v: boolean) => void; disabled?: boolean }) => (
  <Row label={label} hint={hint}><Switch on={on} set={set} label={label} disabled={disabled} /></Row>
);

export function PathRow({ label, value, set, file, empty, clear = tr("Automatic", "Automático") }: {
  label: string; value: string; set: (v: string) => void; file?: { name: string; extensions: string[] }; empty: string; clear?: string;
}) {
  const attempt = useTry();
  const choose = () => attempt(async () => {
    const p = await pickFile({ directory: !file, defaultPath: value || undefined, filters: file && [file] });
    if (typeof p === "string") set(p);
  });
  return (
    <div className="row">
      <div className="row-text"><span>{label}</span><small className="ellipsis" title={value}>{(file ? value.split(/[\\/]/).pop() : value) || empty}</small></div>
      {value && empty && <Button look="plain" onClick={() => set("")}>{clear}</Button>}
      <Button onClick={choose}>{tr("Choose…", "Escolher…")}</Button>
    </div>
  );
}

export function CopyButton({ text, label }: { text: string; label: string }) {
  const [done, setDone] = useState(false);
  const attempt = useTry();
  useEffect(() => {
    if (!done) return;
    const t = setTimeout(() => setDone(false), 1400);
    return () => clearTimeout(t);
  }, [done]);
  return (
    <Button className="copy" aria-label={tr(`Copy ${label}`, `Copiar ${label}`)} icon={done ? <Check size={14} /> : <Copy size={14} />}
      onClick={() => attempt(() => navigator.clipboard.writeText(text).then(() => setDone(true)))}>
      {done ? tr("Copied", "Copiado") : tr("Copy", "Copiar")}
    </Button>
  );
}

const kept = new Map<string, string>(); // small pictures, ready when the user comes back to the page

type PictureProps = { path: string; version?: number; alt?: string; load?: (path: string) => Promise<ArrayBuffer>; keep?: boolean };

/** Local picture. `version` forces a new read when the file changed under the same name. */
export function Picture({ path, version = 0, alt = "", load = api.image, keep = false }: PictureProps) {
  const id = `${path} ${version}`;
  const [url, setUrl] = useState(() => (keep && kept.get(id)) || "");
  const placeholder = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const ready = keep && kept.get(id);
    if (ready) return setUrl(ready);
    let live = true, made = "";
    const read = () => load(path).then((b) => {
      if (!live) return;
      made = URL.createObjectURL(new Blob([b]));
      if (keep) kept.set(id, made);
      setUrl(made);
    }, () => live && setUrl(""));
    const observer = new IntersectionObserver(([entry]) => {
      if (!live || !entry.isIntersecting) return;
      observer.disconnect();
      read();
    }, { rootMargin: "320px" });
    if (path && placeholder.current) observer.observe(placeholder.current);
    else if (path) read();
    return () => { live = false; observer.disconnect(); if (made && !keep) URL.revokeObjectURL(made); };
  }, [id]);
  return url && path ? <img src={url} alt={alt} draggable={false} decoding="async" /> : <div ref={placeholder} className="no-picture" />;
}

export function Confirm({ open, close, title, text, action, cancel, run, look = "danger" }: { open: boolean; close: () => void; title: string; text: string; action: string; cancel: string; run: () => void; look?: "primary" | "danger" }) {
  return (
    <AlertDialog.Root open={open} onOpenChange={(v) => !v && close()}>
      <AlertDialog.Portal>
        <AlertDialog.Overlay className="scrim" />
        <AlertDialog.Content className="alert">
          <img src={new URL("./icon.svg", import.meta.url).href} alt="" width={52} height={52} />
          <AlertDialog.Title>{title}</AlertDialog.Title>
          <AlertDialog.Description>{text}</AlertDialog.Description>
          <div className="alert-actions">
            <AlertDialog.Action asChild><Button look={look} onClick={run}>{action}</Button></AlertDialog.Action>
            <AlertDialog.Cancel asChild><Button>{cancel}</Button></AlertDialog.Cancel>
          </div>
        </AlertDialog.Content>
      </AlertDialog.Portal>
    </AlertDialog.Root>
  );
}

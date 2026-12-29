// Liquid Glass, like the one of iOS: panes that bend what is behind them near the edge, as thick glass does, with little blur.
// What is behind the window comes through it, live and with little blur, by Windows itself (glass.rs), and styles.css gives it a tone. A page
// cannot bend that, only what is in it: so the panes are the ones that float over the page. A picture of the screen could be bent, but it is
// always late, and it shows.
import { Effect, getCurrentWindow } from "@tauri-apps/api/window";
import { api } from "./api";

/** What bends what is under it: never glass over glass. */
const PANES = ".generate, .toast, .offer, .menu, .alert, .sheet, .drawer, .player-bar";
const INDEX = 1.5, EDGE = 26, DEPTH = 26, BASE = 30; // refraction of glass; pixels of the curved edge, its height and the flat glass under it

/** How many pixels towards the middle a ray lands, from the edge (0) to where the pane gets flat (1). Snell's law on a squircle. */
const BEND = Array.from({ length: 256 }, (_, i) => {
  const u = 1 - (i + 0.5) / 256, rise = (1 - u ** 4) ** 0.25, slope = ((DEPTH / EDGE) * u ** 3) / rise ** 3;
  const cos = 1 / Math.hypot(1, slope), k = 1 / INDEX, along = k * cos - Math.sqrt(1 - k * k * (1 - cos * cos));
  return ((-along * slope * cos) / (k - along * cos)) * (DEPTH * rise + BASE);
});
const MOST = Math.max(...BEND);

/** The picture that tells `feDisplacementMap` where each pixel of a pane comes from: red is x, green is y, 128 is "from here". */
function lens(w: number, h: number, corner: number) {
  const r = Math.min(Math.max(corner, EDGE), w / 2, h / 2); // the edge needs room to curve, also in a square corner
  const canvas = document.createElement("canvas"), c = canvas.getContext("2d")!;
  [canvas.width, canvas.height] = [w, h];
  const picture = c.createImageData(w, h), all = new Uint32Array(picture.data.buffer).fill(0xff008080), edge = Math.min(EDGE, r);
  for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) {
    // from the part of the pane that no corner rounds to this pixel: it points out of the edge
    const dx = x + 0.5 - Math.min(Math.max(x + 0.5, r), w - r), dy = y + 0.5 - Math.min(Math.max(y + 0.5, r), h - r), far = Math.hypot(dx, dy);
    if (!far) { x = Math.max(x, Math.ceil(w - r) - 1); continue; } // the flat middle
    if (r - far >= edge) continue;
    const move = (127 * BEND[Math.max(0, Math.floor(((r - far) / edge) * 256))]) / MOST / far;
    all[y * w + x] = 0xff000000 | (Math.round(128 - move * dy) << 8) | Math.round(128 - move * dx);
  }
  c.putImageData(picture, 0, 0);
  return canvas.toDataURL();
}

const filters = document.createElementNS("http://www.w3.org/2000/svg", "svg");
filters.style.cssText = "position:fixed;width:0;height:0";
filters.setAttribute("aria-hidden", "true");
let last = 0;

/** Gives `el` a lens of its size. Until it is ready, the plain blur of styles.css is there. */
async function fit(el: HTMLElement) {
  const { offsetWidth: w, offsetHeight: h } = el;
  if (!filters.isConnected || !el.isConnected || !w || !h) return;
  const css = getComputedStyle(el), r = parseFloat(css.borderTopLeftRadius) || 0, frost = parseFloat(css.getPropertyValue("--frost")) || 2;
  const size = `${w} ${h} ${r} ${frost}`;
  if (el.dataset.lens === size) return;
  el.dataset.lens = size;
  const map = lens(w, h, r), image = new Image();
  image.src = map;
  await image.decode(); // or the first frames would have no map, and the picture would jump
  if (el.dataset.lens !== size) return; // it changed again meanwhile
  const id = `lens${++last}`;
  filters.insertAdjacentHTML("beforeend", `<filter id="${id}" x="0" y="0" width="${w}" height="${h}" filterUnits="userSpaceOnUse" color-interpolation-filters="sRGB">
    <feGaussianBlur in="SourceGraphic" stdDeviation="${frost}" result="soft"/>
    <feImage href="${map}" x="0" y="0" width="${w}" height="${h}" preserveAspectRatio="none" result="lens"/>
    <feDisplacementMap in="soft" in2="lens" scale="${(2 * MOST * 255) / 254}" xChannelSelector="R" yChannelSelector="G"/>
    <feColorMatrix type="saturate" values="1.5"/></filter>`);
  el.style.backdropFilter = `url(#${id})`;
  for (const f of [...filters.children]) if (![...document.querySelectorAll<HTMLElement>("[data-lens]")].some((x) => x.style.backdropFilter.includes(`#${f.id}"`))) f.remove();
}

const waiting = new Map<Element, number>();
/** At once the first time; while the window is being resized, only when it stops. */
const sizes = new ResizeObserver((all) => all.forEach(({ target }) => {
  const el = target as HTMLElement;
  if (!el.dataset.lens) return void fit(el);
  clearTimeout(waiting.get(el));
  waiting.set(el, window.setTimeout(() => { waiting.delete(el); void fit(el); }, 90));
}));
const panes = (node: Node) => node instanceof HTMLElement ? [...(node.matches(PANES) ? [node] : []), ...node.querySelectorAll<HTMLElement>(PANES)] : [];
const added = new MutationObserver((all) => all.forEach((m) => {
  m.addedNodes.forEach((n) => panes(n).forEach((el) => sizes.observe(el)));
  m.removedNodes.forEach((n) => panes(n).forEach((el) => sizes.unobserve(el)));
}));

const root = document.documentElement, night = matchMedia("(prefers-color-scheme: dark)");
/** Whether the theme is the dark one; with both, the one of Windows. */
const dark = () => { const s = getComputedStyle(root).colorScheme; return s.includes("dark") && (!s.includes("light") || night.matches); };
let now = "";

/** Goes from one look to the other smoothly (styles.css has the time), if there is a page to see and the person wants animations. */
function melt(change: () => void) {
  if (root.classList.contains("still") || !document.querySelector(".window")) return change();
  document.startViewTransition(change).ready.catch(() => {}); // the window is hidden: it changes at once
}

/** Refraction belongs to the controls. Only the desktop needs the Windows compositor. */
function components(on: boolean) {
  root.classList.toggle("flat", !on);
  if (root.classList.contains("liquid") === on) return;
  root.classList.toggle("liquid", on);
  if (on) {
    document.body.prepend(filters);
    added.observe(document.body, { childList: true, subtree: true });
    panes(document.body).forEach(el => sizes.observe(el));
  } else {
    added.disconnect();
    sizes.disconnect();
    waiting.forEach(timer => clearTimeout(timer));
    waiting.clear();
    document.querySelectorAll<HTMLElement>("[data-lens]").forEach(el => { delete el.dataset.lens; el.style.backdropFilter = ""; });
    filters.replaceChildren();
    filters.remove();
  }
}

async function background(on: boolean) {
  const theme = on ? (dark() ? "dark" : "light") : "";
  if (now === theme) return;
  now = theme;
  const native = await api.glass(on, theme === "dark");
  if (now !== theme) return;
  const frosted = on && !native;
  if (frosted !== root.classList.contains("frosted")) await getCurrentWindow().setEffects({ effects: [frosted ? Effect.Acrylic : Effect.Mica] });
  if (now !== theme) return;
  root.classList.toggle("frosted", frosted);
  if (root.classList.contains("desktop") !== on) melt(() => { root.classList.toggle("desktop", !!now); });
}
export function glass(design: boolean, desktop: boolean) {
  components(design);
  return background(desktop);
}
night.addEventListener("change", () => { if (now) void background(true); });

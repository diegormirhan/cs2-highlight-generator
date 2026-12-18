// YouTube thumbnails (1280x720), drawn on a canvas in the ways real CS2 highlight channels do it: the game's picture
// stays bright, text is flat and short, and the bottom right corner is left free (YouTube puts the length there).
import "@fontsource/anton/latin-400.css";
import "@fontsource/dm-serif-display/latin-400-italic.css";
import "@fontsource/montserrat/latin-700.css";
import "@fontsource/montserrat/latin-900-italic.css";
import "@fontsource/montserrat/latin-900.css";
import "@fontsource/permanent-marker/latin-400.css";
import { api, type ThumbSource } from "./api";
import { tr } from "./i18n";

const W = 1280, H = 720;

// `light` and `dark` are only for the color buttons.
export const PALETTES: Record<string, { label: string; light: string; dark: string; solid: string; ink: string }> = {
  amarelo: { label: tr("Yellow", "Amarelo"), light: "#fff04a", dark: "#ffd400", solid: "#ffe11a", ink: "#111111" },
  laranja: { label: tr("Orange", "Laranja"), light: "#ffd060", dark: "#ff6a00", solid: "#ffb020", ink: "#111111" },
  vermelho: { label: tr("Red", "Vermelho"), light: "#ff8a8a", dark: "#d1102f", solid: "#ff3b4a", ink: "#ffffff" },
  azul: { label: tr("Ice blue", "Azul gelo"), light: "#a8ecff", dark: "#1e6bff", solid: "#38b6ff", ink: "#08101f" },
  verde: { label: tr("Neon green", "Verde neon"), light: "#d4ff7a", dark: "#11c45a", solid: "#5df26a", ink: "#06170b" },
  roxo: { label: tr("Purple", "Roxo"), light: "#f0b8ff", dark: "#8a2be2", solid: "#b45cff", ink: "#ffffff" },
  rosa: { label: tr("Pink", "Rosa"), light: "#ffc2e2", dark: "#ff2d87", solid: "#ff5fa8", ink: "#ffffff" },
  dourado: { label: tr("Gold", "Dourado"), light: "#fff3b8", dark: "#b8860b", solid: "#e8c34a", ink: "#1a1400" },
  branco: { label: tr("White", "Branco"), light: "#ffffff", dark: "#bfc6d1", solid: "#ffffff", ink: "#111111" },
};
/** A redesigned style gets a new key: videos drawn with a key that is not here are drawn again when opened. */
export const STYLES: Record<string, string> = {
  mapas: tr("Maps", "Mapas"), mapasceu: tr("Maps in the sky", "Mapas no céu"), mapasdupla: tr("Two maps", "Dois mapas"), mapasjogador: tr("One player per map", "Um jogador por mapa"), mapasletras: tr("Maps in the letters", "Mapas nas letras"), mapasmeio: tr("Player in the number", "Jogador no número"), mapastraco: tr("Maps, slash", "Mapas, traço"),
  heroi2: tr("Hero", "Herói"), limpa2: tr("Clean", "Limpa"), estudio: tr("Studio", "Estúdio"), cartaz: tr("Poster", "Cartaz"), velocidade2: tr("Speed", "Velocidade"), contorno: tr("Outline", "Contorno"), vidro: tr("Glass", "Vidro"), editorial: "Editorial", chamada3: tr("Call", "Chamada"), ficha2: tr("Data sheet", "Ficha"), parede: tr("On the wall", "Na parede"),
  numero2: tr("Number", "Número"), marcador: tr("Marker", "Marcador"), etiqueta2: tr("Label", "Etiqueta"), classica2: tr("Classic", "Clássica"), cena: tr("Scene only", "Só a cena"),
};
export const styleOf = (path: string) => path.match(/thumb_\d+_(\w+)\.jpg$/)?.[1] ?? "";

type Font = { family: "mont" | "bold" | "italic" | "anton" | "marker" | "serif"; px: number; spacing?: number };
const CSS: Record<Font["family"], (px: number) => string> = {
  mont: (px) => `900 ${px}px Montserrat, 'Segoe UI Black', sans-serif`,
  bold: (px) => `700 ${px}px Montserrat, 'Segoe UI', sans-serif`,
  italic: (px) => `italic 900 ${px}px Montserrat, 'Segoe UI Black', sans-serif`,
  anton: (px) => `400 ${px}px Anton, Impact, sans-serif`,
  serif: (px) => `italic 400 ${px}px 'DM Serif Display', Georgia, serif`,
  marker: (px) => `400 ${px}px 'Permanent Marker', 'Segoe Print', cursive`,
};
export type Data = {
  player: string; map: string; kills: number; hs: number; clutches: number; best: string; pal: (typeof PALETTES)[string];
  img: ImageBitmap;
  scene: ImageBitmap[] | null; // no HUD: with the weapon, and without it
  me: Me | null; // my player seen from in front
  places: Place[]; // the maps chosen for a compilation
};
type Place = { scene: ImageBitmap[]; left: boolean; me: Me | null }; // `left`: the side of the weapon
type Me = { photo: ImageBitmap; cut: OffscreenCanvas; box: { x: number; y: number; w: number }; exposure: number };

const pixels = (img: ImageBitmap) => {
  const c = new OffscreenCanvas(img.width, img.height).getContext("2d")!;
  c.drawImage(img, 0, 0);
  return c.getImageData(0, 0, img.width, img.height);
};

/** The weapon alone: what changes between the picture with it and the one without. */
function cutWeapon([full, empty]: ImageBitmap[]) {
  const a = pixels(full), b = pixels(empty).data, { width: w, height: h } = a;
  const raw = new ImageData(w, h);
  for (let i = 0; i < b.length; i += 4) {
    const d = Math.max(Math.abs(a.data[i] - b[i]), Math.abs(a.data[i + 1] - b[i + 1]), Math.abs(a.data[i + 2] - b[i + 2]));
    raw.data[i + 3] = d > 16 ? 255 : 0;
  }
  // Closes the holes where the weapon has the color of what is behind it, and drops loose specks.
  const layer = (from: CanvasImageSource, blur: number, low: number) => {
    const c = new OffscreenCanvas(w, h).getContext("2d")!;
    c.filter = `blur(${blur}px)`;
    c.drawImage(from, 0, 0);
    const p = c.getImageData(0, 0, w, h);
    for (let i = 3; i < p.data.length; i += 4) p.data[i] = Math.min(255, Math.max(0, (p.data[i] - low) * 5));
    c.putImageData(p, 0, 0);
    c.filter = "none";
    return c;
  };
  const mask = new OffscreenCanvas(w, h).getContext("2d")!;
  mask.putImageData(raw, 0, 0);
  const closed = layer(layer(mask.canvas, 4, 70).canvas, 3, 150);
  closed.globalCompositeOperation = "source-in";
  closed.drawImage(full, 0, 0);
  const px = closed.getImageData(0, 0, w, h).data;
  let left = 0, all = 0;
  for (let i = 3, n = 0; i < px.length; i += 4, n++) if (px[i] > 128) { all++; if (n % w < w / 2) left++; }
  return { weapon: closed.canvas, left: left * 2 > all };
}

/** My player alone, cut out with the matte (the players on black): the largest of them, holes closed, edge softened. */
export function cutPlayer([photo, matte]: ImageBitmap[]): Me {
  const m = pixels(matte), { width: w, height: h } = m, n = w * h;
  let on = new Uint8Array(n);
  const level = new Uint8Array(n), seen256 = new Uint32Array(256);
  for (let i = 0; i < n; i++) seen256[(level[i] = Math.max(m.data[i * 4], m.data[i * 4 + 1], m.data[i * 4 + 2]))]++;
  const back = seen256.indexOf(Math.max(...seen256)); // the empty background: 0, or 16 when the video keeps TV levels
  for (let i = 0; i < n; i++) on[i] = level[i] > back + 10 ? 1 : 0;
  // A square of side 2r+1 around each pixel: all on (erode) or any on (dilate).
  const box = (a: Uint8Array, r: number, all: boolean) => {
    const pass = (src: Uint8Array, step: number, len: number, lines: number, gap: number) => {
      const out = new Uint8Array(n);
      for (let l = 0; l < lines; l++) {
        const base = l * gap;
        let sum = 0;
        for (let k = -r; k <= r; k++) sum += k >= 0 && k < len ? src[base + k * step] : 0;
        for (let k = 0; k < len; k++) {
          const want = Math.min(len - 1, k + r) - Math.max(0, k - r) + 1;
          out[base + k * step] = (all ? sum === want : sum > 0) ? 1 : 0;
          if (k - r >= 0) sum -= src[base + (k - r) * step];
          if (k + r + 1 < len) sum += src[base + (k + r + 1) * step];
        }
      }
      return out;
    };
    return pass(pass(a, 1, w, h, w), w, h, w, 1);
  };
  on = box(box(on, 3, false), 3, true); // closes the gaps of dark clothes
  const flood = (from: number[], ok: (i: number) => boolean, mark: Uint8Array) => {
    let count = 0;
    for (const s of from) if (ok(s) && !mark[s]) {
      const stack = [s];
      mark[s] = 1;
      while (stack.length) {
        const i = stack.pop()!, x = i % w;
        count++;
        for (const j of [x > 0 ? i - 1 : -1, x < w - 1 ? i + 1 : -1, i - w, i + w]) if (j >= 0 && j < n && !mark[j] && ok(j)) { mark[j] = 1; stack.push(j); }
      }
    }
    return count;
  };
  // the player in the middle, where the camera looks: a teammate or a victim may be in the picture too
  const seen = new Uint8Array(n), mid = (j: number) => Math.abs((j % w) / w - 0.5) < 0.2 && Math.abs(j / w / h - 0.5) < 0.3;
  let keep = new Uint8Array(n), most = -1;
  for (let i = 0; i < n; i++) if (on[i] && !seen[i]) {
    const part = new Uint8Array(n);
    flood([i], (j) => on[j] === 1, part);
    let size = 0;
    for (let j = 0; j < n; j++) if (part[j]) { seen[j] = 1; if (mid(j)) size++; }
    if (size > most) [most, keep] = [size, part];
  }
  const border = [...Array(w).keys()].flatMap((x) => [x, n - w + x]).concat([...Array(h).keys()].flatMap((y) => [y * w, y * w + w - 1]));
  const outside = new Uint8Array(n);
  flood(border, (j) => !keep[j], outside);
  for (let i = 0; i < n; i++) keep[i] = outside[i] ? 0 : 1; // holes belong to him
  keep = box(keep, 1, true);
  const p = pixels(photo), mask = new ImageData(w, h);
  let [x0, y0, x1, y1, light, count] = [w, h, 0, 0, 0, 0];
  for (let i = 0; i < n; i++) if (keep[i]) {
    const x = i % w, y = (i / w) | 0;
    [x0, y0, x1, y1] = [Math.min(x0, x), Math.min(y0, y), Math.max(x1, x), Math.max(y1, y)];
    light += (0.2126 * p.data[i * 4] + 0.7152 * p.data[i * 4 + 1] + 0.0722 * p.data[i * 4 + 2]) / 255;
    count++;
    mask.data[i * 4 + 3] = 255;
  }
  const cut = new OffscreenCanvas(w, h).getContext("2d")!, soft = new OffscreenCanvas(w, h).getContext("2d")!;
  soft.putImageData(mask, 0, 0);
  cut.filter = "blur(3px)"; // rounds the steps of the matte, then sharp again
  cut.drawImage(soft.canvas, 0, 0);
  const edge = cut.getImageData(0, 0, w, h);
  for (let i = 3; i < edge.data.length; i += 4) edge.data[i] = Math.min(255, Math.max(0, (edge.data[i] - 120) * 3));
  cut.putImageData(edge, 0, 0);
  Object.assign(cut, { filter: "none", globalCompositeOperation: "source-in" });
  cut.drawImage(photo, 0, 0);
  const k = W / w; // the pictures are 1280x720, but just in case
  return { photo, cut: cut.canvas, box: { x: x0 * k, y: y0 * k, w: (x1 - x0) * k }, exposure: Math.min(1.8, Math.max(1, 0.4 / Math.max(light / Math.max(count, 1), 0.01))) };
}

class Painter {
  constructor(public c: CanvasRenderingContext2D, public d: Data) {
    c.lineJoin = c.lineCap = "round";
  }
  width(s: string, f: Font) {
    this.c.font = CSS[f.family](f.px);
    this.c.letterSpacing = `${f.spacing ?? 0}px`;
    return this.c.measureText(s).width;
  }
  /** Shrinks `f` until `s` fits `max` pixels. */
  fit(f: Font, s: string, max: number) {
    const w = this.width(s, f);
    return w > max ? { ...f, px: Math.floor((f.px * max) / w) } : f;
  }
  /** `s` with its baseline at y. `soft`: blurred shadow; `hard`: offset one. */
  text(s: string, f: Font, x: number, y: number, fill: string | CanvasGradient, o: { align?: "center" | "right"; soft?: number; hard?: number } = {}) {
    const { c } = this, w = this.width(s, f);
    if (o.align) x -= o.align === "center" ? w / 2 : w;
    if (o.hard) {
      c.fillStyle = "#000";
      c.fillText(s, x + o.hard, y + o.hard);
    }
    if (o.soft) Object.assign(c, { shadowColor: "rgba(0,0,0,.6)", shadowBlur: o.soft, shadowOffsetX: o.soft / 4, shadowOffsetY: o.soft / 3 });
    c.fillStyle = fill;
    c.fillText(s, x, y);
    c.shadowColor = "transparent";
    return w;
  }
  rect(x: number, y: number, w: number, h: number, fill: string | CanvasGradient) {
    this.c.fillStyle = fill;
    this.c.fillRect(x, y, w, h);
  }
  /** `img` filling the box, `zoom` times closer to its center (the crosshair). */
  cover(img = this.d.img, x = 0, y = 0, w = W, h = H, zoom = 1) {
    const s = Math.max(w / img.width, h / img.height) * zoom, sw = w / s, sh = h / s;
    this.c.drawImage(img, (img.width - sw) / 2, (img.height - sh) / 2, sw, sh, x, y, w, h);
  }
  /** Darkness growing from (x0, y0) to (x1, y1). */
  shade(x0: number, y0: number, x1: number, y1: number, alpha: number) {
    const g = this.c.createLinearGradient(x0, y0, x1, y1);
    for (let i = 0; i <= 8; i++) g.addColorStop(i / 8, `rgba(8,10,14,${alpha * (i / 8) ** 1.6})`); // eased: no visible edge
    this.c.fillStyle = g;
    this.c.fillRect(0, 0, W, H);
  }
  /** Height of the capitals of `f`. */
  cap(f: Font) {
    this.width("H", f);
    return this.c.measureText("H").actualBoundingBoxAscent;
  }
  /** `lines` one over the other, all as wide as each other, filling the height `h` or the width `room`. */
  stack(lines: string[], f: Font, h: number, room: number, gap: number) {
    const unit = lines.map((s) => {
      const g = { ...f, px: 100, spacing: (f.spacing ?? 0) * 100 / f.px };
      return { s, px: 100 / this.width(s, g), cap: this.cap(g) / this.width(s, g) };
    });
    const w = Math.min(room, (h - gap * (lines.length - 1)) / unit.reduce((n, u) => n + u.cap, 0));
    return { w, rows: unit.map((u) => ({ s: u.s, cap: u.cap * w, f: { ...f, px: u.px * w, spacing: ((f.spacing ?? 0) / f.px) * u.px * w } as Font })) };
  }
  /** The picture with its edges blurred outwards from the crosshair, like a fast turn, and darker. */
  rush(strength: number, dark: number) {
    this.c.filter = "contrast(1.08) saturate(1.15)";
    this.cover(this.d.img, 0, 0, W, H, 1.02);
    this.c.filter = "none";
    const layer = new OffscreenCanvas(W, H).getContext("2d")!;
    layer.filter = "blur(2px)";
    for (let i = 0; i < 14; i++) {
      const k = 1 + (strength * i) / 14;
      layer.globalAlpha = 1 / (i + 1);
      layer.drawImage(this.c.canvas, (W - W * k) / 2, (H - H * k) / 2, W * k, H * k);
    }
    Object.assign(layer, { globalAlpha: 1, filter: "none", globalCompositeOperation: "destination-out" });
    const hole = layer.createRadialGradient(W / 2, H * 0.55, H * 0.2, W / 2, H * 0.55, H * 0.75);
    hole.addColorStop(0, "#000");
    hole.addColorStop(1, "rgba(0,0,0,0)");
    layer.fillStyle = hole;
    layer.fillRect(0, 0, W, H);
    this.c.drawImage(layer.canvas, 0, 0);
    const g = this.c.createRadialGradient(W / 2, H / 2, H * 0.25, W / 2, H / 2, W * 0.62);
    g.addColorStop(0, `rgba(6,8,14,${dark * 0.45})`);
    g.addColorStop(1, `rgba(6,8,14,${dark})`);
    this.c.fillStyle = g;
    this.c.fillRect(0, 0, W, H);
  }
  /** Contour around the whole word: the strokes inside the letters are erased. */
  contour(s: string, f: Font, x: number, y: number, style: string | CanvasGradient, width: number, glow = "transparent") {
    const layer = new OffscreenCanvas(W, H).getContext("2d")!;
    Object.assign(layer, { font: CSS[f.family](f.px), letterSpacing: `${f.spacing ?? 0}px`, lineJoin: "round", lineWidth: width * 2, strokeStyle: style });
    layer.strokeText(s, x, y);
    layer.globalCompositeOperation = "destination-out";
    layer.fillText(s, x, y);
    Object.assign(this.c, { shadowColor: glow, shadowBlur: 24 });
    this.c.drawImage(layer.canvas, 0, 0);
    Object.assign(this.c, { shadowColor: "transparent", shadowBlur: 0 });
  }
  /** Small white title crossed by a streak of light. */
  under(s: string, y: number, px: number) {
    const f = this.fit({ family: "italic", px, spacing: -1 }, s, 820), w = this.width(s, f) + 330, g = this.c.createLinearGradient(W / 2 - w / 2, 0, W / 2 + w / 2, 0);
    g.addColorStop(0, "rgba(255,255,255,0)");
    g.addColorStop(0.5, "rgba(255,255,255,.42)");
    g.addColorStop(1, "rgba(255,255,255,0)");
    this.rect(W / 2 - w / 2, y - f.px * 0.62, w, f.px * 0.46, g);
    this.text(s, f, W / 2, y, "#fff", { align: "center", soft: 16 });
  }
  /** The scenery without HUD or weapon; without those pictures, close enough to leave the HUD out. */
  clean() {
    if (this.d.scene) this.cover(this.d.scene[1]);
    else this.cover(this.d.img, 0, 0, W, H, 1.5);
  }
  /** The weapon over everything, `k` times larger, growing from the corner it comes from. */
  weapon(k: number) {
    if (!this.d.scene) return;
    const { weapon, left } = cutWeapon(this.d.scene), { c } = this;
    Object.assign(c, { filter: "brightness(1.08) contrast(1.12) saturate(1.2)", shadowColor: "rgba(0,0,0,.65)", shadowBlur: 34, shadowOffsetX: left ? 12 : -12, shadowOffsetY: 6 });
    c.drawImage(weapon, left ? -6 : W - W * k + 6, H - H * k + 6, W * k, H * k);
    Object.assign(c, { filter: "none", shadowColor: "transparent", shadowBlur: 0, shadowOffsetX: 0, shadowOffsetY: 0 });
  }
  /** Where the whole picture goes, `s` times larger, to put my player centered on `cx` with his top at `top`
   * (fractions of the frame), without uncovering its edges. He is always photographed from the same distance. */
  place(s: number, cx: number, top: number) {
    const b = this.d.me!.box;
    const x = Math.min(0, Math.max(W - W * s, cx * W - s * (b.x + b.w / 2))), y = Math.min(0, Math.max(H - H * s, top * H - s * b.y));
    return { s, x, y };
  }
  picture(img: CanvasImageSource, { s, x, y }: { s: number; x: number; y: number }, filter = "none") {
    this.c.filter = filter;
    this.c.drawImage(img, x, y, W * s, H * s);
    this.c.filter = "none";
  }
  /** The chosen maps side by side, each melting into the next. `tilt`: how far the joins lean. */
  blend({ places = this.d.places, soft = 260, tilt = 0, weapon = true, filter = "saturate(1.2) contrast(1.06)" } = {}) {
    const z = W / places.length, length = Math.hypot(tilt, H), nx = (H / length) * soft / 2, ny = (tilt / length) * soft / 2;
    places.forEach((place, i) => {
      const layer = new OffscreenCanvas(W, H).getContext("2d")!, focus = weapon ? (place.left ? 0.32 : 0.68) : 0.5; // what matters of the picture
      const most = i < places.length - 1 ? z * (i + 1) + soft / 2 + Math.abs(tilt) / 2 - W : 0, least = i ? z * i - soft / 2 - Math.abs(tilt) / 2 : 0;
      layer.filter = filter;
      layer.drawImage(place.scene[weapon ? 0 : 1], Math.min(least, Math.max(most, z * (i + 0.5) - focus * W)), 0, W, H);
      if (i) {
        const g = layer.createLinearGradient(z * i - nx, H / 2 - ny, z * i + nx, H / 2 + ny);
        for (let k = 0; k <= 10; k++) g.addColorStop(k / 10, `rgba(0,0,0,${(k / 10) ** 2 * (3 - k / 5)})`);
        Object.assign(layer, { filter: "none", globalCompositeOperation: "destination-in", fillStyle: g });
        layer.fillRect(0, 0, W, H);
      }
      this.c.drawImage(layer.canvas, 0, 0);
    });
  }
  /** Darker towards the edges. */
  vignette(alpha: number) {
    const g = this.c.createRadialGradient(W / 2, H / 2, H * 0.35, W / 2, H / 2, W * 0.62);
    g.addColorStop(0, "rgba(7,9,14,0)");
    g.addColorStop(1, `rgba(7,9,14,${alpha})`);
    this.rect(0, 0, W, H, g);
  }
  /** My player cut out, `s` times larger, his top centered on (cx, top). */
  stand(me: Me, s: number, cx: number, top: number) {
    const t = { s, x: cx - s * (me.box.x + me.box.w / 2), y: top - s * me.box.y };
    this.picture(me.cut, t, `brightness(${Math.min(1.7, me.exposure)}) saturate(1.3) contrast(1.06) drop-shadow(0 0 26px rgba(0,0,0,.75))`);
  }
  turned(x: number, y: number, degrees: number, draw: () => void) {
    this.c.save();
    this.c.translate(x, y);
    this.c.rotate((degrees * Math.PI) / 180);
    draw();
    this.c.restore();
  }
}

const count = (d: Data) => `${d.kills} ${d.kills === 1 ? "KILL" : "KILLS"}`;

/** What the small title says: the best play, or how many kills. */
const several = (d: { map: string }) => d.map.endsWith(" Matches"); // a compilation
const on = (d: Data) => (several(d) ? "in" : "on");
const matches = (d: Data) => d.map.toUpperCase(); // "3 MATCHES"
/** The kills on top, sinking into the scenery, and the matches in the corner. */
function sky(p: Painter, d: Data) {
  p.vignette(0.45);
  p.shade(0, H * 0.5, 0, H, 0.65);
  const f = p.fit({ family: "anton", px: 420, spacing: 2 }, count(d), W - 80), h = p.cap(f), g = p.c.createLinearGradient(0, 36, 0, 36 + h);
  g.addColorStop(0, "#fff");
  g.addColorStop(0.48, "rgba(255,255,255,.95)");
  g.addColorStop(1, "rgba(255,255,255,.32)");
  p.text(count(d), f, W / 2, 36 + h, g, { align: "center" });
  p.text(matches(d), { family: "mont", px: 66, spacing: -1 }, 48, H - 44, "#fff", { soft: 18 });
}
const feat = (d: Data) => (d.best ? `${d.best} ${on(d)} ${d.map}` : `${count(d)} ${on(d)} ${d.map}`).toLowerCase();

// Each style returns false when it has nothing to be drawn from.
const DRAW: Record<string, (p: Painter, d: Data) => void | false> = {
  // Compilations: the maps blended, with the kills above the matches.
  mapas(p, d) {
    if (d.places.length < 2) return false;
    p.blend({ tilt: 120 });
    p.rect(0, 0, W, H, "rgba(7,9,14,.18)");
    p.vignette(0.5);
    const f = p.fit({ family: "anton", px: 420, spacing: 3 }, count(d), 1090), y = (H + p.cap(f)) / 2 - 46;
    p.text(count(d), f, W / 2, y, "#fff", { align: "center", soft: 44 });
    p.text(matches(d), { family: "mont", px: 78, spacing: -1 }, W / 2, y + 96, d.pal.solid, { align: "center", soft: 24 });
  },
  mapasceu(p, d) {
    if (d.places.length < 2) return false;
    p.blend({ soft: 280 });
    sky(p, d);
  },
  mapasdupla(p, d) {
    if (d.places.length < 2) return false;
    p.blend({ places: d.places.slice(-2), soft: 380, tilt: -200 });
    sky(p, d);
  },
  // My player of each match.
  mapasjogador(p, d) {
    const all = d.places.map((x) => x.me), n = all.length;
    if (n < 2 || !all.every((me) => me)) return false;
    p.blend({ weapon: false, filter: "saturate(1.25) brightness(.8) blur(5px)" });
    const f = p.fit({ family: "anton", px: 420, spacing: 3 }, count(d), 1000);
    p.text(count(d), f, W / 2, 26 + p.cap(f), "#fff", { align: "center", soft: 36 });
    if (n === 2) all.forEach((me, i) => p.stand(me!, 1.2, i ? 960 : 320, 215));
    else for (const i of [0, 2, 1]) p.stand(all[i]!, i === 1 ? 1.14 : 1.02, [215, 640, 1065][i], i === 1 ? 225 : 262); // the middle one in front
    p.shade(0, H * 0.62, 0, H * 0.97, 0.95);
    p.text(matches(d), { family: "mont", px: 78, spacing: -1 }, W / 2, H - 40, d.pal.solid, { align: "center", soft: 18 });
  },
  // The maps seen through the letters.
  mapasletras(p, d) {
    if (d.places.length < 2) return false;
    const { c } = p, f = p.fit({ family: "anton", px: 420, spacing: 3 }, count(d), W - 80), w = p.width(count(d), f), y = 112 + p.cap(f);
    p.blend({ weapon: false, soft: 220, filter: "saturate(1.45) contrast(1.1) brightness(1.15)" });
    const layer = new OffscreenCanvas(W, H).getContext("2d")!;
    Object.assign(layer, { font: CSS.anton(f.px), letterSpacing: `${f.spacing}px` });
    layer.fillText(count(d), (W - w) / 2, y);
    layer.globalCompositeOperation = "source-in";
    layer.drawImage(c.canvas, 0, 0);
    p.blend({ weapon: false, soft: 220, filter: "brightness(.3) blur(16px)" });
    Object.assign(c, { shadowColor: "rgba(255,255,255,.25)", shadowBlur: 30 });
    c.drawImage(layer.canvas, 0, 0);
    c.shadowColor = "transparent";
    p.text(matches(d), { family: "mont", px: 104, spacing: -2 }, W / 2, y + 142, "#fff", { align: "center", soft: 20 });
  },
  // My player between the two digits.
  mapasmeio(p, d) {
    const me = d.places.find((x) => x.me)?.me, n = `${d.kills}`;
    if (d.places.length < 2 || !me || n.length !== 2) return false;
    p.blend({ soft: 300, tilt: 180, weapon: false, filter: "saturate(1.35) brightness(.85) blur(3px)" });
    p.vignette(0.55);
    const f: Font = { family: "anton", px: 560 }, y = 70 + p.cap(f), small: Font = { family: "anton", px: 120, spacing: 2 }, rest = `IN ${matches(d)}`;
    p.text(n[0], f, 70, y, "#fff", { soft: 44 });
    p.text(n[1], f, W - 70, y, "#fff", { align: "right", soft: 44 });
    p.stand(me, 1.42, W / 2 - 15, 120);
    p.shade(0, H * 0.6, 0, H * 0.95, 0.95);
    const x = (W - p.width(`KILLS ${rest}`, small)) / 2;
    p.text(rest, small, x + p.text("KILLS ", small, x, H - 36, "#fff", { soft: 20 }), H - 36, d.pal.solid, { soft: 20 });
  },
  mapastraco(p, d) {
    if (d.places.length < 2) return false;
    p.blend({ tilt: 100, filter: "saturate(1.1) contrast(1.08) brightness(.72)" });
    p.vignette(0.5);
    const f = p.fit({ family: "italic", px: 250, spacing: -9 }, count(d), W - 100), y = (H + p.cap(f)) / 2 - 70, g: Font = { family: "italic", px: 128, spacing: -2 };
    p.text(count(d), f, W / 2, y, "#fff", { align: "center", soft: 36 });
    p.contour(matches(d), g, (W - p.width(matches(d), g)) / 2, y + 150, "#fff", 7, "rgba(0,0,0,.6)");
  },
  // My player lit in front of a number as wide as the picture, over a dark scenery.
  heroi2(p, d) {
    if (!d.me) return false;
    const { c } = p, e = d.me.exposure, f = p.fit({ family: "anton", px: 420, spacing: 4 }, count(d), W - 90), h = p.cap(f);
    p.picture(d.me.photo, p.place(1.5, 0.5, 0.3), `brightness(${0.5 * e}) saturate(.9) contrast(1.1) blur(9px)`);
    const g = c.createRadialGradient(W / 2, H * 0.62, 0, W / 2, H * 0.62, W * 0.5); // light behind him
    g.addColorStop(0, `${d.pal.solid}66`);
    g.addColorStop(1, `${d.pal.solid}00`);
    p.rect(0, 0, W, H, g);
    p.vignette(0.75);
    p.text(count(d), f, W / 2, 40 + h, "#fff", { align: "center", soft: 36 });
    const t = p.place(1.5, 0.5, 0.35);
    p.picture(d.me.cut, t, `brightness(${Math.min(1.7, e)}) saturate(1.25) contrast(1.1) drop-shadow(0 0 3px ${d.pal.solid}) drop-shadow(0 0 34px rgba(0,0,0,.85))`);
    p.shade(0, H * 0.7, 0, H, 0.85);
    p.text(matches(d), p.fit({ family: "mont", px: 62, spacing: -1 }, matches(d), 560), 48, H - 44, d.pal.solid, { soft: 16 });
  },
  // One block of text on the dark side, my player on the other.
  limpa2(p, d) {
    if (!d.me) return false;
    const { c } = p, e = d.me.exposure, t = p.place(1.62, 0.7, 0.1);
    p.picture(d.me.photo, t, `brightness(${0.62 * e}) saturate(.55) blur(14px)`);
    const g = c.createLinearGradient(0, 0, W, 0);
    for (const [at, a] of [[0, 0.94], [0.4, 0.78], [0.75, 0.12], [1, 0.3]]) g.addColorStop(at, `rgba(11,13,18,${a})`);
    p.rect(0, 0, W, H, g);
    p.picture(d.me.cut, t, `brightness(${Math.min(1.7, e)}) saturate(1.2) contrast(1.1) drop-shadow(0 0 34px rgba(0,0,0,.8))`);
    const { rows } = p.stack([`${d.kills}`, d.kills === 1 ? "KILL" : "KILLS", matches(d)], { family: "anton", px: 100, spacing: 1 }, H - 150, 440, 30);
    let y = (H - rows.reduce((n, r) => n + r.cap, 0) - 60) / 2;
    rows.forEach((r, i) => {
      y += r.cap;
      p.text(r.s, r.f, 68, y, i === 2 ? d.pal.solid : "#fff");
      y += 30;
    });
  },
  // A backdrop of one color, the map's name behind my player.
  estudio(p, d) {
    if (!d.me) return false;
    const { c } = p, e = d.me.exposure, g = c.createRadialGradient(W / 2, H * 0.42, 0, W / 2, H * 0.42, W * 0.6);
    g.addColorStop(0, d.pal.solid);
    g.addColorStop(0.55, d.pal.dark);
    g.addColorStop(1, "#0c0204");
    p.rect(0, 0, W, H, g);
    Object.assign(c, { globalAlpha: 0.35, globalCompositeOperation: "overlay", filter: "grayscale(1) contrast(1.4)" });
    c.drawImage(d.me.photo, 0, 0, W, H);
    Object.assign(c, { globalAlpha: 1, globalCompositeOperation: "source-over", filter: "none" });
    const s = d.map.toUpperCase(), f = p.fit({ family: "anton", px: 270, spacing: 2 }, s, W - 140);
    p.text(s, f, W / 2, 40 + p.cap(f), d.pal.ink, { align: "center" });
    p.picture(d.me.cut, p.place(1.06, 0.5, 0.3), `brightness(${e}) saturate(1.35) contrast(1.06) drop-shadow(0 0 34px rgba(30,0,4,.9))`);
  },
  // Movie poster: the scenery in one tone, the map in serif letters, my player in color.
  cartaz(p, d) {
    if (!d.me) return false;
    const { c } = p, t = p.place(1.1, 0.5, 0.4);
    p.picture(d.me.photo, t, "grayscale(1) brightness(.5) contrast(1.2) blur(3px)");
    Object.assign(c, { globalAlpha: 0.8, globalCompositeOperation: "color", fillStyle: "#0b1f4d" });
    c.fillRect(0, 0, W, H);
    Object.assign(c, { globalAlpha: 1, globalCompositeOperation: "source-over" });
    const f = p.fit({ family: "serif", px: 290, spacing: -6 }, d.map, W - 120);
    p.text(d.map, f, W / 2, 30 + p.cap(f), "#fff", { align: "center" });
    p.picture(d.me.cut, t, `brightness(${d.me.exposure}) saturate(1.5) contrast(1.06) drop-shadow(0 0 40px #000)`);
    p.text(`${(d.player || "CS2").toUpperCase()}  ·  ${count(d)}`, { family: "bold", px: 34, spacing: 10 }, W / 2, H - 48, "#fff", { align: "center", soft: 14 });
  },
  // The scenery rushing by, the name in neon over it and the weapon, sharp, in front of both.
  velocidade2(p, d) {
    if (!d.scene) return false;
    const { c } = p, s = (d.player || "CS2").toUpperCase(), f = p.fit({ family: "italic", px: 270, spacing: 8 }, s, W - 150), steps = 90;
    c.filter = "brightness(1.02) contrast(1.15) saturate(1.6)";
    for (let i = 0; i < steps; i++) { // streaks opening to the left, as if turning
      const k = 1.04 + (0.34 * i) / steps;
      c.globalAlpha = 1 / (i + 1);
      p.cover(d.scene[1], W - W * k + 20, (H - H * (1 + (k - 1) * 0.35)) * 0.45, W * k, H * (1 + (k - 1) * 0.35));
    }
    c.filter = "none";
    const cold = c.createLinearGradient(0, 0, W, H);
    cold.addColorStop(0, "#1463ff");
    cold.addColorStop(0.55, "#2a3f8f");
    cold.addColorStop(1, "#ff6a1a");
    Object.assign(c, { globalAlpha: 0.75, globalCompositeOperation: "soft-light", fillStyle: cold });
    c.fillRect(0, 0, W, H);
    Object.assign(c, { globalAlpha: 0.32, globalCompositeOperation: "multiply" });
    c.fillRect(0, 0, W, H);
    Object.assign(c, { globalAlpha: 1, globalCompositeOperation: "source-over" });
    const w = p.width(s, f), x = (W - w) / 2 - 8, y = 350, g = c.createLinearGradient(x, 0, x + w, 0);
    for (const [at, color] of [[0, "#59c8ff"], [0.45, "#ffffff"], [0.6, "#ffffff"], [1, "#ff9a3d"]] as const) g.addColorStop(at, color);
    for (const glow of ["rgba(40,130,255,1)", "rgba(90,180,255,.9)"]) p.contour(s, f, x, y, g, 6, glow);
    p.weapon(1.3);
  },
  // Montage title: the name in outlined letters, from warm to cold.
  contorno(p, d) {
    const { c } = p, s = (d.player || "CS2").toUpperCase(), f = p.fit({ family: "italic", px: 310, spacing: -4 }, s, W - 190);
    p.rush(0.22, 0.4);
    const w = p.width(s, f), h = p.cap(f), x = (W - w) / 2 - 6, y = 352 + h / 2;
    const tint = (alpha: number) => {
      const g = c.createLinearGradient(x, y, x + w, y - h);
      g.addColorStop(0, `rgba(255,150,70,${alpha})`);
      g.addColorStop(0.38, `rgba(255,214,170,${alpha})`);
      g.addColorStop(0.62, `rgba(120,190,255,${alpha})`);
      g.addColorStop(1, `rgba(190,230,255,${alpha})`);
      return g;
    };
    c.globalCompositeOperation = "screen";
    c.fillStyle = tint(0.2);
    c.fillText(s, x, y);
    c.globalCompositeOperation = "source-over";
    p.contour(s, f, x, y, tint(1), 4, "rgba(170,205,255,.7)");
    p.under(feat(d), y + 84, 62);
  },
  // The name as a sheet of glass over the scenery.
  vidro(p, d) {
    const { c } = p, s = (d.player || "cs2").toLowerCase(), f = p.fit({ family: "italic", px: 360, spacing: -2 }, s, W - 220);
    p.rush(0.1, 0.26);
    const w = p.width(s, f), x = (W - w) / 2 - 6, y = 400, layer = new OffscreenCanvas(W, H).getContext("2d")!;
    layer.font = CSS.italic(f.px);
    layer.letterSpacing = `${f.spacing}px`;
    layer.fillText(s, x, y);
    layer.globalCompositeOperation = "source-in";
    layer.filter = "blur(9px) brightness(1.5) saturate(1.2)";
    layer.drawImage(d.img, -26, -14, W + 52, H + 28);
    c.drawImage(layer.canvas, 0, 0);
    const g = c.createLinearGradient(0, y - p.cap(f) * 1.1, 0, y + 30);
    g.addColorStop(0, "rgba(255,255,255,.95)");
    g.addColorStop(0.55, "rgba(255,255,255,.28)");
    g.addColorStop(1, "rgba(255,255,255,.7)");
    p.contour(s, f, x, y, g, 3);
    p.width(s, f);
    p.under(feat(d), y + c.measureText(s).actualBoundingBoxDescent + 78, 62);
  },
  // The title of the video's opening.
  editorial(p, d) {
    p.rush(0.12, 0.42);
    const size = (s: string, max: number, px: number) => p.fit({ family: "serif", px }, s, max);
    const name = d.player || "CS2", a = size(name, W - 200, 270), rest = `BEST ${several(d) ? "CS2" : d.map} PLAYS`, b = size(rest, W - 260, 120);
    p.text(name, a, W / 2, 350, "#fff", { align: "center", soft: 26 });
    p.text(rest, b, W / 2, 350 + b.px * 1.25, "#fff", { align: "center", soft: 20 });
  },
  // Only the weapon and the kills keep their color.
  chamada3(p, d) {
    const { c } = p, s = count(d), word = s.slice(`${d.kills}`.length);
    c.filter = "grayscale(1) contrast(1.25) brightness(.62)";
    p.clean();
    c.filter = "none";
    const f = p.fit({ family: "anton", px: 430, spacing: -2 }, s, 1130), tilt = -5;
    p.turned(W / 2, 285, tilt, () => {
      const w = p.width(s, f), h = p.cap(f);
      c.transform(1, 0, -0.14, 1, 0, 0);
      const n = p.text(`${d.kills}`, f, -w / 2, h / 2, d.pal.solid, { soft: 40 });
      p.text(word, f, -w / 2 + n, h / 2, "#fff", { soft: 40 });
    });
    p.weapon(1.12);
    const line = [d.map, d.player].filter(Boolean).join("  ·  ").toUpperCase();
    p.text(line, p.fit({ family: "mont", px: 46, spacing: 1 }, line, 560), W - 76, 560, "#fff", { align: "right", soft: 14 });
  },
  // Match sheet on a flat color.
  ficha2(p, d) {
    const x = 470, left = 46, right = x - 46, { ink, solid } = d.pal;
    p.cover(d.img, x, 0, W - x, H, 1.28);
    p.rect(0, 0, x, H, solid);
    p.text(d.player || "CS2", p.fit({ family: "mont", px: 56, spacing: -2 }, d.player || "CS2", right - left), left, 88, ink);
    const f: Font = { family: "anton", px: 340, spacing: -6 }, word = d.kills === 1 ? "KILL" : "KILLS", side: Font = { family: "anton", px: 100 };
    const ratio = p.cap(f) / p.width(word, side); // the word, on its side, as long as the number is tall
    const k = Math.min(1, (right - left - 22) / (p.width(`${d.kills}`, f) + p.cap(side) * ratio));
    f.px *= k;
    side.px *= ratio * k;
    const y = 128 + p.cap(f);
    p.text(`${d.kills}`, f, left - 4, y, ink);
    p.turned(left + p.width(`${d.kills}`, f) + 18 + p.cap(side), y, -90, () => p.text(word, side, 0, 0, ink));
    const rows = [[several(d) ? "From" : "Map", d.map], ["Headshots", d.hs ? `${d.hs}%` : ""], ["Best round", d.best], ["Clutches", d.clutches ? `${d.clutches}` : ""]].filter((r) => r[1]).slice(0, 4);
    let ry = H - 44 - (rows.length - 1) * 58;
    for (const [k, v] of rows) {
      p.rect(left, ry - 42, right - left, 3, ink);
      p.text(k, { family: "bold", px: 27 }, left, ry, ink);
      p.text(v, p.fit({ family: "mont", px: 33, spacing: -1 }, v, 220), right, ry + 1, ink, { align: "right" });
      ry += 58;
    }
  },
  // The map's name painted on the scenery.
  parede(p, d) {
    p.cover();
    const s = d.map.toUpperCase(), layer = new OffscreenCanvas(W, H).getContext("2d")!;
    const f = p.fit({ family: "anton", px: 420 }, s, W - 90);
    layer.font = CSS.anton(f.px);
    layer.textAlign = "center";
    layer.fillStyle = "#fff";
    const top = layer.measureText(s).actualBoundingBoxAscent, y = 56 + top;
    layer.fillText(s, W / 2, y);
    const g = layer.createLinearGradient(0, 56, 0, y); // sinks into the ground
    g.addColorStop(0.35, "rgba(0,0,0,0)");
    g.addColorStop(1, "rgba(0,0,0,.92)");
    layer.globalCompositeOperation = "destination-out";
    layer.fillStyle = g;
    layer.fillRect(0, 0, W, H);
    for (const [mode, alpha] of [["overlay", 1], ["soft-light", 1], ["source-over", 0.42]] as const) {
      Object.assign(p.c, { globalCompositeOperation: mode, globalAlpha: alpha });
      p.c.drawImage(layer.canvas, 0, 0);
    }
    Object.assign(p.c, { globalCompositeOperation: "source-over", globalAlpha: 1 });
    p.text(count(d), { family: "mont", px: 52, spacing: -1 }, 48, H - 48, "#fff", { soft: 12 });
  },
  // The game seen through the number.
  numero2(p, d) {
    const { c } = p, { ink, solid } = d.pal, s = `${d.kills}`;
    p.rect(0, 0, W, H, solid);
    const f = p.fit({ family: "anton", px: 740, spacing: -10 }, s, 760), w = p.width(s, f), h = p.cap(f), y = (H + h) / 2, name = d.player ? 92 : 0;
    const { w: sw, rows } = p.stack([d.kills === 1 ? "KILL" : "KILLS", d.map.toUpperCase()], { family: "anton", px: 100 }, h - name, W - w - 120, 26);
    const x = (W - w - 40 - sw) / 2, tx = x + w + 40;
    const layer = new OffscreenCanvas(W, H).getContext("2d")!;
    layer.font = CSS.anton(f.px);
    layer.letterSpacing = "-10px";
    layer.fillText(s, x, y);
    layer.globalCompositeOperation = "source-in";
    const k = Math.max(w / W, h / H) * 1.25;
    layer.drawImage(d.img, x + w / 2 - (W * k) / 2, H / 2 - (H * k) / 2, W * k, H * k);
    c.drawImage(layer.canvas, 0, 0);
    let top = y - h;
    for (const r of rows) {
      top += r.cap;
      p.text(r.s, r.f, tx, top, ink);
      top += 26;
    }
    if (d.player) p.text(d.player, p.fit({ family: "mont", px: 64, spacing: -2 }, d.player, sw), tx, top + 48, ink);
  },
  // Written by hand.
  marcador(p, d) {
    p.cover();
    p.turned(70, 400, -7, () => {
      const s = d.map.toLowerCase(), f = p.fit({ family: "marker", px: 230 }, s, 780);
      const w = p.text(s, f, 0, 0, "#fff", { soft: 16 });
      p.text(`${d.kills} ${d.kills === 1 ? "kill" : "kills"}`, { family: "marker", px: 108 }, 70, 190, d.pal.solid, { soft: 12 });
      const { c } = p;
      c.strokeStyle = "#fff";
      c.lineWidth = 11;
      c.beginPath();
      c.moveTo(6, 42);
      c.quadraticCurveTo(w * 0.5, 22, w, 46);
      c.quadraticCurveTo(w * 0.6, 44, w * 0.3, 66);
      c.stroke();
    });
  },
  // Black and white, with labels stuck over my player.
  etiqueta2(p, d) {
    const { c } = p, gray = "grayscale(1) contrast(1.35)", t = d.me && p.place(1.4, 0.78, 0.16);
    if (d.me && t) p.picture(d.me.photo, t, `${gray} brightness(${0.6 * d.me.exposure}) blur(4px)`);
    else {
      c.filter = `${gray} brightness(.8)`;
      p.clean();
      c.filter = "none";
    }
    p.vignette(0.6);
    if (d.me && t) p.picture(d.me.cut, t, `grayscale(1) brightness(${1.15 * d.me.exposure}) contrast(1.2) drop-shadow(0 0 26px rgba(0,0,0,.8))`);
    const white = d.pal.solid === "#ffffff";
    p.turned(0, 0, -4, () => {
      let y = 250;
      for (const [s, x, px, back, ink] of [[count(d), 24, 215, "#fff", "#000"], [matches(d), 66, 128, white ? "#000" : d.pal.solid, white ? "#fff" : d.pal.ink]] as const) {
        const f = p.fit({ family: "anton", px, spacing: 2 }, s, 570), h = p.cap(f), pad = h * 0.2;
        Object.assign(c, { shadowColor: "rgba(0,0,0,.55)", shadowBlur: 26, shadowOffsetY: 10 });
        p.rect(x, y, p.width(s, f) + pad * 2.4, h + pad * 2, back);
        Object.assign(c, { shadowColor: "transparent", shadowBlur: 0, shadowOffsetY: 0 });
        p.text(s, f, x + pad * 1.2, y + pad + h, ink);
        y += h + pad * 2 + 16;
      }
    });
  },
  // The word standing in the scenery, behind the weapon.
  classica2(p, d) {
    const { c } = p, s = "HIGHLIGHTS", f = p.fit({ family: "anton", px: 420, spacing: 2 }, s, W - 110), h = p.cap(f), y = 132 + h;
    c.filter = "brightness(1.06) contrast(1.12) saturate(1.3)";
    p.clean();
    c.filter = "none";
    p.shade(0, H * 0.7, 0, 0, 0.45);
    p.text(s, f, W / 2, y, "#fff", { align: "center", soft: 36 });
    const side: Font = { family: "mont", px: 46, spacing: -1 }, x = (W - p.width(s, f)) / 2 + 4;
    p.text(`${d.player || "CS2"}`, side, x, 94, "#fff", { soft: 12 });
    p.text(`${d.map}`, side, W - x, 94, d.pal.solid, { align: "right", soft: 12 });
    p.weapon(1.22);
  },
  // No text: what the biggest montages use.
  cena(p) {
    p.c.filter = "contrast(1.08)";
    p.cover(p.d.img, 0, 0, W, H, 1.04);
    p.c.filter = "none";
  },
};

export const placeOf = (scene: ImageBitmap[], me: ImageBitmap[] | null): Place => ({ scene, left: cutWeapon(scene).left, me: me && cutPlayer(me) });

export async function drawThumbs(d: Data): Promise<[string, HTMLCanvasElement][]> {
  await Promise.all(Object.values(CSS).map((css) => document.fonts.load(css(40))));
  return Object.keys(STYLES).flatMap((style): [string, HTMLCanvasElement][] => {
    const canvas = document.createElement("canvas");
    [canvas.width, canvas.height] = [W, H];
    return DRAW[style](new Painter(canvas.getContext("2d")!, d), d) === false ? [] : [[style, canvas]];
  });
}

/** The maps of a compilation that go in its thumbnails, at most three: the ones chosen, or the first. */
export const chosenPlaces = (video: string, all: ThumbSource["places"]): number[] => {
  const kept: number[] = JSON.parse(localStorage.getItem(`maps:${video}`) ?? "[]").filter((i: number) => i < all.length);
  return kept.length > 1 ? kept : all.slice(0, 3).map((_, i) => i);
};
export const choosePlaces = (video: string, places: number[]) => localStorage.setItem(`maps:${video}`, JSON.stringify(places));

/** Draws the thumbnails of `video` and saves them in its folder; returns the files. */
export async function makeThumbs(video: string, { frames, existing, places, ...src }: ThumbSource, palette: string): Promise<string[]> {
  if (!frames.frame) return existing;
  const open = async (path: string) => createImageBitmap(new Blob([await api.image(path)]));
  const all = (paths: string[] | null) => paths && Promise.all(paths.map(open));
  const shown = several(src) ? chosenPlaces(video, places).map((i) => places[i]) : [];
  const [img, scene, me, pairs] = await Promise.all([open(frames.frame), all(frames.scene), all(frames.portrait), Promise.all(shown.map(async (x) => [await all(x.scene), await all(x.portrait)] as const))]);
  const made = await drawThumbs({ ...src, pal: PALETTES[palette] ?? PALETTES.amarelo, img, scene, me: me && cutPlayer(me), places: pairs.map(([scene, me]) => placeOf(scene!, me)) });
  return api.saveThumbs(video, made.map(([style, canvas]) => [style, canvas.toDataURL("image/jpeg", 0.92).split(",")[1]]));
}

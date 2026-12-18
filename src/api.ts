import { invoke } from "@tauri-apps/api/core";
import { locale, tr } from "./i18n";

export type Settings = {
  sharecode: string; steamid: string; mode: "kills" | "match"; only_highlights: boolean; include_victims: boolean;
  match_spectate_when_dead: boolean; pre: number; post: number; join_gap: number; order: "auto" | "match" | "best_last";
  intro: boolean; slowmo: boolean; shorts: number; music: string; width: number; height: number; stretched: boolean; blur: boolean; focus: boolean; sky: string; filter: string; weather: string; saturation: number; fps: number; bitrate: string;
  encoder: string; recorder: "hlae" | "script"; clean_hud: boolean; skins: Record<string, string> | null; crossfade: number;
  normalize_audio: boolean; thumb_palette: string; output_dir: string; download_dir: string; favorites: string[]; hlae_dir: string; ffmpeg: string; cs2_dir: string;
  clips: ClipOptions; language: "auto" | "en" | "pt"; theme: "auto" | "light" | "dark"; tray: boolean; netcon_port: number; load_timeout: number;
};
export type ClipOptions = {
  on: boolean; auto: string[]; before: number; after: number; key: string; chime: string; length: number; height: number; fps: number; mbps: number;
  sound: "game" | "all" | "none"; dir: string; at_end: boolean; disk: boolean; discord: boolean;
};
export type WeaponStats = { kills: number; headshots: number; damage: number; shots: number; hits: number };
export type MatchStats = { rating?: number | null; swing: number;
  name: string; map: string; date: number; score: [number, number]; premier: [number, number] | null;
  rounds: number; kills: number; deaths: number; assists: number; headshots: number; damage: number; utility: number; flashed: number; kast: number;
  openings: number; opening_deaths: number; trades: number; multi: number[]; clutches: number; clutches_lost: number; wallbangs: number; smokes: number;
  shots: number; hits: number; head_hits: number; weapons: Record<string, WeaponStats>;
};
/** A match as Steam lists it: no damage nor rounds in detail. `hs` is the % of the kills. */
export type Past = { rating?: number | null;
  date: number; premier: boolean; map: string; score: [number, number]; kills: number; assists: number; deaths: number; mvps: number; hs: number; seconds: number;
};
/** Steam's numbers of the whole career: `numbers` has its names (total_kills…). */
export type Career = { numbers: Record<string, number>; weapons: Record<string, WeaponStats> };
/** Where the user is signed in. */
export type Accounts = { steam: boolean; ncs: boolean; youtube: boolean };
export type Clip = { path: string; map: string; label: string; date: number };
export type ClipData = {
  list: Clip[]; folder: string;
  status: {
    state: "" | "off" | "waiting" | "idle" | "starting" | "recording"; problem: string; heard: boolean; pending: number;
    live: { map: string; ct: number; t: number; side: string; kills: number; deaths: number; assists: number };
  };
};
export type Demo = {
  path: string; name: string; date: number; ready: boolean;
  info: { map: string; score: [number, number]; kills: number; deaths: number; seconds: number } | null;
};
export type Summary = { map: string; score: string; duration: number; rounds: number };
export type Players = { players: [string, string][]; own: string; me: string | null };
export type Kill = { tick: number; weapon: string; victim: string; tags: string[] };
export type Moment = { match: number; round: number; badge: string; kills: Kill[]; seconds: number; best: boolean };
export type Preview = { player: string; map: string; stats: string; moments: Moment[]; count: number; victims: number; seconds: number; shorts: number };
/** A program the app needs. `bundled`: comes with the app, which cannot download it. */
export type Tool = { id: string; name: string; why: string; path: string | null; bundled: boolean };
export type Media = { title: string; author: string; seconds: number; heights: number[] };
export type Download = { id: number; title: string; format: string; state: "waiting" | "running" | "done" | "error"; percent: number; path: string; error: string };
export type Outcome = { folder: string; videos: string[]; script: string | null; failed: string[] };
export type Entry = {
  video: string; title: string; description: string; tags: string[]; thumbnail: string; saved: string;
  published: boolean; hidden: boolean; auto: boolean;
};
export type Skin = { paint: number; name: string; en: string; rarity: string; wear: number; image: string };
export type Item = { def: number; kind: "gun" | "knife" | "gloves"; group: string; name: string; image: string; skins: Skin[] };
export type Agent = { model: string; name: string; rarity: string; image: string; ct: boolean };
export type SkinData = { catalog: { items: Item[]; agents: Agent[] }; picks: Record<string, string> };
export type Area = { x: number; y: number; w: number; h: number };
export type Texts = { titles: string[]; description: string; tags: string[] };
export type ThumbSource = {
  player: string; map: string; kills: number; hs: number; clutches: number; best: string; rounds: [number, string][]; existing: string[];
  places: { map: string; scene: [string, string]; portrait: [string, string] | null }[]; // the matches of a compilation
  frames: { frame: string | null; scene: [string, string] | null; portrait: [string, string] | null };
};

export const api = {
  settings: () => invoke<Settings>("settings"),
  saveSettings: (settings: Settings) => invoke<void>("save_settings", { settings }),
  demos: () => invoke<Demo[]>("demos"),
  refreshMatches: () => invoke<void>("refresh_matches"),
  downloadDemo: (path: string) => invoke<Demo>("download_demo", { path }),
  openDemo: (path: string) => invoke<Demo>("open_demo", { path }),
  findByCode: (demos: string[], code: string) => invoke<string | null>("find_by_code", { demos, code }),
  summary: (path: string) => invoke<Summary>("summary", { path }),
  players: (paths: string[]) => invoke<Players>("players", { paths }),
  analyze: (paths: string[], steamid: string) => invoke<void>("analyze", { paths, steamid }),
  preview: (settings: Settings, skip: number[]) => invoke<Preview>("preview", { settings, skip }),
  start: (settings: Settings, skip: number[]) => invoke<void>("start", { settings, skip }),
  skins: () => invoke<SkinData>("skins"),
  cancel: () => invoke<void>("cancel"),
  quit: () => invoke<void>("quit"),
  checkUpdate: () => invoke<string | null>("check_update"),
  installUpdate: () => invoke<void>("install_update"),
  stats: () => invoke<{ career: Career | null; premier: { rating: number; wins: number } | null; history: Past[]; matches: MatchStats[]; missing: string[] }>("stats"),
  playChime: (name: string) => invoke<void>("play_chime", { name }),
  refreshHistory: () => invoke<void>("refresh_history"),
  addStats: (path: string) => invoke<void>("add_stats", { path }),
  clips: () => invoke<ClipData>("clips"),
  moveClips: (from: string) => invoke<number>("move_clips", { from }),
  deleteClip: (path: string) => invoke<void>("delete_clip", { path }),
  videos: () => invoke<Entry[]>("videos"),
  saveVideo: (entry: Entry) => invoke<Entry>("save_video", { entry }),
  setPublished: (video: string, on: boolean) => invoke<void>("set_published", { video, on }),
  makeShorts: (video: string, count: number) => invoke<void>("make_shorts", { video, count }),
  deleteVideo: (video: string) => invoke<void>("delete_video", { video }),
  setHidden: (video: string, on: boolean) => invoke<void>("set_hidden", { video, on }),
  texts: (video: string) => invoke<Texts>("texts", { video }),
  thumbSource: (video: string, round: number) => invoke<ThumbSource>("thumb_source", { video, round }),
  saveThumbs: (video: string, images: [string, string][]) => invoke<string[]>("save_thumbs", { video, images }),
  cover: (video: string) => invoke<ArrayBuffer>("cover", { video }),
  image: (path: string) => invoke<ArrayBuffer>("image", { path }),
  reveal: (path: string) => invoke<void>("reveal", { path }),
  open: (path: string) => invoke<void>("open", { path }),
  accounts: () => invoke<Accounts>("accounts"),
  signIn: (service: keyof Accounts) => invoke<boolean>("sign_in", { service }),
  signOut: (service: keyof Accounts) => invoke<void>("sign_out", { service }),
  openYoutube: () => invoke<void>("open_youtube"),
  openMusic: (page: string, area: Area) => invoke<void>("open_music", { page, area }),
  placeMusic: (area: Area) => invoke<void>("place_music", { area }),
  closeMusic: () => invoke<void>("close_music"),
  tools: () => invoke<Tool[]>("tools"),
  installTools: (ids: string[]) => invoke<void>("install_tools", { ids }),
  mediaInfo: (url: string) => invoke<Media>("media_info", { url }),
  downloads: () => invoke<Download[]>("downloads"),
  download: (url: string, title: string, video: boolean, quality: number) => invoke<void>("download", { url, title, video, quality }),
  dropDownload: (id: number) => invoke<void>("drop_download", { id }),
};

export const mmss = (s: number) => `${Math.floor(Math.round(s) / 60)}:${String(Math.round(s) % 60).padStart(2, "0")}`;
export const baseName = (path: string) => path.split(/[\\/]/).pop() ?? path;
export const isShort = (path: string) => /^short(_\d+)?\.mp4$/.test(baseName(path));
/** A video of highlights, which Shorts can be made of. */
export const isHighlights = (path: string) => baseName(path).startsWith("meus_highlights");
export const parentName = (path: string) => path.split(/[\\/]/).at(-2) ?? "";

export function when(ms: number) {
  const d = new Date(ms), now = new Date();
  const days = Math.round((new Date(now.toDateString()).getTime() - new Date(d.toDateString()).getTime()) / 864e5);
  const time = d.toLocaleTimeString(locale, { hour: "2-digit", minute: "2-digit" });
  if (days === 0) return tr(`Today, ${time}`, `Hoje, ${time}`);
  if (days === 1) return tr(`Yesterday, ${time}`, `Ontem, ${time}`);
  const year = d.getFullYear() === now.getFullYear() ? undefined : "numeric";
  return `${d.toLocaleDateString(locale, { day: "numeric", month: "long", year })}, ${time}`;
}

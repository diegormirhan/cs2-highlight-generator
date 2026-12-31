import { Channel, invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { locale, tr } from "./i18n";

// WebView2 can keep reporting document.hidden = false after Windows minimizes
// the host. Use the native visibility changes already sampled by optimize.rs, and the ones of overlay.rs.
export function watchShown(change: (shown: boolean) => void) {
  const win = getCurrentWindow();
  let closed = false, received = false;
  const on = win.listen<boolean>("window-shown", ({ payload }) => {
    received = true;
    if (!closed) change(payload);
  });
  void on.then(async () => {
    const [visible, minimized] = await Promise.all([win.isVisible(), win.isMinimized()]);
    if (!closed && !received) change(visible && !minimized);
  }).catch(() => { if (!closed && !received) change(true); });
  return () => {
    closed = true;
    void on.then((off) => off(), () => {});
  };
}

export const keyName = (key: string) => key.replace(/Key|Digit/, "").replaceAll("+", " + ");

export type Settings = {
  sharecode: string; steamid: string; mode: "kills" | "match"; only_highlights: boolean; play_length: "cuts" | "uncut" | "full_round"; include_victims: boolean;
  match_spectate_when_dead: boolean; pre: number; post: number; order: "auto" | "match" | "best_last" | "custom";
  /** Order of the rounds of this video, with order "custom"; never saved. */
  rounds?: number[];
  /** The big effect chosen for some rounds of this video, or none; never saved. */
  chosen?: Record<number, Big | null>;
  /** The rounds of each Short of this video, instead of the best ones; never saved. */
  short_rounds?: number[][]; auto_effects: boolean; death_screens: number; camera_paths: number; freezes: number; dives: number; travels: number; dollies: number; xrays: number; orbits: number; bullets: number; angles: number;
  enemy_replays: number; splits: number; bars: boolean; shake: boolean; feed: boolean; clutch_style: string;
  intro: boolean; slowmo: boolean; shorts: number; music: string; width: number; height: number; stretched: boolean; blur: boolean; focus: boolean; sky: string; filter: string; weather: string; saturation: number; fps: number; bitrate: string;
  encoder: string; recorder: "hlae" | "script"; clean_hud: boolean; skins: Record<string, string> | null; crossfade: number;
  normalize_audio: boolean; thumb_palette: string; output_dir: string; download_dir: string; favorites: string[]; hlae_dir: string; ffmpeg: string; cs2_dir: string;
  replay: ReplayOptions;
  /** `on` and `minutes` are not used: it goes from Start to Stop. */
  record: ReplayOptions;
  optimize: OptimizeOptions;
  clips: ClipOptions; language: "auto" | "en" | "pt"; theme: "auto" | "light" | "dark"; accent: string; glass: boolean; glass_background: boolean; zoom: number; youtube_privacy: "private" | "unlisted" | "public"; less_motion: boolean; tray: boolean; netcon_port: number; load_timeout: number;
};
export type ClipOptions = {
  on: boolean; auto: string[]; before: number; after: number; key: string; chime: string; length: number; height: number; fps: number; mbps: number;
  sound: "game" | "all" | "none"; dir: string; at_end: boolean; disk: boolean; discord: boolean;
};
export type ReplayOptions = { on: boolean; app: string; voice: boolean; minutes: number; height: number; fps: number; mbps: number; key: string; dir: string };
export type AppWindow = { exe: string; title: string; minimized: boolean };
export type Replay = { path: string; app: string; date: number; size: number; seconds: number };
export type ReplayData = { list: Replay[]; folder: string; status: { state: "" | "off" | "waiting" | "recording" | "paused"; problem: string; saving: boolean; ready: boolean } };
export type RecordData = { list: Replay[]; folder: string; status: { state: "" | "recording" | "waiting" | "paused" | "saving" | "failed"; app: string; problem: string; seconds: number } };
/** What happens by itself when CS2 opens. */
export type OptimizeOptions = { calm_others: boolean; overclock: boolean };
/** The PC in this second. Null: this PC does not tell it. `peak`: the highest numbers of the last match. */
export type Load = {
  cpu: number; ghz: number | null; gpu: number | null; vram_used: number | null; vram_total: number | null; ram_used: number; ram_total: number; gpu_temp: number | null;
  peak: { cpu: number; gpu: number | null; ram_used: number; vram_used: number | null; gpu_temp: number | null; seconds: number; gpu_mean: number } | null;
};
/** What holds the fps back. `video`: the setting, its level and the % of fps it costs. */
export type Fps = { cpu: string; ram: { sticks: number; speed: number; slow: boolean } | null; video: ["vsync" | "msaa" | "shadows" | "particles" | "textures", number, number][] | null };
export type WindowsStatus = { game_mode: boolean | null; gpu_scheduling: boolean | null; high_power: boolean | null; overclock: "off" | "on" | "taken" | null; cpu_overclock: boolean };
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
export type Accounts = { steam: boolean; ncs: boolean; youtube: boolean; youtube_dl: boolean; instagram: boolean; tiktok: boolean };
/** Where a video can be posted. */
export type Site = "youtube" | "instagram" | "tiktok";
export type Dashboard = {
  channelId: string; channel: string; subscribers: string | null; start: string; end: string; issue: string | null;
  lifetime: [string, string | null, string | null, string | null][];
  titles: Record<string, string>; top: [string, number, number][]; daily: [string, number][]; retention: [number, number][];
  traffic: [string, number][]; devices: [string, number][]; formats: [string, number][]; audience: [string, number][];
  total: [number, number, number, number, number, number, number, number, number, number] | null;
  comments: { video: string; author: string; text: string; at: string }[] | null;
};
export type Reach = { state: "off" | "pending" } | { state: "ready"; totals: Record<string, [number, number]>; days: number };
/** A video on its way to YouTube, or the last one. "thumbnail": the video is there already. `problem` with "done": why it has no thumbnail. */
export type Upload = { video: string; state: "" | "sending" | "thumbnail" | "done" | "error"; percent: number; id: string; problem: string; publish_at?: string | null };
export type Clip = { path: string; map: string; label: string; date: number };
export type ClipData = {
  list: Clip[]; folder: string;
  status: {
    state: "" | "off" | "waiting" | "idle" | "starting" | "recording"; problem: string; heard: boolean; pending: number;
    live: { map: string; ct: number; t: number; side: string; kills: number; deaths: number; assists: number };
  };
};
export type Demo = {
  path: string; name: string; date: number; ready: boolean; can_download?: boolean;
  info: Past | null;
  /** Maps of the matches downloaded in the same minute that are in a video; "*": this one is. */
  used: string[];
};
export type Summary = { map: string; score: string; duration: number; rounds: number };
export type Players = { players: [string, string][]; own: string; me: string | null };
export type Kill = { tick: number; weapon: string; victim: string; tags: string[] };
export type Moment = { match: number; round: number; badge: string; kills: Kill[]; seconds: number; best: boolean };
export type Big = "death" | "path" | "freeze" | "dive" | "travel" | "dolly" | "xray" | "orbit" | "bullet" | "angle" | "enemy" | "split";
/** A round of the video, in its place. `big`: its effect; `can`: the ones it takes. */
export type Card = { id: number; match: number; round: number; badge: string; seconds: number; big: Big | null; slow: boolean; clutch: number | null };
export type Preview = { player: string; map: string; stats: string; moments: Moment[]; count: number; strip: Card[]; notice: string | null; seconds: number; shorts: Choice[] };
/** A round Shorts can be made of, and the seconds it takes there. */
export type Choice = { id: number; match: number; map: string; round: number; badge: string; kills: string[]; seconds: number };
/** A program the app needs. `bundled`: comes with the app, which cannot download it. */
export type Tool = { id: string; name: string; why: string; path: string | null; bundled: boolean };
/** `url`: of what is downloaded, which for a link of Spotify is a video of YouTube. */
export type Media = { url: string; title: string; author: string; seconds: number; heights: number[] };
export type Download = { id: number; title: string; format: string; state: "waiting" | "running" | "done" | "error"; percent: number; path: string; error: string };
export type Outcome = { folder: string; videos: string[]; script: string | null; failed: string[] };
export type Entry = {
  video: string; title: string; description: string; tags: string[]; thumbnail: string; saved: string;
  published: boolean; youtube_id?: string; publish_at?: string | null; hidden: boolean; auto: boolean;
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

export type MoveProgress = { percent: number; moved: number; total: number; file: string };
export type MoveResult = { music: string; moved: number; stayed: number; problem: string | null };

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
  stats: () => invoke<{ career: Career | null; premier: { rating: number; wins: number } | null; history: Past[]; recent: Past[]; matches: MatchStats[]; missing: string[] }>("stats"),
  playChime: (name: string) => invoke<void>("play_chime", { name }),
  refreshHistory: () => invoke<void>("refresh_history"),
  addStats: (path: string) => invoke<void>("add_stats", { path }),
  clips: () => invoke<ClipData>("clips"),
  filesToMove: (settings: Settings) => invoke<number>("files_to_move", { settings }),
  changeFolders: (settings: Settings, update: (value: MoveProgress) => void) => {
    const progress = new Channel<MoveProgress>();
    progress.onmessage = update;
    return invoke<MoveResult>("change_folders", { settings, progress });
  },
  deleteClip: (path: string) => invoke<void>("delete_clip", { path }),
  replayState: (statusOnly = false) => invoke<ReplayData>("replay_state", { statusOnly }),
  replayWindows: () => invoke<AppWindow[]>("replay_windows"),
  replayRestore: (app: string) => invoke<void>("replay_restore", { app }),
  replayPreview: (app: string, each: (frame: ArrayBuffer | "closed" | "paused") => void) => {
    const to = new Channel<ArrayBuffer>();
    // The preview sends an empty buffer for a closed app and [1] for a suspended window.
    to.onmessage = (frame) => each(!frame.byteLength ? "closed" : frame.byteLength === 1 ? "paused" : frame);
    return invoke<void>("replay_preview", { app, to });
  },
  replayPreviewStop: () => invoke<void>("replay_preview_stop"),
  replaySave: () => invoke<string>("replay_save"),
  replayDelete: (path: string) => invoke<void>("replay_delete", { path }),
  recordState: () => invoke<RecordData>("record_state"),
  recordStart: () => invoke<void>("record_start"),
  recordStop: () => invoke<string>("record_stop"),
  recordDiscard: () => invoke<void>("record_discard"),
  recordDelete: (path: string) => invoke<void>("record_delete", { path }),
  videos: () => invoke<Entry[]>("videos"),
  saveVideo: (entry: Entry) => invoke<Entry>("save_video", { entry }),
  setPublished: (video: string, on: boolean) => invoke<void>("set_published", { video, on }),
  shortRounds: (video: string) => invoke<Choice[]>("short_rounds", { video }),
  makeShorts: (video: string, rounds: number[][]) => invoke<void>("make_shorts", { video, rounds }),
  deleteVideo: (video: string) => invoke<void>("delete_video", { video }),
  setHidden: (video: string, on: boolean) => invoke<void>("set_hidden", { video, on }),
  texts: (video: string) => invoke<Texts>("texts", { video }),
  thumbSource: (video: string, round: number) => invoke<ThumbSource>("thumb_source", { video, round }),
  saveThumbs: (video: string, images: [string, string][]) => invoke<string[]>("save_thumbs", { video, images }),
  cover: (video: string) => invoke<ArrayBuffer>("cover", { video }),
  image: (path: string) => invoke<ArrayBuffer>("image", { path }),
  glass: (on: boolean, dark: boolean) => invoke<boolean>("glass", { on, dark }),
  zoom: (percent: number) => invoke<void>("zoom", { percent }),
  reveal: (path: string) => invoke<void>("reveal", { path }),
  open: (path: string) => invoke<void>("open", { path }),
  accounts: () => invoke<Accounts>("accounts"),
  signIn: (service: keyof Accounts) => invoke<boolean>("sign_in", { service }),
  signOut: (service: keyof Accounts) => invoke<void>("sign_out", { service }),
  openUpload: (site: Site) => invoke<void>("open_upload", { site }),
  /** `ready`: the person has put their keys in Settings. */
  youtube: () => invoke<{ ready: boolean; channel: string | null; upload: Upload }>("youtube"),
  /** Fails if Google does not know them. Empty ones take them off. */
  youtubeKeys: (id: string, secret: string) => invoke<void>("youtube_keys", { id, secret }),
  youtubeSignIn: () => invoke<void>("youtube_sign_in"),
  youtubeSignOut: () => invoke<void>("youtube_sign_out"),
  publish: (entry: Entry, privacy: string, kids: boolean, publishAt: string | null) => invoke<void>("publish", { entry, privacy, kids, publishAt }),
  stopPublishing: () => invoke<void>("stop_publishing"),
  studio: (channel: string, video: string, days: number, page: string) => invoke<{ login?: boolean; hours?: string; impressions?: string; ctr?: string; days?: number; comments?: Dashboard["comments"] } | null>("youtube_studio", { channel, video, days, page }),
  dashboard: (days: number, video: string) => invoke<Dashboard>("youtube_dashboard", { days, video }),
  reach: (days: number, enable = false) => invoke<Reach>("youtube_reach", { days, enable }),
  visit: (video: string, studio = false) => invoke<void>("youtube_visit", { video, studio }),
  editSchedule: (video: string) => invoke<void>("youtube_visit", { video, studio: true, edit: true }),
  syncYoutubeUploads: () => invoke<[number, number]>("sync_youtube_uploads"),
  openPublished: () => invoke<void>("open_published"),
  openMusic: (page: string, area: Area) => invoke<void>("open_music", { page, area }),
  placeMusic: (area: Area) => invoke<void>("place_music", { area }),
  closeMusic: () => invoke<void>("close_music"),
  playingSong: () => invoke<[url: string, name: string]>("playing_song"),
  tools: () => invoke<Tool[]>("tools"),
  installTools: (ids: string[]) => invoke<void>("install_tools", { ids }),
  mediaInfo: (url: string) => invoke<Media>("media_info", { url }),
  downloads: () => invoke<Download[]>("downloads"),
  download: (url: string, title: string, video: boolean, quality: number) => invoke<number>("download", { url, title, video, quality }),
  dropDownload: (id: number) => invoke<void>("drop_download", { id }),
  watchLoad: (on: boolean) => invoke<void>("watch_load", { on }),
  fpsFacts: () => invoke<Fps>("fps_facts"),
  cleanRam: () => invoke<{ freed: number }>("clean_ram"),
  cleanTemp: () => invoke<{ freed: number; skipped: number }>("clean_temp"),
  binSize: () => invoke<{ bytes: number; count: number }>("bin_size"),
  emptyBin: () => invoke<void>("empty_bin"),
  windowsStatus: () => invoke<WindowsStatus>("windows_status"),
  openWindowsPage: (page: "game_mode" | "graphics" | "power" | "cpu_overclock") => invoke<void>("open_windows_page", { page }),
};

export const mmss = (s: number) => `${Math.floor(Math.round(s) / 60)}:${String(Math.round(s) % 60).padStart(2, "0")}`;
export const baseName = (path: string) => path.split(/[\\/]/).pop() ?? path;
export const isShort = (path: string) => /^short(_\d+)?\.mp4$/.test(baseName(path));
/** A video of highlights, which Shorts can be made of. */
export const isHighlights = (path: string) => baseName(path).startsWith("meus_highlights");
export const parentName = (path: string) => path.split(/[\\/]/).at(-2) ?? "";

export function day(ms: number) {
  const d = new Date(ms), now = new Date();
  const days = Math.round((new Date(now.toDateString()).getTime() - new Date(d.toDateString()).getTime()) / 864e5);
  if (days === 0) return tr("Today", "Hoje");
  if (days === 1) return tr("Yesterday", "Ontem");
  return d.toLocaleDateString(locale, { day: "numeric", month: "long", year: d.getFullYear() === now.getFullYear() ? undefined : "numeric" });
}
export const time = (ms: number) => new Date(ms).toLocaleTimeString(locale, { hour: "2-digit", minute: "2-digit" });
export const when = (ms: number) => `${day(ms)}, ${time(ms)}`;

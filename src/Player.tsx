// Video player over the whole window: it grows out of the cover that was clicked and goes back to it.
import { convertFileSrc } from "@tauri-apps/api/core";
import { Maximize, Minimize, Pause, Play, RotateCcw, RotateCw, Volume2, VolumeX, X } from "lucide-react";
import { motion } from "motion/react";
import { Dialog, Slider } from "radix-ui";
import { type RefObject, useEffect, useRef, useState } from "react";
import { api, type Entry, mmss } from "./api";
import { Button, Picture, spring, useTry } from "./ui";
import { tr } from "./i18n";

export type Playing = { entry: Entry; from: DOMRect };
/** Plays `entry`, growing out of `cover`. */
export type PlayFn = (entry: Entry, cover: Element) => void;

/** Thumbnail of a video; without one, a small frame of it: a list of <video> opens every file and makes the app stutter. */
export const Cover = ({ entry, version }: { entry: Entry; version: number }) =>
  entry.thumbnail ? <Picture path={entry.thumbnail} version={version} /> : <Picture path={entry.video} version={version} load={api.cover} keep />;

type VideoRef = RefObject<HTMLVideoElement | null>;
const VOLUME = "player-volume";

/** Time bar. Follows the video on every frame and the pointer 1:1 while dragging. */
function Scrubber({ video }: { video: VideoRef }) {
  const [time, setTime] = useState(0);
  const target = useRef<number | null>(null); // where the pointer is while dragging
  useEffect(() => {
    let frame = 0;
    const tick = () => {
      if (target.current === null && video.current) setTime(video.current.currentTime);
      frame = requestAnimationFrame(tick);
    };
    tick();
    return () => cancelAnimationFrame(frame);
  }, []);
  const length = video.current?.duration || 0;
  const drag = (t: number) => {
    target.current = t;
    setTime(t);
    if (!video.current!.seeking) video.current!.currentTime = t; // one seek at a time
  };
  const drop = () => {
    if (target.current !== null) video.current!.currentTime = target.current;
    target.current = null;
  };
  return (
    <div className="scrub">
      <span>{mmss(time)}</span>
      <Slider.Root className="slider" value={[time]} max={length || 1} step={0.01} disabled={!length}
        onValueChange={([t]) => drag(t)} onValueCommit={drop} onLostPointerCapture={drop}
        onKeyDownCapture={(e) => { if (e.key.startsWith("Arrow")) e.preventDefault(); /* the player's own shortcuts */ }}>
        <Slider.Track className="track"><Slider.Range className="range" /></Slider.Track>
        <Slider.Thumb className="knob" aria-label={tr("Position in the video", "Posição no vídeo")} aria-valuetext={tr(`${mmss(time)} of ${mmss(length)}`, `${mmss(time)} de ${mmss(length)}`)} />
      </Slider.Root>
      <span>-{mmss(Math.max(0, length - time))}</span>
    </div>
  );
}

// Two parts because Radix mounts the portal late: the video only exists once Screen is there.
export const Player = (p: { playing: Playing; close: () => void }) => (
  <Dialog.Root open><Dialog.Portal><Screen {...p} /></Dialog.Portal></Dialog.Root>
);

function Screen({ playing: { entry, from }, close }: { playing: Playing; close: () => void }) {
  const video = useRef<HTMLVideoElement>(null);
  const root = useRef<HTMLDivElement>(null);
  const bar = useRef<HTMLDivElement>(null);
  const idle = useRef(0);
  const [on, setOn] = useState(false);
  const [started, setStarted] = useState(false);
  const [broken, setBroken] = useState(false);
  const [shown, setShown] = useState(true);
  const [full, setFull] = useState(false);
  const [volume, setVolume] = useState(() => Number(localStorage.getItem(VOLUME) ?? 1));
  const [muted, setMuted] = useState(false);
  const attempt = useTry();

  // Where the cover is, as a transform of the final frame.
  const [w, h] = [innerWidth, innerHeight];
  const cover = { x: from.x + from.width / 2 - w / 2, y: from.y + from.height / 2 - h / 2, scale: from.width / Math.min(w, (h * 16) / 9) };

  const wake = () => {
    setShown(true);
    clearTimeout(idle.current);
    idle.current = window.setTimeout(() => {
      if (!video.current?.paused && !bar.current?.matches(":hover")) setShown(false);
    }, 2200);
  };
  const toggle = () => {
    const v = video.current!;
    if (v.paused) v.play().catch(() => {}); // a file that cannot play is reported by onError
    else v.pause();
  };
  const skip = (s: number) => { const v = video.current!; v.currentTime = Math.min(v.duration || 0, Math.max(0, v.currentTime + s)); };
  const louder = (v: number) => { setMuted(false); setVolume(Math.min(1, Math.max(0, v))); };
  const fullscreen = () => void (document.fullscreenElement ? document.exitFullscreen() : root.current!.requestFullscreen()).catch(() => {});
  const leave = () => {
    if (document.fullscreenElement) void document.exitFullscreen();
    video.current?.pause();
    close();
  };

  useEffect(() => {
    const v = video.current!;
    v.volume = volume;
    v.muted = muted;
    localStorage.setItem(VOLUME, `${volume}`);
  }, [volume, muted]);
  useEffect(wake, [on]);
  useEffect(() => {
    const v = video.current!;
    const change = () => setFull(!!document.fullscreenElement);
    document.addEventListener("fullscreenchange", change);
    return () => {
      document.removeEventListener("fullscreenchange", change);
      clearTimeout(idle.current);
      v.removeAttribute("src"); // lets go of the file
      v.load();
    };
  }, []);

  const keys: Record<string, () => void> = {
    " ": toggle, k: toggle, arrowleft: () => skip(-10), arrowright: () => skip(10),
    arrowup: () => louder(volume + 0.1), arrowdown: () => louder(volume - 0.1), m: () => setMuted(!muted), f: fullscreen,
  };

  return (
    <Dialog.Content ref={root} className={`player ${shown || !on ? "" : "idle"}`} aria-describedby={undefined}
      onOpenAutoFocus={(e) => { e.preventDefault(); root.current!.focus(); }}
      onPointerMove={wake} onEscapeKeyDown={leave}
      onKeyDown={(e) => {
        const run = keys[e.key.toLowerCase()];
        if (!run || e.ctrlKey || e.altKey || e.metaKey || (e.key === " " && (e.target as HTMLElement).closest("button"))) return;
        e.preventDefault();
        wake();
        run();
      }}>
      <motion.div className="player-back" initial={{ opacity: 0 }} animate={{ opacity: 1 }} exit={{ opacity: 0 }} transition={spring} />
      <motion.div className="player-stage" transition={{ ...spring, duration: 0.42 }}
        initial={{ ...cover, borderRadius: 14 / cover.scale }} animate={{ x: 0, y: 0, scale: 1, borderRadius: 0 }}
        exit={{ ...cover, borderRadius: 14 / cover.scale, opacity: [1, 1, 0] }} onClick={toggle} onDoubleClick={fullscreen}>
        <video ref={video} src={convertFileSrc(entry.video)} autoPlay onPlay={() => setOn(true)} onPause={() => setOn(false)}
          onPlaying={() => setStarted(true)} onError={() => setBroken(true)} />
        {entry.thumbnail && <div className={`player-cover ${started ? "gone" : ""}`}><Picture path={entry.thumbnail} /></div>}
      </motion.div>

      <motion.div className="player-chrome" initial={{ opacity: 0 }} animate={{ opacity: 1 }} exit={{ opacity: 0, transition: { duration: 0.12 } }} transition={{ delay: 0.12 }}>
        <div className="player-top" data-tauri-drag-region>
          <button type="button" className="glass round" aria-label={tr("Close the video", "Fechar o vídeo")} onClick={leave}><X size={18} /></button>
          <Dialog.Title data-tauri-drag-region>{entry.title}</Dialog.Title>
        </div>
        {broken ? (
          <div className="player-error glass" role="alert">
            <p>{tr("Could not play this video here. The file may have been moved, or it uses a format Windows does not play in the app.", "Não consegui tocar este vídeo aqui. O arquivo pode ter sido movido ou usar um formato que o Windows não toca no app.")}</p>
            <Button onClick={() => attempt(() => api.open(entry.video))}>{tr("Open in the Windows player", "Abrir no player do Windows")}</Button>
          </div>
        ) : (
          <div className="player-bar glass" ref={bar}>
            <div className="player-buttons">
              <div className="player-volume">
                <button type="button" aria-label={muted || !volume ? tr("Unmute", "Ligar o som") : tr("Mute", "Desligar o som")} onClick={() => (volume ? setMuted(!muted) : louder(1))}>
                  {muted || !volume ? <VolumeX size={19} /> : <Volume2 size={19} />}
                </button>
                <Slider.Root className="slider" value={[muted ? 0 : volume]} max={1} step={0.01} onValueChange={([v]) => louder(v)}
                  onKeyDownCapture={(e) => { if (e.key.startsWith("Arrow")) e.preventDefault(); }}>
                  <Slider.Track className="track"><Slider.Range className="range" /></Slider.Track>
                  <Slider.Thumb className="knob" aria-label="Volume" />
                </Slider.Root>
              </div>
              <button type="button" className="skip" aria-label={tr("Back 10 seconds", "Voltar 10 segundos")} onClick={() => skip(-10)}><RotateCcw size={27} strokeWidth={1.6} /><b>10</b></button>
              <button type="button" className="main" aria-label={on ? tr("Pause", "Pausar") : tr("Play", "Assistir")} onClick={toggle}>
                {on ? <Pause size={30} fill="currentColor" strokeWidth={0} /> : <Play size={30} fill="currentColor" strokeWidth={0} />}
              </button>
              <button type="button" className="skip" aria-label={tr("Forward 10 seconds", "Avançar 10 segundos")} onClick={() => skip(10)}><RotateCw size={27} strokeWidth={1.6} /><b>10</b></button>
              <button type="button" className="last" aria-label={full ? tr("Exit full screen", "Sair da tela cheia") : tr("Full screen", "Tela cheia")} onClick={fullscreen}>{full ? <Minimize size={18} /> : <Maximize size={18} />}</button>
            </div>
            <Scrubber video={video} />
          </div>
        )}
      </motion.div>
    </Dialog.Content>
  );
}

import { listen } from "@tauri-apps/api/event";
import { X } from "lucide-react";
import { Dialog } from "radix-ui";
import { useEffect, useRef, useState } from "react";
import { api, baseName } from "./api";
import { Button, Segmented, useNotify, useTry } from "./ui";
import { tr } from "./i18n";

/** Pages of ncs.io. */
const STYLES: [string, string][] = [
  ["playlist/ascension-phonk", "Phonk"], ["playlist/gaming-music-2026", "Gaming"], ["playlist/internet-music", tr("Viral", "Virais")],
  ["playlist/ncs-trap-music", "Trap"], ["playlist/ncs-drum-and-bass", "Drum and bass"], ["playlist/ncs-dubstep", "Dubstep"],
  ["playlist/ncs-top-100", "Top 100"], ["free-music", tr("All", "Todas")],
];

/** NCS's songs. The list is a second webview, which covers the empty area of this sheet. */
export function Songs({ open, close, choose }: { open: boolean; close: () => void; choose: (file: string) => void }) {
  const [page, setPage] = useState(STYLES[0][0]);
  const [busy, setBusy] = useState(false);
  const area = useRef<HTMLDivElement>(null);
  const notify = useNotify(), attempt = useTry();
  const place = () => {
    const r = area.current!.getBoundingClientRect();
    return { x: r.x, y: r.y, w: r.width, h: r.height };
  };

  useEffect(() => {
    if (!open) return;
    setBusy(false);
    const off = listen<{ file: string | null; problem: string | null }>("song", ({ payload: { file, problem } }) => {
      setBusy(!file && !problem);
      if (problem) notify(problem);
      if (!file) return;
      choose(file);
      notify(tr(`${baseName(file)} will play in the video.`, `${baseName(file)} vai tocar no vídeo.`));
      close();
    });
    const resized = () => area.current && api.placeMusic(place());
    addEventListener("resize", resized);
    return () => {
      removeEventListener("resize", resized);
      off.then((f) => f());
      api.closeMusic();
    };
  }, [open]);
  useEffect(() => {
    if (!open) return;
    const t = setTimeout(() => attempt(() => api.openMusic(page, place())), 300); // the sheet has stopped moving
    return () => clearTimeout(t);
  }, [open, page]);

  return (
    <Dialog.Root open={open} onOpenChange={(v) => !v && close()}>
      <Dialog.Portal>
        <Dialog.Overlay className="scrim" />
        <Dialog.Content className="sheet" aria-describedby={undefined}>
          <header>
            <Dialog.Title>{busy ? tr("Downloading the song…", "Baixando a música…") : tr("NCS music", "Músicas da NCS")}</Dialog.Title>
            <Dialog.Close asChild><Button look="plain" aria-label={tr("Close", "Fechar")} icon={<X size={17} />} /></Dialog.Close>
          </header>
          <Segmented label={tr("Genre", "Estilo")} value={page} set={setPage} options={STYLES} />
          <div ref={area} className="ncs">{tr("Loading the songs…", "Carregando as músicas…")}</div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

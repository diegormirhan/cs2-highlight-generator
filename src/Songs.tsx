import { listen } from "@tauri-apps/api/event";
import { Music, X } from "lucide-react";
import { Dialog } from "radix-ui";
import { useEffect, useRef, useState } from "react";
import { api, baseName, type Download } from "./api";
import { Button, Segmented, useNotify, useTry } from "./ui";
import { tr } from "./i18n";

const YOUTUBE = "https://music.youtube.com/";
/** The lists of NCS. */
const NCS = ([
  ["playlist/ascension-phonk", "Phonk"], ["playlist/gaming-music-2026", "Gaming"], ["playlist/internet-music", tr("Viral", "Virais")],
  ["playlist/ncs-trap-music", "Trap"], ["playlist/ncs-drum-and-bass", "Drum and bass"], ["playlist/ncs-dubstep", "Dubstep"],
  ["playlist/ncs-top-100", "Top 100"], ["free-music", tr("All", "Todas")],
] as [string, string][]).map(([path, name]) => [`https://ncs.io/${path}`, name] as [string, string]);

/** Where to choose the song of the video. The site is a second webview, which covers the empty area of this sheet. */
export function Songs({ open, close, choose }: { open: boolean; close: () => void; choose: (file: string) => void }) {
  const [page, setPage] = useState(YOUTUBE);
  const [id, setId] = useState(0); // of the download of YouTube Music, 0 = none
  const [busy, setBusy] = useState(false); // NCS is downloading
  const [percent, setPercent] = useState(0);
  const [problem, setProblem] = useState(""); // in the sheet: the site covers the usual notice
  const area = useRef<HTMLDivElement>(null);
  const notify = useNotify(), attempt = useTry();
  const place = () => {
    const r = area.current!.getBoundingClientRect(), k = devicePixelRatio; // it has the zoom of the page too
    return { x: r.x * k, y: r.y * k, w: r.width * k, h: r.height * k };
  };

  const done = (file: string) => {
    choose(file);
    notify(tr(`${baseName(file)} will play in the video.`, `${baseName(file)} vai tocar no vídeo.`));
    close();
  };

  useEffect(() => {
    if (!open) return;
    setBusy(false);
    const off = listen<{ file: string | null; problem: string | null }>("song", ({ payload: { file, problem } }) => {
      setBusy(!file && !problem);
      setProblem(problem ?? "");
      if (file) done(file);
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
    setProblem("");
    const t = setTimeout(() => attempt(() => api.openMusic(page, place())), 300); // the sheet has stopped moving
    return () => clearTimeout(t);
  }, [open, page]);
  useEffect(() => {
    if (!id) return;
    const look = (all: Download[]) => {
      const d = all.find((d) => d.id === id);
      if (d?.state === "running") return setPercent(d.percent);
      if (d?.state === "waiting") return;
      setId(0);
      if (d?.state === "error") setProblem(d.error);
      if (d?.state === "done") done(d.path);
    };
    const on = listen<Download[]>("downloads", ({ payload }) => look(payload));
    return () => void on.then((off) => off());
  }, [id]);

  const use = async () => {
    setProblem("");
    setPercent(0);
    try {
      const [url, name] = await api.playingSong();
      setId(await api.download(url, name, false, 320));
    } catch (e) {
      setProblem(String(e));
    }
  };
  const youtube = page === YOUTUBE;
  return (
    <Dialog.Root open={open} onOpenChange={(v) => !v && close()}>
      <Dialog.Portal>
        <Dialog.Overlay className="scrim" />
        <Dialog.Content className="sheet" aria-describedby={undefined}>
          <header>
            <Dialog.Title>{busy ? tr("Downloading the song…", "Baixando a música…") : tr("Find a song", "Procurar música")}</Dialog.Title>
            <Dialog.Close asChild><Button look="plain" aria-label={tr("Close", "Fechar")} icon={<X size={17} />} /></Dialog.Close>
          </header>
          <div className="sites">
            <Segmented label={tr("Site", "Site")} value={youtube ? "youtube" : "ncs"} set={(s) => setPage(s === "youtube" ? YOUTUBE : NCS[0][0])} options={[["youtube", "YouTube Music"], ["ncs", "NCS"]]} />
          </div>
          {!youtube && <Segmented label={tr("Genre", "Estilo")} value={page} set={setPage} options={NCS} />}
          <div ref={area} className="site">{tr("Loading the songs…", "Carregando as músicas…")}</div>
          <footer>
            {problem ? <p className="problem" role="alert">{problem}</p> : <p className="note">{youtube
              ? tr("Play the song you want and click Use. YouTube may claim, or block, a video with someone else's song.", "Toque a música que quiser e clique em Usar. O YouTube pode marcar, ou bloquear, um vídeo com música de outra pessoa.")
              : tr("Free for videos. The credit goes to the description by itself.", "Livres para vídeos. O crédito vai sozinho para a descrição.")}</p>}
            {youtube && <Button look="primary" disabled={!!id} onClick={use} icon={<Music size={15} />}>{!id ? tr("Use this song", "Usar esta música") : percent < 100 ? tr(`Downloading… ${Math.round(percent)}%`, `Baixando… ${Math.round(percent)}%`) : tr("Converting…", "Convertendo…")}</Button>}
          </footer>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

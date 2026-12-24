import { listen } from "@tauri-apps/api/event";
import { FolderOpen, Music, X } from "lucide-react";
import { type FormEvent, useEffect, useState } from "react";
import { api, type Download, type Media, mmss, type Settings, type Tool } from "./api";
import { Button, Group, Options, PathRow, Row, Segmented, Select, useNotify, useTry } from "./ui";
import { useFolders } from "./SettingsPage";
import { tr } from "./i18n";

const kbpsOptions = (): [string, string][] => [["320", tr("320 kbps, the best", "320 kbps, a melhor")], ["256", "256 kbps"], ["192", "192 kbps"], ["128", tr("128 kbps, smaller file", "128 kbps, arquivo menor")]];
const SIZES: Record<number, string> = { 2160: " (4K)", 1440: " (2K)", 1080: " (Full HD)", 720: " (HD)" };
// kept when the user looks at another page
let last: { url: string; media: Media | null; format: "mp3" | "mp4"; kbps: string; height: string } = { url: "", media: null, format: "mp3", kbps: "320", height: "0" };

/** Songs and videos of other sites, as MP3 or MP4. */
export function Downloads({ settings, change, tools }: { settings: Settings; change: (s: Partial<Settings>) => void; tools: () => void }) {
  const [form, setForm] = useState(last);
  last = form;
  const set = (p: Partial<typeof form>) => setForm((f) => ({ ...f, ...p }));
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState("");
  const [list, setList] = useState<Download[]>([]);
  const [missing, setMissing] = useState<Tool[]>([]);
  const notify = useNotify(), attempt = useTry();
  const { setFolder, ask } = useFolders({ settings, change });

  useEffect(() => {
    attempt(() => api.downloads().then(setList));
    attempt(() => api.tools().then((all) => setMissing(all.filter((t) => !t.path && ["ytdlp", "ffmpeg", "deno"].includes(t.id)))));
    const on = listen<Download[]>("downloads", ({ payload }) => setList(payload));
    return () => void on.then((off) => off());
  }, []);

  const { url, media, format, kbps, height } = form;
  const find = async (e: FormEvent) => {
    e.preventDefault();
    if (!url.trim() || busy) return;
    setBusy(true);
    setProblem("");
    set({ media: null });
    try {
      set({ media: await api.mediaInfo(url), height: "0" });
    } catch (e) {
      setProblem(String(e));
    } finally {
      setBusy(false);
    }
  };
  const video = format === "mp4";
  const get = () => attempt(() => api.download(media!.url, media!.title, video, Number(video ? height : kbps)));
  const heights: [string, string][] = [["0", tr("The best there is", "A melhor que houver")], ...(media?.heights ?? []).map((h) => [`${h}`, `${h}p${SIZES[h] ?? ""}`] as [string, string])];

  return (
    <div className="page download-page">
      <header className="page-head">
        <h1>{tr("Download music", "Baixar música")}</h1>
        <Options title={tr("Download settings", "Ajustes dos downloads")}>
          <Group><PathRow label={tr("Folder of the downloads", "Pasta dos downloads")} value={settings.download_dir} set={(download_dir) => setFolder({ download_dir })} empty="" /></Group>
        </Options>
      </header>

      {missing.length > 0 && (
        <Group>
          <Row label={tr(`Not installed: ${missing.map((t) => t.name).join(", ")}`, `Falta instalar: ${missing.map((t) => t.name).join(", ")}`)} hint={tr("The app downloads and installs it for you", "O app baixa e instala para você")}>
            <Button look="primary" onClick={tools}>{tr("Go to Settings", "Ir para Ajustes")}</Button>
          </Row>
        </Group>
      )}

      <form onSubmit={find}>
        <div className="paste">
          <input value={url} onChange={(e) => set({ url: e.target.value, media: null })} placeholder={tr("Paste a link from YouTube, Spotify, SoundCloud or another site", "Cole o link do YouTube, Spotify, SoundCloud ou outro site")} aria-label={tr("Address of the video or song", "Endereço do vídeo ou da música")} spellCheck={false} />
          <Button type="submit" look={media ? undefined : "primary"} disabled={!url.trim() || busy}>{busy ? tr("Searching…", "Buscando…") : tr("Search", "Buscar")}</Button>
        </div>
        {problem && <p className="problem" role="alert">{problem}</p>}
      </form>

      {media && (
        <Group note={tr("Download only what you may use: copyrighted music can get your video blocked on YouTube.", "Baixe só o que você pode usar: música com direitos autorais pode bloquear seu vídeo no YouTube.")}>
          <Row label={media.title} hint={[media.author, media.seconds > 0 && mmss(media.seconds)].filter(Boolean).join(" · ")}>{null}</Row>
          <Row label={tr("Format", "Formato")}>
            <Segmented label={tr("Format", "Formato")} value={format} set={(v) => set({ format: v })} options={media.heights.length ? [["mp3", tr("MP3, sound only", "MP3, só o som")], ["mp4", tr("MP4, with video", "MP4, com vídeo")]] : [["mp3", tr("MP3, sound only", "MP3, só o som")]]} />
          </Row>
          <Row label={tr("Quality", "Qualidade")}>
            {video ? <Select label={tr("Video quality", "Qualidade do vídeo")} value={height} set={(v) => set({ height: v })} options={heights} /> : <Select label={tr("Sound quality", "Qualidade do som")} value={kbps} set={(v) => set({ kbps: v })} options={kbpsOptions()} />}
          </Row>
          <Row label=""><Button look="primary" onClick={get}>{tr("Download", "Baixar")} {format.toUpperCase()}</Button></Row>
        </Group>
      )}

      <Group>
        <PathRow label={tr("Save to", "Salvar em")} value={settings.download_dir} set={(download_dir) => setFolder({ download_dir })} empty="" />
      </Group>

      {list.length > 0 && (
        <Group title="Downloads">
          {list.map((d) => (
            <div key={d.id} className="row">
              <div className="row-text">
                <span className="ellipsis" title={d.title}>{d.title}</span>
                <small role={d.state === "error" ? "alert" : undefined}>{d.state === "error" ? d.error : `${d.format}${{ waiting: tr(" · waiting", " · na fila"), running: d.percent < 100 ? ` · ${Math.round(d.percent)}%` : tr(" · converting…", " · convertendo…"), done: tr(" · done", " · pronto") }[d.state]}`}</small>
                {d.state === "running" && <div className="bar" role="progressbar" aria-label={d.title} aria-valuenow={Math.round(d.percent)}><span style={{ width: `${d.percent}%` }} /></div>}
              </div>
              {d.state === "done" && d.path.endsWith(".mp3") && (
                <Button icon={<Music size={14} />} disabled={settings.music === d.path} onClick={() => { change({ music: d.path }); notify(tr("This song goes in the next video.", "Essa música vai no próximo vídeo.")); }}>{settings.music === d.path ? tr("In the video", "No vídeo") : tr("Use in the video", "Usar no vídeo")}</Button>
              )}
              {d.state === "done" && <Button look="plain" aria-label={tr("Show in folder", "Mostrar na pasta")} title={tr("Show in folder", "Mostrar na pasta")} icon={<FolderOpen size={16} />} onClick={() => attempt(() => api.reveal(d.path))} />}
              <Button look="plain" aria-label={d.state === "running" || d.state === "waiting" ? tr("Cancel", "Cancelar") : tr("Remove from the list", "Tirar da lista")} title={d.state === "running" || d.state === "waiting" ? tr("Cancel", "Cancelar") : tr("Remove from the list", "Tirar da lista")} icon={<X size={16} />} onClick={() => attempt(() => api.dropDownload(d.id))} />
            </div>
          ))}
        </Group>
      )}
      {ask}
    </div>
  );
}

import { open as pickFile } from "@tauri-apps/plugin-dialog";
import { Check, ChevronDown, ChevronLeft, EyeOff, ExternalLink, FolderOpen, Image as ImageIcon, Play, Smartphone, Trash2, Type, Upload } from "lucide-react";
import { DropdownMenu } from "radix-ui";
import { useEffect, useRef, useState } from "react";
import { api, type Choice, type Entry, isHighlights, isShort, type Settings, type Site, type ThumbSource, type Texts, type Upload as Sent, when } from "./api";
import { FONTS, fontName, styled } from "./fonts";
import { Cover, type PlayFn } from "./Player";
import { Publish, useScheduled } from "./Publish";
import { choosePlaces, chosenPlaces, headlines, headlineKey, makeThumbs, PALETTES, styleOf, STYLES } from "./thumbs";
import { VideoSettings } from "./SettingsPage";
import { ShortsPicker } from "./Shorts";
import { Button, Confirm, CopyButton, Options, Picture, Segmented, Select, Switch, useNotify, useTry } from "./ui";
import { tr } from "./i18n";

const date = (e: Entry) => when(new Date(e.saved.replace(" ", "T")).getTime());

function PublishBadge({ entry }: { entry: Entry }) {
  const at = useScheduled(entry.publish_at);
  return <span className="chip">{at ? tr(`Goes live ${at}`, `Sai ${at}`) : <><Check size={12} strokeWidth={3} />{tr("Published", "Publicado")}</>}</span>;
}

let lastTab: "videos" | "shorts" = "videos"; // kept when the user looks at another page
export const showShorts = () => { lastTab = "shorts"; };

async function syncUploads(refresh: () => unknown, notify: ReturnType<typeof useNotify>) {
  const [linked, missing] = await api.syncYoutubeUploads();
  if (linked) await refresh();
  if (missing) notify(tr("Some videos could not be uniquely matched on YouTube.", "Não foi possível identificar com certeza alguns vídeos no YouTube."));
}

export function Videos({ settings, change, entries, refresh, choose, play }: { settings: Settings; change: (s: Partial<Settings>) => void; entries: Entry[] | null; refresh: () => Promise<unknown>; choose: (e: Entry) => void; play: PlayFn }) {
  const [tab, setTab] = useState(lastTab);
  const [picked, setPicked] = useState<string[] | null>(null); // null: not choosing
  const [deleting, setDeleting] = useState(false);
  const notify = useNotify(), attempt = useTry();
  lastTab = tab;
  const missing = entries?.some((e) => e.published && !e.youtube_id);
  useEffect(() => {
    if (missing) attempt(() => syncUploads(refresh, notify));
  }, [missing]);
  const of = (t: typeof tab) => entries?.filter((e) => isShort(e.video) === (t === "shorts")) ?? [];
  const shown = of(tab);
  const count = picked?.length ?? 0, shorts = tab === "shorts";
  const many = tr(`${count} ${shorts ? (count === 1 ? "Short" : "Shorts") : count === 1 ? "video" : "videos"}`, `${count} ${shorts ? (count === 1 ? "Short" : "Shorts") : count === 1 ? "vídeo" : "vídeos"}`);
  const mark = (video: string) => setPicked((p) => p && (p.includes(video) ? p.filter((v) => v !== video) : [...p, video]));
  const erase = () => attempt(async () => {
    const failed: string[] = [];
    let problem = "";
    for (const video of picked ?? []) await api.deleteVideo(video).catch((e) => { failed.push(video); problem = String(e); });
    await refresh();
    setPicked(failed.length ? failed : null);
    if (failed.length) throw tr(`${failed.length} of ${count} did not go to the Recycle Bin. ${problem}`, `${failed.length} de ${count} não ${failed.length === 1 ? "foi" : "foram"} para a Lixeira. ${problem}`);
    notify(tr(`${many} in the Recycle Bin.`, `${many} na Lixeira.`));
  });
  return (
    <div className={`page ${picked ? "choosing" : ""}`}>
      <header className="page-head"><h1>{tr("Videos", "Vídeos")}</h1><Options title={tr("Video settings", "Ajustes dos vídeos")}><VideoSettings settings={settings} change={change} /></Options></header>
      {!!entries?.length && (
        <div className="tabs two pick">
          <Segmented label={tr("Videos", "Vídeos")} value={tab} set={(t) => { setTab(t); setPicked(picked && []); }} options={[["videos", tr(`Videos  ${of("videos").length}`, `Vídeos  ${of("videos").length}`)], ["shorts", `Shorts  ${of("shorts").length}`]]} />
          {!!shown.length && (
            <div className="actions">
              {picked && count < shown.length && <Button look="plain" onClick={() => setPicked(shown.map((e) => e.video))}>{tr("Select all", "Marcar todos")}</Button>}
              <Button look="plain" onClick={() => setPicked(picked ? null : [])}>{picked ? tr("Cancel", "Cancelar") : tr("Select", "Selecionar")}</Button>
            </div>
          )}
        </div>
      )}
      {!!entries?.length && !shown.length && (
        <div className="empty"><h2>{tab === "shorts" ? tr("No Shorts", "Nenhum Short") : tr("No videos", "Nenhum vídeo")}</h2><p>{tab === "shorts" ? tr("Choose how many you want when you make the video, or open a video and click Make Shorts.", "Escolha quantos quer na hora de gerar o vídeo, ou abra um vídeo e clique em Gerar Shorts.") : tr("The full videos you make show up here.", "Os vídeos completos que você gerar aparecem aqui.")}</p></div>
      )}
      {entries?.length === 0 && (
        <div className="empty"><h2>{tr("No videos yet", "Nenhum vídeo ainda")}</h2><p>{tr("The videos you make show up here, with the title, description and thumbnail ready for YouTube.", "Os vídeos que você gerar aparecem aqui, com título, descrição e capa prontos para o YouTube.")}</p></div>
      )}
      <div className="grid">
        {shown.map((e) => (
          <article key={e.video} className="card">
            <button type="button" className="poster" onClick={() => (picked ? mark(e.video) : choose(e))} aria-label={picked ? e.title : tr(`Open ${e.title}`, `Abrir ${e.title}`)}
              role={picked ? "checkbox" : undefined} aria-checked={picked ? picked.includes(e.video) : undefined}>
              <Cover entry={e} version={Date.parse(e.saved)} />
              {e.published && <PublishBadge entry={e} />}
              {picked && <span className="check" aria-hidden><Check size={13} strokeWidth={3.5} /></span>}
            </button>
            {!picked && <button type="button" className="play" aria-label={tr(`Watch ${e.title}`, `Assistir ${e.title}`)} onClick={(x) => play(e, x.currentTarget.parentElement!.querySelector(".poster")!)}><Play size={16} fill="currentColor" /></button>}
            <h2 title={e.title}>{e.title}</h2>
            <p>{date(e)}</p>
          </article>
        ))}
      </div>
      {picked && !!shown.length && (
        <footer className="generate">
          <div>
            <strong role="status">{count ? many : shorts ? tr("Select the Shorts", "Marque os Shorts") : tr("Select the videos", "Marque os vídeos")}</strong>
            <small>{tr("The separate clips stay in the folder", "Os clipes separados continuam na pasta")}</small>
          </div>
          <Button look="danger" icon={<Trash2 size={15} />} disabled={!count} onClick={() => setDeleting(true)}>{tr("Delete", "Excluir")}</Button>
        </footer>
      )}
      <Confirm open={deleting} close={() => setDeleting(false)} title={tr(`Delete ${many}?`, `Excluir ${many}?`)}
        text={tr(`${count === 1 ? "It goes" : "They go"} to the Windows Recycle Bin, with the title and description.`, `${count === 1 ? "Ele vai" : "Eles vão"} para a Lixeira do Windows, com o título e a descrição.`)} action={tr("Delete", "Excluir")} cancel={tr("Cancel", "Cancelar")} run={erase} />
    </div>
  );
}

/** Where to post, with the mark of each site and how to give it the video. */
const SITES: [Site, string, string, string][] = [
  ["youtube", "YouTube", "M23.5 6.2a3 3 0 0 0-2.1-2.1C19.5 3.6 12 3.6 12 3.6s-7.5 0-9.4.5A3 3 0 0 0 .5 6.2 31 31 0 0 0 0 12a31 31 0 0 0 .5 5.8 3 3 0 0 0 2.1 2.1c1.9.5 9.4.5 9.4.5s7.5 0 9.4-.5a3 3 0 0 0 2.1-2.1A31 31 0 0 0 24 12a31 31 0 0 0-.5-5.8zM9.6 15.6V8.4l6.2 3.6z",
    tr("Drag the video to the page, or click Select files and paste its address (Ctrl+V).", "Arraste o vídeo para a página, ou clique em Selecionar arquivos e cole o endereço dele (Ctrl+V).")],
  ["instagram", "Instagram", "M7 0h10a7 7 0 0 1 7 7v10a7 7 0 0 1-7 7H7a7 7 0 0 1-7-7V7a7 7 0 0 1 7-7zm0 2.2A4.8 4.8 0 0 0 2.2 7v10A4.8 4.8 0 0 0 7 21.8h10a4.8 4.8 0 0 0 4.8-4.8V7A4.8 4.8 0 0 0 17 2.2zM12 5.8a6.2 6.2 0 1 1 0 12.4 6.2 6.2 0 0 1 0-12.4zm0 2.2a4 4 0 1 0 0 8 4 4 0 0 0 0-8zm6.4-3.9a1.45 1.45 0 1 1 0 2.9 1.45 1.45 0 0 1 0-2.9z",
    tr("On Instagram, click Create. Then drag the video, or click Select from computer and paste its address (Ctrl+V).", "No Instagram, clique em Criar. Depois arraste o vídeo, ou clique em Selecionar do computador e cole o endereço dele (Ctrl+V).")],
  ["tiktok", "TikTok", "M12.525.02c1.31-.02 2.61-.01 3.91-.02.08 1.53.63 3.09 1.75 4.17 1.12 1.11 2.7 1.62 4.24 1.79v4.03c-1.44-.05-2.89-.35-4.2-.97-.57-.26-1.1-.59-1.62-.93-.01 2.92.01 5.84-.02 8.75-.08 1.4-.54 2.79-1.35 3.94-1.31 1.92-3.58 3.17-5.91 3.21-1.43.08-2.86-.31-4.08-1.03-2.02-1.19-3.44-3.37-3.65-5.71-.02-.5-.03-1-.01-1.49.18-1.9 1.12-3.72 2.58-4.96 1.66-1.44 3.98-2.13 6.15-1.72.02 1.48-.04 2.96-.04 4.44-.99-.32-2.15-.23-3.02.37-.63.41-1.11 1.04-1.36 1.75-.21.51-.15 1.07-.14 1.61.24 1.64 1.82 3.02 3.5 2.87 1.12-.01 2.19-.66 2.77-1.61.19-.33.4-.67.41-1.06.1-1.79.06-3.57.07-5.36.01-4.03-.01-8.05.02-12.07z",
    tr("Drag the video to the page, or click Select video and paste its address (Ctrl+V).", "Arraste o vídeo para a página, ou clique em Selecionar vídeo e cole o endereço dele (Ctrl+V).")],
];

type Props = { entry: Entry; settings: Settings; changeSettings: (s: Partial<Settings>) => void; refresh: () => void; back: () => void; play: PlayFn; busy: boolean; makeShorts: (video: string, rounds: number[][]) => void;
  upload: Sent | null; publishing: boolean; setPublishing: (on: boolean) => void };

/** Changes the font of what is selected in the title, or of all of it. The selection stays, to try the next one. */
function TitleFonts({ input, title, set }: { input: React.RefObject<HTMLInputElement | null>; title: string; set: (t: string) => void }) {
  const [[from, to], setRange] = useState<[number, number]>([0, 0]);
  const notify = useNotify();
  const range = useRef<[number, number]>([0, 0]);
  const open = () => {
    const { selectionStart: a, selectionEnd: b } = input.current!;
    range.current = a === b ? [0, title.length] : [a!, b!];
    setRange(range.current);
  };
  const part = title.slice(from, to);
  const pick = (font: string) => {
    const text = styled(part, font), next = title.slice(0, from) + text + title.slice(to);
    if (next.length > 100) return notify({ text: tr("It does not fit: a YouTube title has up to 100 characters, and each of these letters counts as 2. Select a shorter part.", "Não cabe: o título do YouTube vai até 100 caracteres, e cada letra destas conta como 2. Selecione um trecho menor."), kind: "error" });
    range.current = [from, from + text.length];
    set(next);
  };
  return (
    <DropdownMenu.Root onOpenChange={(v) => v && open()}>
      <DropdownMenu.Trigger asChild><Button look="plain" icon={<Type size={14} />} title={tr("Changes the font of the selected part of the title", "Muda a fonte do trecho selecionado no título")}>{tr("Font", "Fonte")}<ChevronDown size={14} /></Button></DropdownMenu.Trigger>
      <DropdownMenu.Portal>
        <DropdownMenu.Content className="menu" align="end" sideOffset={6} onCloseAutoFocus={(x) => {
          x.preventDefault();
          input.current?.focus();
          input.current?.setSelectionRange(range.current[0], range.current[1]);
        }}>
          {Object.keys(FONTS).map((font) => (
            <DropdownMenu.Item key={font} className="item font" onSelect={() => pick(font)} textValue={font}>
              <span className="ellipsis">{styled(part, font)}</span><small>{fontName(font)}</small>
            </DropdownMenu.Item>
          ))}
        </DropdownMenu.Content>
      </DropdownMenu.Portal>
    </DropdownMenu.Root>
  );
}

export function VideoPage({ entry, settings, changeSettings, refresh, back, play, busy, makeShorts, upload, publishing, setPublishing }: Props) {
  const [e, setE] = useState(entry);
  const scheduled = useScheduled(e.publish_at);
  const [tags, setTags] = useState(entry.tags.join(", "));
  const [texts, setTexts] = useState<Texts | null>(null);
  const [source, setSource] = useState<ThumbSource | null>(null);
  const [files, setFiles] = useState<string[]>([]);
  const [round, setRound] = useState("0");
  const key = headlineKey(entry.video);
  const [headline, setHeadline] = useState(() => localStorage.getItem(key) ?? "");
  const [custom, setCustom] = useState(() => headline && !headlines.includes(headline) ? headline : "");
  const [writing, setWriting] = useState(!!custom);
  const [palette, setPalette] = useState(settings.thumb_palette);
  const [version, setVersion] = useState(0); // bumped when thumbnails are redrawn under the same names
  const [deleting, setDeleting] = useState(false);
  const [drawing, setDrawing] = useState(false);
  const [rounds, setRounds] = useState<{ list: Choice[] | null; problem?: string } | null>(null); // to choose for the Shorts
  const [picked, setPicked] = useState(styleOf(entry.thumbnail));
  const short = isShort(entry.video);
  const notify = useNotify(), attempt = useTry();
  const latest = useRef(e);
  const titleInput = useRef<HTMLInputElement>(null);
  const dirty = useRef(false);
  latest.current = e;

  useEffect(() => {
    let live = true;
    api.texts(entry.video).then((t) => live && setTexts(t), () => {});
    api.thumbSource(entry.video, 0).then((s) => { if (live) { setSource(s); setFiles(s.existing); } }, () => {});
    return () => { live = false; };
  }, [entry.video]);

  const save = () => {
    if (!dirty.current || !latest.current.title.trim()) return;
    dirty.current = false;
    api.saveVideo(latest.current).then(refresh, (x) => notify({ text: String(x), kind: "error" }));
  };
  const edit = (p: Partial<Entry>) => {
    dirty.current = true;
    setE((old) => ({ ...old, ...p }));
  };
  // Saved by itself shortly after the last change, and when leaving.
  useEffect(() => {
    const t = setTimeout(save, 500);
    return () => clearTimeout(t);
  }, [e]);
  useEffect(() => save, []);

  const places = source?.places ?? [], shown = chosenPlaces(entry.video, places);
  // Two or three maps: a fourth takes the place of the first, and one of the last two cannot leave.
  const toggle = (i: number) => {
    const next = shown.includes(i) ? shown.filter((x) => x !== i) : [...shown.slice(shown.length > 2 ? 1 : 0), i];
    if (next.length < 2) return;
    choosePlaces(entry.video, next.sort((a, b) => a - b));
    redraw(round, palette);
  };
  const useThumb = (path: string) => {
    setPicked(styleOf(path));
    dirty.current = false;
    attempt(async () => {
      const saved = await api.saveVideo({ ...latest.current, thumbnail: path });
      setE(saved);
      setVersion((v) => v + 1);
      refresh();
    });
  };
  const redraw = (nextRound: string, nextPalette: string, text = headline) => attempt(async () => {
    setRound(nextRound);
    setPalette(nextPalette);
    setDrawing(true);
    try {
      const s = nextRound === round && source ? source : await api.thumbSource(entry.video, Number(nextRound));
      setSource(s);
      const made = await makeThumbs(entry.video, s, nextPalette, text);
      localStorage.setItem(key, text);
      setHeadline(text);
      setFiles(made);
      setVersion((v) => v + 1);
      const same = made.find((f) => styleOf(f) === picked) ?? (latest.current.thumbnail ? undefined : made[0]);
      if (same) useThumb(same); // the chosen one follows the new colors
      else {
        refresh();
      }
    } finally {
      setDrawing(false);
    }
  });
  // None yet, or only those of an older version.
  useEffect(() => { if (source?.frames.frame && !(files.length && files.every((f) => styleOf(f) in STYLES))) redraw("0", palette); }, [source]);
  const chooseShorts = () => {
    setRounds({ list: null });
    api.shortRounds(entry.video).then((list) => setRounds((r) => r && { list }), (x) => setRounds((r) => r && { list: null, problem: String(x) }));
  };
  const post = (site: Site, how: string) => attempt(async () => {
    await navigator.clipboard.writeText(entry.video);
    await api.openUpload(site);
    notify(how);
  });
  // Without the keys of the person (Settings), the site, as in the others.
  const publish = () => attempt(async () => {
    if ((await api.youtube()).ready) setPublishing(true);
    else post("youtube", `${SITES[0][3]} ${tr("To publish from the app, put your Google keys in Settings.", "Para publicar pelo app, coloque suas chaves do Google em Ajustes.")}`);
  });
  useEffect(() => {
    if (entry.youtube_id) setE((old) => ({ ...old, youtube_id: entry.youtube_id, publish_at: entry.publish_at }));
  }, [entry.youtube_id, entry.publish_at]);
  useEffect(() => { if (upload?.id && upload.video === entry.video) setE((old) => ({ ...old, published: true, youtube_id: upload.id, publish_at: upload.publish_at })); }, [upload?.id]);
  const editTags = (text: string) => { setTags(text); edit({ tags: text.split(",").map((t) => t.trim()).filter(Boolean) }); };
  const ownImage = () => attempt(async () => {
    const p = await pickFile({ filters: [{ name: tr("Image", "Imagem"), extensions: ["jpg", "jpeg", "png"] }] });
    if (typeof p === "string") useThumb(p);
  });
  const remove = () => attempt(async () => {
    dirty.current = false;
    await api.setHidden(entry.video, true);
    refresh();
    back();
    notify({ text: tr("Video removed from the list. The file stays in its folder.", "Vídeo fora da lista. O arquivo continua na pasta."), undo: () => attempt(() => api.setHidden(entry.video, false).then(refresh)) });
  });

  const erase = () => attempt(async () => {
    dirty.current = false;
    await api.deleteVideo(entry.video);
    refresh();
    back();
    notify(tr("The video went to the Recycle Bin.", "O vídeo foi para a Lixeira."));
  });

  return (
    <div className="page video-page">
      <header className="page-head">
        <button type="button" className="back" onClick={back}><ChevronLeft size={18} />{tr("Videos", "Vídeos")}</button>
        <div className="actions">
          <Button look="plain" icon={<EyeOff size={15} />} onClick={remove}>{tr("Remove from the list", "Tirar da lista")}</Button>
          <Button look="danger" icon={<Trash2 size={15} />} onClick={() => setDeleting(true)}>{tr("Delete", "Excluir")}</Button>
          {isHighlights(entry.video) && (
            <Button icon={<Smartphone size={15} />} disabled={busy} title={busy ? tr("Wait for the current recording to finish", "Espere a gravação atual terminar") : tr("With the clips this video already recorded", "Com os clipes que este vídeo já gravou")} onClick={chooseShorts}>{tr("Make Shorts", "Gerar Shorts")}</Button>
          )}
          <Button icon={<FolderOpen size={15} />} onClick={() => attempt(() => api.reveal(entry.video))}>{tr("Show in folder", "Mostrar na pasta")}</Button>
          <DropdownMenu.Root>
            <DropdownMenu.Trigger asChild><Button look="primary" icon={<Upload size={15} />}>{tr("Post", "Postar")}<ChevronDown size={14} /></Button></DropdownMenu.Trigger>
            <DropdownMenu.Portal>
              <DropdownMenu.Content className="menu" align="end" sideOffset={6}>
                {SITES.map(([site, name, mark, how]) => (
                  <DropdownMenu.Item key={site} className="item site-item" onSelect={() => (site === "youtube" ? publish() : post(site, how))}><svg viewBox="0 0 24 24" width={16} height={16} fill="currentColor" aria-hidden><path d={mark} fillRule="evenodd" /></svg>{name}</DropdownMenu.Item>
                ))}
              </DropdownMenu.Content>
            </DropdownMenu.Portal>
          </DropdownMenu.Root>
        </div>
      </header>

      <div className="video-columns">
        <section>
          <button type="button" className={`hero ${short ? "tall" : ""}`} onClick={(x) => play(e, x.currentTarget)} aria-label={tr("Watch the video", "Assistir ao vídeo")}>
            <Cover entry={e} version={version} />
            <span className="hero-play"><Play size={26} fill="currentColor" /></span>
          </button>
          <div className="list-head">
            <h2>Thumbnail</h2>
            <Button look="plain" icon={<ImageIcon size={15} />} onClick={ownImage}>{tr("Use another image…", "Usar outra imagem…")}</Button>
          </div>
          <div className={`strip ${short ? "tall" : ""} ${drawing ? "drawing" : ""}`} role="radiogroup" aria-label={tr("Thumbnail style", "Estilo da capa")} aria-busy={drawing}>
            {files.map((f) => {
              const style = styleOf(f);
              return (
                <button key={f} type="button" role="radio" aria-checked={style === picked} onClick={() => useThumb(f)}>
                  <Picture path={f} version={version} /><span>{STYLES[style] ?? tr("Previous", "Anterior")}</span>
                </button>
              );
            })}
          </div>
        </section>

        <section className="fields">
          <div className="field">
            <div className="field-head"><label htmlFor="title">{tr("Title", "Título")}</label>
              <TitleFonts input={titleInput} title={e.title} set={(title) => edit({ title })} />
              {texts && (
                <DropdownMenu.Root>
                  <DropdownMenu.Trigger asChild><Button look="plain">{tr("Variations", "Variações")}<ChevronDown size={14} /></Button></DropdownMenu.Trigger>
                  <DropdownMenu.Portal>
                    <DropdownMenu.Content className="menu" align="end" sideOffset={6}>
                      {texts.titles.map((t) => <DropdownMenu.Item key={t} className="item" onSelect={() => edit({ title: t })}>{t}</DropdownMenu.Item>)}
                    </DropdownMenu.Content>
                  </DropdownMenu.Portal>
                </DropdownMenu.Root>
              )}
              <CopyButton text={e.title} label={tr("title", "título")} />
            </div>
            <input id="title" ref={titleInput} value={e.title} maxLength={100} aria-invalid={!e.title.trim()} onChange={(x) => edit({ title: x.target.value })} />
            {!e.title.trim() && <small role="alert">{tr("Write a title to save.", "Escreva um título para salvar.")}</small>}
          </div>
          <div className="field">
            <div className="field-head"><label htmlFor="desc">{tr("Description", "Descrição")}</label><CopyButton text={e.description} label={tr("description", "descrição")} /></div>
            <textarea id="desc" rows={5} value={e.description} onChange={(x) => edit({ description: x.target.value })} />
          </div>
          <div className="field">
            <div className="field-head"><label htmlFor="tags">Tags</label><CopyButton text={tags} label="tags" /></div>
            <input id="tags" value={tags} onChange={(x) => editTags(x.target.value)} />
          </div>
          <div className="rows">
            {scheduled && e.youtube_id ? <div className="row">
              <div className="row-text"><span>{tr(`Goes live ${scheduled}`, `Agendado para ${scheduled}`)}</span>
                <small>{tr("Change or cancel in YouTube Studio", "Altere ou cancele no YouTube Studio")}</small>
              </div>
              <Button icon={<ExternalLink size={15} />} onClick={() => attempt(() => api.editSchedule(e.youtube_id!))}>YouTube Studio</Button>
            </div> : <div className="row">
              <div className="row-text"><span>{tr("I already published it", "Já publiquei")}</span></div>
              {e.youtube_id && <Button icon={<ExternalLink size={15} />} onClick={() => attempt(() => api.visit(e.youtube_id!))}>{tr("Watch on YouTube", "Ver no YouTube")}</Button>}
              <Switch label={tr("I already published it", "Já publiquei")} on={e.published} set={(on) => {
                setE({ ...e, published: on });
                attempt(async () => {
                  await api.setPublished(entry.video, on);
                  refresh();
                  if (on && !e.youtube_id) await syncUploads(refresh, notify);
                });
              }} />
            </div>}
          </div>
          {source?.frames.frame && (
            <div className="thumb-settings">
              <h2>{tr("Thumbnail settings", "Ajustes da capa")}</h2>
              <fieldset className="thumb-tools" disabled={drawing}>
                <Select label={tr("Thumbnail text", "Texto da capa")} value={writing ? "custom" : headline || "auto"}
                  options={[["auto", tr("Automatic text", "Texto automático")], ...headlines.map((s): [string, string] => [s, s]), ["custom", tr("Custom text", "Texto personalizado")]]}
                  set={(v) => {
                    setWriting(v === "custom");
                    if (v !== "custom") redraw(round, palette, v === "auto" ? "" : v);
                  }} />
                {writing && <>
                  <input autoFocus maxLength={48} aria-label={tr("Custom text", "Texto personalizado")} placeholder={tr("Your headline", "Seu texto")}
                    value={custom} onChange={e => setCustom(e.target.value)}
                    onKeyDown={e => { if (e.key === "Enter" && custom.trim() && !e.nativeEvent.isComposing) redraw(round, palette, custom.trim()); }} />
                  <Button disabled={!custom.trim() || custom.trim() === headline} onClick={() => redraw(round, palette, custom.trim())}>{tr("Apply", "Aplicar")}</Button>
                </>}
              </fieldset>
              <div className="thumb-tools">
                <div className="swatches" role="radiogroup" aria-label={tr("Thumbnail colors", "Cores da capa")}>
                  {Object.entries(PALETTES).map(([key, p]) => (
                    <button key={key} type="button" role="radio" aria-checked={key === palette} aria-label={p.label} title={p.label} disabled={drawing}
                      style={{ background: `linear-gradient(160deg, ${p.light}, ${p.dark})` }}
                      onClick={() => { changeSettings({ thumb_palette: key }); redraw(round, key); }} />
                  ))}
                </div>
                {places.length > 2 && (
                  <div className="thumb-matches">
                    <small>{tr("Choose 2 or 3 matches for multi-map thumbnails", "Escolha 2 ou 3 partidas para as capas com vários mapas")}</small>
                    {[...new Set(places.map(p => p.map))].map(map => (
                      <div key={map} role="group" aria-label={map}>
                        <span>{map}</span>
                        {places.map((p, i) => {
                          if (p.map !== map) return null;
                          const label = tr(`Match ${i + 1}`, `Partida ${i + 1}`);
                          return <button key={i} type="button" title={label} aria-label={label} aria-pressed={shown.includes(i)}
                            disabled={drawing || (shown.length < 3 && shown.includes(i))} onClick={() => toggle(i)}>
                            <Picture path={p.scene[0]} />{i + 1}
                          </button>;
                        })}
                      </div>
                    ))}
                  </div>
                )}
                {source.rounds.length > 0 && (
                  <Select label={tr("Thumbnail background", "Fundo da capa")} value={round} set={(r) => redraw(r, palette)}
                    options={[["0", tr("Background: best round", "Fundo: melhor round")], ...source.rounds.map(([r, name]): [string, string] => [`${r}`, tr(`Background: ${name}`, `Fundo: ${name}`)])]} />
                )}
              </div>
            </div>
          )}
        </section>
      </div>
      {publishing && <Publish entry={e} version={version} tags={tags} edit={edit} editTags={editTags} settings={settings} change={changeSettings} upload={upload} site={() => post("youtube", SITES[0][3])} close={() => setPublishing(false)} />}
      {rounds && <ShortsPicker rounds={rounds.list} problem={rounds.problem} action={tr("Make Shorts", "Gerar Shorts")} done={(groups) => makeShorts(entry.video, groups)} close={() => setRounds(null)} />}
      <Confirm open={deleting} close={() => setDeleting(false)} title={short ? tr("Delete this Short?", "Excluir este Short?") : tr("Delete this video?", "Excluir este vídeo?")}
        text={tr("It goes to the Windows Recycle Bin, with the title and description. The separate clips stay in the folder.", "Ele vai para a Lixeira do Windows, com o título e a descrição. Os clipes separados continuam na pasta.")} action={tr("Delete", "Excluir")} cancel={tr("Cancel", "Cancelar")} run={erase} />
    </div>
  );
}

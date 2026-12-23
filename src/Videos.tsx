import { open as pickFile } from "@tauri-apps/plugin-dialog";
import { Check, ChevronDown, ChevronLeft, EyeOff, FolderOpen, Image as ImageIcon, Play, Smartphone, Trash2, Type, Upload } from "lucide-react";
import { DropdownMenu } from "radix-ui";
import { useEffect, useRef, useState } from "react";
import { api, baseName, type Choice, type Entry, isHighlights, isShort, parentName, type Settings, type ThumbSource, type Texts, when } from "./api";
import { FONTS, fontName, styled } from "./fonts";
import { Cover, type PlayFn } from "./Player";
import { choosePlaces, chosenPlaces, makeThumbs, PALETTES, styleOf, STYLES } from "./thumbs";
import { VideoSettings } from "./SettingsPage";
import { ShortsPicker } from "./Shorts";
import { Button, Confirm, CopyButton, Options, Picture, Segmented, Select, Switch, useNotify, useTry } from "./ui";
import { tr } from "./i18n";

const date = (e: Entry) => when(new Date(e.saved.replace(" ", "T")).getTime());

let lastTab: "videos" | "shorts" = "videos"; // kept when the user looks at another page
export const showShorts = () => { lastTab = "shorts"; };

export function Videos({ settings, change, entries, refresh, choose, play }: { settings: Settings; change: (s: Partial<Settings>) => void; entries: Entry[] | null; refresh: () => Promise<unknown>; choose: (e: Entry) => void; play: PlayFn }) {
  const [tab, setTab] = useState(lastTab);
  const [picked, setPicked] = useState<string[] | null>(null); // null: not choosing
  const [deleting, setDeleting] = useState(false);
  const notify = useNotify(), attempt = useTry();
  lastTab = tab;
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
        <div className="empty"><h2>{tr("No videos yet", "Nenhum vídeo ainda")}</h2><p>{tr("The videos you make show up here, with the title, description and thumbnail ready for YouTube.", "Os vídeos que você gerar aparecem aqui, com título, descrição e thumbnail prontos para o YouTube.")}</p></div>
      )}
      <div className="grid">
        {shown.map((e) => (
          <article key={e.video} className="card">
            <button type="button" className="poster" onClick={() => (picked ? mark(e.video) : choose(e))} aria-label={picked ? e.title : tr(`Open ${e.title}`, `Abrir ${e.title}`)}
              role={picked ? "checkbox" : undefined} aria-checked={picked ? picked.includes(e.video) : undefined}>
              <Cover entry={e} version={Date.parse(e.saved)} />
              {e.published && <span className="chip"><Check size={12} strokeWidth={3} />{tr("Published", "Publicado")}</span>}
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

type Props = { entry: Entry; settings: Settings; changeSettings: (s: Partial<Settings>) => void; refresh: () => void; back: () => void; play: PlayFn; busy: boolean; makeShorts: (video: string, rounds: number[][]) => void };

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

export function VideoPage({ entry, settings, changeSettings, refresh, back, play, busy, makeShorts }: Props) {
  const [e, setE] = useState(entry);
  const [tags, setTags] = useState(entry.tags.join(", "));
  const [texts, setTexts] = useState<Texts | null>(null);
  const [source, setSource] = useState<ThumbSource | null>(null);
  const [files, setFiles] = useState<string[]>([]);
  const [round, setRound] = useState("0");
  const [palette, setPalette] = useState(settings.thumb_palette);
  const [version, setVersion] = useState(0); // bumped when thumbnails are redrawn under the same names
  const [deleting, setDeleting] = useState(false);
  const [drawing, setDrawing] = useState(false);
  const [rounds, setRounds] = useState<{ list: Choice[] | null; problem?: string } | null>(null); // to choose for the Shorts
  const [picked, setPicked] = useState(styleOf(entry.thumbnail));
  const short = isShort(entry.video); // YouTube takes no thumbnail for a Short
  const notify = useNotify(), attempt = useTry();
  const latest = useRef(e);
  const titleInput = useRef<HTMLInputElement>(null);
  const dirty = useRef(false);
  latest.current = e;

  useEffect(() => {
    let live = true;
    api.texts(entry.video).then((t) => live && setTexts(t), () => {});
    if (!short) api.thumbSource(entry.video, 0).then((s) => { if (live) { setSource(s); setFiles(s.existing); } }, () => {});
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
  const redraw = (nextRound: string, nextPalette: string) => attempt(async () => {
    setRound(nextRound);
    setPalette(nextPalette);
    setDrawing(true);
    try {
      const s = nextRound === round && source ? source : await api.thumbSource(entry.video, Number(nextRound));
      setSource(s);
      const made = await makeThumbs(entry.video, s, nextPalette);
      setFiles(made);
      setVersion((v) => v + 1);
      const same = made.find((f) => styleOf(f) === picked) ?? (latest.current.thumbnail ? undefined : made[0]);
      if (same) useThumb(same); // the chosen one follows the new colors
      else {
        if (s.existing.includes(latest.current.thumbnail)) { // replaced with the others: the list moves on to the first one
          setPicked(styleOf(made[0]));
          setE((old) => ({ ...old, thumbnail: made[0] }));
        }
        refresh();
      }
    } finally {
      setDrawing(false);
    }
  });
  // None yet, or only those of an older version.
  useEffect(() => { if (source?.frames.frame && !files.every((f) => styleOf(f) in STYLES)) redraw("0", palette); }, [source]);
  const chooseShorts = () => {
    setRounds({ list: null });
    api.shortRounds(entry.video).then((list) => setRounds((r) => r && { list }), (x) => setRounds((r) => r && { list: null, problem: String(x) }));
  };
  const post = () => attempt(async () => {
    await navigator.clipboard.writeText(entry.video);
    await api.openYoutube();
    notify(tr("On YouTube, click Select files and paste (Ctrl+V): the address of the video is already copied.", "No YouTube, clique em Selecionar arquivos e cole (Ctrl+V): o endereço do vídeo já está copiado."));
  });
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
          <Button look="primary" icon={<Upload size={15} />} onClick={post}>{tr("Post to YouTube", "Postar no YouTube")}</Button>
        </div>
      </header>

      <div className="video-columns">
        <section>
          <button type="button" className="hero" onClick={(x) => play(e, x.currentTarget)} aria-label={tr("Watch the video", "Assistir ao vídeo")}>
            <Cover entry={e} version={version} />
            <span className="hero-play"><Play size={26} fill="currentColor" /></span>
          </button>
          {short ? <p className="note">{tr("For a Short, YouTube uses a frame of the video itself as the cover.", "No Short, o YouTube usa um quadro do próprio vídeo como capa.")}</p> : <>
          <div className="list-head">
            <h2>Thumbnail</h2>
            <Button look="plain" icon={<ImageIcon size={15} />} onClick={ownImage}>{tr("Use another image…", "Usar outra imagem…")}</Button>
          </div>
          <div className={`strip ${drawing ? "drawing" : ""}`} role="radiogroup" aria-label={tr("Thumbnail style", "Estilo da thumbnail")} aria-busy={drawing}>
            {files.map((f) => {
              const style = styleOf(f);
              return (
                <button key={f} type="button" role="radio" aria-checked={style === picked} onClick={() => useThumb(f)}>
                  <Picture path={f} version={version} /><span>{STYLES[style] ?? tr("Previous", "Anterior")}</span>
                </button>
              );
            })}
          </div>
          {source?.frames.frame && (
            <div className="thumb-tools">
              <div className="swatches" role="radiogroup" aria-label={tr("Thumbnail colors", "Cores da thumbnail")}>
                {Object.entries(PALETTES).map(([key, p]) => (
                  <button key={key} type="button" role="radio" aria-checked={key === palette} aria-label={p.label} title={p.label} disabled={drawing}
                    style={{ background: `linear-gradient(160deg, ${p.light}, ${p.dark})` }}
                    onClick={() => { changeSettings({ thumb_palette: key }); redraw(round, key); }} />
                ))}
              </div>
              {places.length > 2 && (
                <div className="toggles" role="group" aria-label={tr("Maps on the thumbnail (2 or 3)", "Mapas na thumbnail (2 ou 3)")} title={tr("Choose 2 or 3 maps", "Escolha 2 ou 3 mapas")}>
                  {places.map((x, i) => <button key={i} type="button" aria-pressed={shown.includes(i)} disabled={drawing || (shown.length < 3 && shown.includes(i))} onClick={() => toggle(i)}>{x.map}</button>)}
                </div>
              )}
              {source.rounds.length > 0 && (
                <Select label={tr("Thumbnail background", "Fundo da thumbnail")} value={round} set={(r) => redraw(r, palette)}
                  options={[["0", tr("Background: best round", "Fundo: melhor round")], ...source.rounds.map(([r, name]): [string, string] => [`${r}`, tr(`Background: ${name}`, `Fundo: ${name}`)])]} />
              )}
              <Button look="plain" onClick={() => attempt(() => api.reveal(e.thumbnail))} disabled={!e.thumbnail}>{tr("Show file", "Mostrar arquivo")}</Button>
            </div>
          )}
          </>}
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
            <input id="tags" value={tags} onChange={(x) => { setTags(x.target.value); edit({ tags: x.target.value.split(",").map((t) => t.trim()).filter(Boolean) }); }} />
          </div>
          <div className="rows">
            <div className="row">
              <div className="row-text"><span>{tr("I already published it on YouTube", "Já publiquei no YouTube")}</span></div>
              <Switch label={tr("I already published it on YouTube", "Já publiquei no YouTube")} on={e.published} set={(on) => {
                setE({ ...e, published: on });
                attempt(() => api.setPublished(entry.video, on).then(refresh));
              }} />
            </div>
          </div>
          <p className="file-name">{parentName(entry.video)} · {baseName(entry.video)}</p>
        </section>
      </div>
      {rounds && <ShortsPicker rounds={rounds.list} problem={rounds.problem} action={tr("Make Shorts", "Gerar Shorts")} done={(groups) => makeShorts(entry.video, groups)} close={() => setRounds(null)} />}
      <Confirm open={deleting} close={() => setDeleting(false)} title={short ? tr("Delete this Short?", "Excluir este Short?") : tr("Delete this video?", "Excluir este vídeo?")}
        text={tr("It goes to the Windows Recycle Bin, with the title and description. The separate clips stay in the folder.", "Ele vai para a Lixeira do Windows, com o título e a descrição. Os clipes separados continuam na pasta.")} action={tr("Delete", "Excluir")} cancel={tr("Cancel", "Cancelar")} run={erase} />
    </div>
  );
}

import { Check, ChevronLeft, Clapperboard, Star } from "lucide-react";
import { Fragment, useEffect, useMemo, useState } from "react";
import { api, type Demo, mmss, type Players, type Preview, type Settings, type Summary, when } from "./api";
import { MapTile } from "./Matches";
import { Songs } from "./Songs";
import { Button, Group, PathRow, Row, Segmented, Select, Stepper, SwitchRow, useNotify } from "./ui";
import { tr } from "./i18n";

type Props = {
  demos: Demo[]; summary?: Summary; settings: Settings; change: (s: Partial<Settings>) => void; busy: boolean;
  start: (skip: number[], options: Settings) => void; back: () => void;
};

const ORDER: Record<Settings["order"], string> = {
  auto: tr("The best round opens, and the music places the others", "O melhor round abre, e a música decide o lugar dos outros"), match: tr("In the order they happened", "Na ordem em que aconteceram"), best_last: tr("From the simplest to the best", "Do mais simples ao melhor"),
};

/** One match, or the best plays of several in one video. */
export function Match({ demos, summary, settings: saved, change, busy, start, back }: Props) {
  const demo = demos[0], several = demos.length > 1, paths = demos.map((d) => d.path);
  const settings = useMemo(() => (several ? { ...saved, mode: "kills" as const } : saved), [several, saved]);
  const [players, setPlayers] = useState<Players | null>(null);
  const [player, setPlayer] = useState("");
  const [songs, setSongs] = useState(false);
  const [ready, setReady] = useState(0); // counts finished analyses
  const [skip, setSkip] = useState<Set<number>>(new Set()); // ticks of the kills left out
  const [view, setView] = useState<Preview | null>(null);
  const [problem, setProblem] = useState("");
  const notify = useNotify();

  useEffect(() => {
    let live = true;
    api.players(paths).then((p) => {
      if (!live) return;
      setPlayers(p);
      setPlayer(p.me ?? p.players[0]?.[0] ?? "");
      if (!p.me) notify(tr(`Your account did not play ${several ? "all of these matches" : "this match"}. Choose the player at the top.`, `Sua conta não jogou ${several ? "todas essas partidas" : "esta partida"}. Escolha o jogador no topo.`));
    }, (e) => live && setProblem(String(e)));
    return () => { live = false; };
  }, [paths.join("|")]);

  useEffect(() => {
    if (!player) return;
    let live = true;
    setView(null);
    setProblem("");
    setSkip(new Set());
    api.analyze(paths, player).then(() => live && setReady((n) => n + 1), (e) => live && setProblem(String(e)));
    return () => { live = false; };
  }, [player]);

  useEffect(() => {
    if (!ready) return;
    let live = true;
    api.preview(settings, [...skip]).then((v) => live && setView(v), (e) => live && setProblem(String(e)));
    return () => { live = false; };
  }, [ready, settings, skip]);

  const whole = settings.mode === "match";
  const toggle = (ticks: number[], on: boolean) => {
    const next = new Set(skip);
    for (const t of ticks) on ? next.delete(t) : next.add(t);
    setSkip(next);
  };
  const choosePlayer = (id: string) => {
    setPlayer(id);
    change({ steamid: id === players?.own ? "" : id });
  };
  const all = view?.moments.flatMap((m) => m.kills.map((k) => k.tick)) ?? [];
  const none = all.length > 0 && all.every((t) => skip.has(t));
  const count = view?.count ?? 0;

  return (
    <div className="page match-page">
      <header className="page-head">
        <button type="button" className="back" onClick={back}><ChevronLeft size={18} />{tr("Matches", "Partidas")}</button>
        <div className="title-line">
          <MapTile map={(several ? demo.info?.map : view?.map) ?? summary?.map ?? demo.info?.map ?? ""} />
          <div>
            <h1>{several ? tr(`Compilation of ${demos.length} matches`, `Compilado de ${demos.length} partidas`) : view?.map ?? summary?.map ?? demo.info?.map ?? tr("Match", "Partida")}</h1>
            <p>{several ? [...new Set(demos.map((d) => d.info?.map).filter(Boolean))].join(", ") : when(demo.date)}{several ? "" : demo.info ? ` · ${demo.info.score.join(" : ")}` : summary?.score && ` · ${summary.score.replace(" x ", " : ")}`}{view?.stats && ` · ${view.stats.toLowerCase().replaceAll("  ·  ", " · ").replace("hs", "HS").replace(/× (\w+)/g, (_, t) => `× ${t.toUpperCase()}`)}`}</p>
          </div>
          {players && <Select label={tr("Player", "Jogador")} value={player} set={choosePlayer} options={players.players} />}
        </div>
      </header>

      <div className="columns">
        <section className="moments" aria-label={tr("Rounds of the video", "Rounds do vídeo")}>
          {problem && <div className="empty"><h2>{several ? tr("Could not join the matches", "Não consegui juntar as partidas") : tr("Could not analyze the match", "Não consegui analisar a partida")}</h2><p>{problem}</p></div>}
          {!problem && !view && <div className="list" aria-busy>{Array.from({ length: 7 }, (_, i) => <div key={i} className="moment skeleton" />)}</div>}
          {view && !view.moments.length && (
            <div className="empty"><h2>{tr("No rounds with these options", "Nenhum round com essas opções")}</h2><p>{tr("Turn off \"Impact rounds only\" or choose another player.", "Desligue \"Só rounds de impacto\" ou escolha outro jogador.")}</p></div>
          )}
          {!!view?.moments.length && <>
            <div className="list-head">
              <h2>Rounds</h2>
              {!whole && <Button look="plain" onClick={() => toggle(all, none)}>{none ? tr("Select all", "Marcar todos") : tr("Unselect all", "Desmarcar todos")}</Button>}
            </div>
            <div className="list">
              {view.moments.map((m, n) => {
                const ticks = m.kills.map((k) => k.tick), on = whole || !ticks.every((t) => skip.has(t));
                const d = demos[m.match];
                return (
                  <Fragment key={`${m.match} ${m.round}`}>
                  {several && m.match !== view.moments[n - 1]?.match && <h3 className="of-match">{d.info?.map ?? tr("Match", "Partida")}<small>{when(d.date)}{d.info && ` · ${d.info.score.join(" : ")}`}</small></h3>}
                  <button type="button" className="moment" role={whole ? undefined : "checkbox"} aria-checked={whole ? undefined : on}
                    disabled={whole} onClick={() => toggle(ticks, !on)}>
                    {!whole && <span className="check" aria-hidden><Check size={12} strokeWidth={3.5} /></span>}
                    <span className="round">Round {m.round}{m.best && <Star size={12} fill="currentColor" aria-label={tr("Best round", "Melhor round")} />}</span>
                    <span className="kills">
                      {m.kills.map((k) => (
                        <span key={k.tick}><b>{k.weapon}</b> {k.victim}{k.tags.map((t) => <i key={t}>{t}</i>)}</span>
                      ))}
                      {!m.kills.length && <span>{tr("No kills", "Sem kills")}</span>}
                    </span>
                    {m.badge && <span className="badge">{m.badge}</span>}
                    <span className="length">{mmss(m.seconds)}</span>
                  </button>
                  </Fragment>
                );
              })}
            </div>
          </>}
        </section>

        <aside className="inspector">
          {!several && <Segmented label={tr("Kind of video", "Tipo de vídeo")} value={settings.mode} set={(mode) => change({ mode })} options={[["kills", "Highlights"], ["match", tr("Whole match", "Partida inteira")]]} />}
          <Group title={tr("Content", "Conteúdo")}>
            {whole ? (
              <SwitchRow label={tr("Follow the team", "Seguir o time")} hint={tr("After you die", "Depois que você morre")} on={settings.match_spectate_when_dead} set={(v) => change({ match_spectate_when_dead: v })} />
            ) : <>
              <SwitchRow label={tr("Impact rounds only", "Só rounds de impacto")} hint={tr("Weighs kills, clutch, health, weapons and the moment of the match", "Pesa kills, clutch, vida, armas e o momento da partida")} on={settings.only_highlights} set={(v) => change({ only_highlights: v })} />
              <SwitchRow label={tr("Victims' view", "Visão das vítimas")} hint={tr("Quick, one after the other, only in multikills and clutches", "Rápida, uma atrás da outra, só em multikills e clutches")} on={settings.include_victims} set={(v) => change({ include_victims: v })} />
              <Row label={tr("Order", "Ordem")} hint={ORDER[settings.order]}>
                <Select label={tr("Order", "Ordem")} value={settings.order} set={(v) => change({ order: v as Settings["order"] })} options={[["auto", tr("Automatic", "Automática")], ["match", several ? tr("As played", "Das partidas") : tr("As played", "Da partida")], ["best_last", tr("Best at the end", "Melhor no final")]]} />
              </Row>
            </>}
          </Group>
          {!whole && (
            <Group title={tr("Length of each kill", "Duração de cada kill")} note={settings.music ? tr("This is the most: the music decides how much of each play to show.", "É o máximo: a música escolhe quanto mostrar de cada jogada.") : tr("A single kill gets up to 4 s.", "Uma kill sozinha fica com até 4 s.")}>
              <Row label={tr("Before", "Antes")}><Stepper label={tr("Seconds before the kill", "Segundos antes da kill")} value={settings.pre} set={(pre) => change({ pre })} min={1} max={15} step={0.5} unit=" s" /></Row>
              <Row label={tr("After", "Depois")}><Stepper label={tr("Seconds after the kill", "Segundos depois da kill")} value={settings.post} set={(post) => change({ post })} min={0.5} max={10} step={0.5} unit=" s" /></Row>
            </Group>
          )}
          <Group title={tr("On screen", "Na tela")}>
            <SwitchRow label={tr("Game HUD", "HUD do jogo")} hint={tr("Health, ammo, radar and money", "Vida, munição, radar e dinheiro")} on={!settings.clean_hud} set={(v) => change({ clean_hud: !v })} />
            <SwitchRow label={tr("Intro", "Abertura")} hint={tr("Title over your best round, which opens the video", "Título sobre o seu melhor round, que abre o vídeo")} on={settings.intro} set={(v) => change({ intro: v })} />
            {!whole && <SwitchRow label={tr("Slow motion", "Câmera lenta")} hint={tr("On the last kill of a 4K, ACE or clutch", "Na última kill de 4K, ACE ou clutch")} on={settings.slowmo} set={(v) => change({ slowmo: v })} />}
          </Group>
          <Group title={tr("Music", "Música")} note={settings.music ? tr("The app listens to the song before recording: the best play lands on the drop, and the other kills and the cuts fall on the beat.", "O app ouve a música antes de gravar: a melhor jogada entra no drop, e as outras kills e os cortes caem na batida.") : undefined}>
            <Row label={tr("NCS music", "Músicas da NCS")} hint={tr("Phonk, trap, gaming and more", "Phonk, trap, gaming e mais")}>
              <Button onClick={() => setSongs(true)}>{tr("Browse songs…", "Ver músicas…")}</Button>
            </Row>
            <PathRow label={tr("Background music", "Música de fundo")} value={settings.music} set={(music) => change({ music })} empty={tr("Game sound only", "Só o som do jogo")} clear={tr("Remove", "Tirar")}
              file={{ name: tr("Song", "Música"), extensions: ["mp3", "m4a", "wav", "flac", "ogg", "opus", "aac"] }} />
          </Group>
          <Songs open={songs} close={() => setSongs(false)} choose={(music) => change({ music })} />
          {!whole && (
            <Group title={tr("For phones", "Para o celular")} note={view && settings.shorts > view.shorts ? tr(`These rounds are enough for ${view.shorts}. ${settings.only_highlights ? "Turn off “Impact rounds only” to get more." : "Select more rounds to get more."}`, `Com estes rounds dá para fazer ${view.shorts}. ${settings.only_highlights ? "Desligue “Só rounds de impacto” para ter mais." : "Marque mais rounds para ter mais."}`) : undefined}>
              <Row label="Shorts" hint={tr("Vertical, up to 90 s, each with different rounds", "Verticais, de até 90 s, cada um com rounds diferentes")}><Stepper label={tr("Number of Shorts", "Quantidade de Shorts")} value={settings.shorts} set={(shorts) => change({ shorts })} min={0} max={5} /></Row>
            </Group>
          )}
        </aside>
      </div>

      <footer className="generate">
        <div>
          <strong>{view ? (count ? `${count} ${count === 1 ? "round" : "rounds"}, ${mmss(view.seconds)}` : tr("Nothing selected", "Nada selecionado")) : tr("Analyzing…", "Analisando…")}</strong>
          {!!view?.victims && <small>{tr("With", "Com")} {view.victims} {view.victims === 1 ? tr("view", "visão") : tr("views", "visões")} {tr("from the victims", "das vítimas")}</small>}
        </div>
        <Button look="primary" disabled={!count || busy} onClick={() => start([...skip], settings)} icon={<Clapperboard size={16} />}>
          {busy ? tr("Recording in progress", "Gravação em andamento") : settings.recorder === "script" ? tr("Make the script", "Gerar roteiro") : tr("Make the video", "Gerar vídeo")}
        </Button>
      </footer>
    </div>
  );
}

import { Check, ChevronLeft, Clapperboard, Star } from "lucide-react";
import { Reorder } from "motion/react";
import { Fragment, type KeyboardEvent, useEffect, useMemo, useRef, useState } from "react";
import { api, type Big, type Card, type Demo, mmss, type Players, type Preview, type Settings, type Summary, when } from "./api";
import { MapTile } from "./Matches";
import { Songs } from "./Songs";
import { VideoSettings } from "./SettingsPage";
import { ShortsPicker } from "./Shorts";
import { Button, Fold, Group, Options, PathRow, Row, Segmented, Select, Stepper, SwitchRow, useNotify } from "./ui";
import { tr } from "./i18n";

type Props = {
  demos: Demo[]; summary?: Summary; settings: Settings; change: (s: Partial<Settings>) => void; busy: boolean;
  start: (skip: number[], options: Settings) => void; back: () => void;
};

const ORDER: Record<Settings["order"], string> = {
  custom: tr("The one you dragged below the rounds", "A que você arrastou embaixo dos rounds"),
  auto: tr("The best round opens, and the music places the others", "O melhor round abre, e a música decide o lugar dos outros"), match: tr("In the order they happened", "Na ordem em que aconteceram"), best_last: tr("From the simplest to the best", "Do mais simples ao melhor"),
};

const BIG: Record<Big, string> = {
  death: tr("Victims' views", "Visão das vítimas"), path: tr("Camera path", "Caminho de câmera"), freeze: tr("Freeze frame", "Imagem congelada"),
  dive: tr("Dive from above", "Mergulho do alto"), travel: tr("Tracking shot", "Travelling lateral"), dolly: tr("Dolly zoom", "Dolly zoom"), xray: tr("Behind the wall", "Atrás da parede"),
  orbit: tr("Orbit", "Órbita"), bullet: tr("Bullet camera", "Câmera da bala"), angle: tr("Another angle", "Outro ângulo"), enemy: tr("Replay by the enemy", "Replay do inimigo"), split: tr("Split screen", "Tela dividida"),
};

/** The other big effects, off at first: setting, kind, what it shows. In the order that settles a tie (`effects::ALL`). */
const CAMERAS = [
  ["dives", "dive", tr("From high over the map into your eyes", "Do alto do mapa até os seus olhos")],
  ["travels", "travel", tr("Beside you as you move, before the first kill", "Ao seu lado enquanto você anda, antes da primeira kill")],
  ["dollies", "dolly", tr("The background stretches, before the first kill", "O fundo se estica, antes da primeira kill")],
  ["xrays", "xray", tr("The enemy behind the wall, before your shot", "O inimigo atrás da parede, antes do seu tiro")],
  ["orbits", "orbit", tr("Around you, with time almost stopped, at the last kill", "Em volta de você, com o tempo quase parado, na última kill")],
  ["bullets", "bullet", tr("The kill again, following the bullet", "A kill de novo, seguindo a bala")],
  ["angles", "angle", tr("The kill again, from outside", "A kill de novo, vista de fora")],
  ["enemy_replays", "enemy", tr("A flick or a kill through a wall, as the enemy saw it", "Um flick ou uma kill pela parede, como o inimigo viu")],
  ["splits", "split", tr("You and the enemy side by side, at the last kill", "Você e o inimigo lado a lado, na última kill")],
] as const;

/** The rounds as they come in the video. Dragging one, or moving it with the arrow keys, changes the order. */
function Strip({ cards, demos, set }: { cards: Card[]; demos: Demo[]; set: (rounds: number[]) => void }) {
  const [order, setOrder] = useState(cards.map((c) => c.id));
  const now = useRef(order);
  const move = (ids: number[]) => { now.current = ids; setOrder(ids); };
  useEffect(() => move(cards.map((c) => c.id)), [cards]);
  const drop = () => { if (now.current.some((id, i) => id !== cards[i]?.id)) set(now.current); };
  const key = (e: KeyboardEvent, id: number) => {
    const at = order.indexOf(id), to = at + ({ ArrowLeft: -1, ArrowRight: 1 }[e.key] ?? 0);
    if (to === at || to < 0 || to >= order.length) return;
    e.preventDefault();
    move(order.toSpliced(at, 1).toSpliced(to, 0, id));
    drop();
  };
  return (
    <Reorder.Group as="ol" axis="x" values={order} onReorder={move} className="lineup" layoutScroll>
      {order.map((id) => {
        const c = cards.find((c) => c.id === id);
        if (!c) return null;
        const extras = [c.clutch && `1x${c.clutch}`, c.slow && tr("Slow motion", "Câmera lenta")].filter(Boolean).join(" · ");
        return (
          <Reorder.Item key={id} value={id} tabIndex={0} onKeyDown={(e) => key(e, id)} onDragEnd={drop} whileDrag={{ scale: 1.04, zIndex: 2 }}
            aria-label={tr(`Round ${c.round}, place ${order.indexOf(id) + 1} of ${order.length}. The arrow keys move it.`, `Round ${c.round}, posição ${order.indexOf(id) + 1} de ${order.length}. As setas mudam o lugar.`)}>
            <span><strong>Round {c.round}</strong><small>{mmss(c.seconds)}</small></span>
            {demos.length > 1 && <small>{demos[c.match]?.info?.map}</small>}
            <small>{c.badge || tr("1 kill", "1 kill")}</small>
            {extras && <small>{extras}</small>}
            {c.big && <b>{BIG[c.big]}</b>}
          </Reorder.Item>
        );
      })}
    </Reorder.Group>
  );
}

/** One match, or the best plays of several in one video. */
export function Match({ demos, summary, settings: saved, change, busy, start, back }: Props) {
  const demo = demos[0], several = demos.length > 1, paths = demos.map((d) => d.path);
  const [dragged, setDragged] = useState<number[] | null>(null); // the order of this video only
  const [chosen, setShorts] = useState<number[][] | null>(null); // the rounds of each Short of this video only
  const [choosing, setChoosing] = useState(false);
  const settings = useMemo<Settings>(() => ({ ...saved, ...(several && { mode: "kills" }), ...(dragged && { order: "custom", rounds: dragged }), ...(chosen && { short_rounds: chosen }) }), [several, saved, dragged, chosen]);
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
    setDragged(null);
    setShorts(null);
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
  const shorts = chosen?.map((g) => g.filter((id) => !view || view.shorts.some((r) => r.id === id))).filter((g) => g.length); // one of them may have left the video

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
          <Options title={tr("Video settings", "Ajustes dos vídeos")}><VideoSettings settings={settings} change={change} /></Options>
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
            {!!view.strip.length && <>
              <div className="list-head">
                <h2>{tr("In the video", "No vídeo")}</h2>
                {dragged && <Button look="plain" onClick={() => setDragged(null)}>{tr("Back to automatic", "Voltar ao automático")}</Button>}
              </div>
              <Strip cards={view.strip} demos={demos} set={setDragged} />
            </>}
          </>}
        </section>

        <aside className="inspector">
          {!several && <Segmented label={tr("Kind of video", "Tipo de vídeo")} value={settings.mode} set={(mode) => change({ mode })} options={[["kills", "Highlights"], ["match", tr("Whole match", "Partida inteira")]]} />}
          <Group title={tr("Content", "Conteúdo")}>
            {whole ? (
              <SwitchRow label={tr("Follow the team", "Seguir o time")} hint={tr("After you die", "Depois que você morre")} on={settings.match_spectate_when_dead} set={(v) => change({ match_spectate_when_dead: v })} />
            ) : <>
              <SwitchRow label={tr("Impact rounds only", "Só rounds de impacto")} hint={tr("Weighs kills, clutch, health, weapons and the moment of the match", "Pesa kills, clutch, vida, armas e o momento da partida")} on={settings.only_highlights} set={(v) => change({ only_highlights: v })} />
              <Row label={tr("Order", "Ordem")} hint={ORDER[settings.order]}>
                <Select label={tr("Order", "Ordem")} value={settings.order} set={(v) => { if (v === "custom") return; setDragged(null); change({ order: v as Settings["order"] }); }} options={[...(dragged ? [["custom", tr("Yours", "Sua")] as [string, string]] : []), ["auto", tr("Automatic", "Automática")], ["match", several ? tr("As played", "Das partidas") : tr("As played", "Da partida")], ["best_last", tr("Best at the end", "Melhor no final")]]} />
              </Row>
            </>}
          </Group>
          {!whole && (
            <Group title={tr("Big effects", "Efeitos grandes")} note={settings.auto_effects ? undefined : view?.notice ?? tr("One for each round at most, with a round free between two of them.", "No máximo um por round, com um round livre entre dois deles.")}>
              <SwitchRow label={tr("Automatic", "Automático")} hint={tr("In at least 8 of each 10 rounds, each time a different one, and in all with 3 kills or more", "Em pelo menos 8 de cada 10 rounds, cada vez um diferente, e em todos com 3 kills ou mais")} on={settings.auto_effects} set={(auto_effects) => change({ auto_effects })} />
              {!settings.auto_effects && <>
              <Row label={tr("Victims' views", "Visão das vítimas")} hint={tr("In how many rounds: only 2 kills or more, never a clutch", "Em quantos rounds: só com 2 kills ou mais, nunca em clutch")}>
                <Stepper label={tr("Rounds with the victims' views", "Rounds com a visão das vítimas")} value={settings.include_victims ? settings.death_screens : 0} set={(n) => change({ death_screens: n, include_victims: n > 0 })} min={0} max={10} />
              </Row>
              <Row label={tr("Camera path", "Caminho de câmera")} hint={tr("From in front of the victim to your eyes", "Da frente da vítima até os seus olhos")}>
                <Stepper label={tr("Rounds with a camera path", "Rounds com caminho de câmera")} value={settings.camera_paths} set={(camera_paths) => change({ camera_paths })} min={0} max={10} />
              </Row>
              <Row label={tr("Freeze frame", "Imagem congelada")} hint={tr("The last kill stops, with 3K, 4K or ACE over it", "A última kill para, com 3K, 4K ou ACE por cima")}>
                <Stepper label={tr("Rounds with a freeze frame", "Rounds com imagem congelada")} value={settings.freezes} set={(freezes) => change({ freezes })} min={0} max={10} />
              </Row>
              <Fold label={tr("More cameras", "Mais câmeras")} hint={CAMERAS.filter(([key]) => settings[key]).map(([key, big]) => `${BIG[big]} ${settings[key]}`).join(" · ") || tr("None on", "Nenhuma ligada")}>
                {CAMERAS.map(([key, big, hint]) => (
                  <Row key={key} label={BIG[big]} hint={hint}>
                    <Stepper label={tr(`Rounds with: ${BIG[big]}`, `Rounds com: ${BIG[big]}`)} value={settings[key]} set={(n) => change({ [key]: n })} min={0} max={10} />
                  </Row>
                ))}
              </Fold>
              </>}
            </Group>
          )}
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
            <Row label={tr("Find a song", "Procurar música")} hint={tr("On YouTube Music or NCS", "No YouTube Music ou na NCS")}>
              <Button onClick={() => setSongs(true)}>{tr("Browse songs…", "Ver músicas…")}</Button>
            </Row>
            <PathRow label={tr("Background music", "Música de fundo")} value={settings.music} set={(music) => change({ music })} empty={tr("Game sound only", "Só o som do jogo")} clear={tr("Remove", "Tirar")}
              file={{ name: tr("Song", "Música"), extensions: ["mp3", "m4a", "wav", "flac", "ogg", "opus", "aac"] }} />
          </Group>
          {choosing && view && <ShortsPicker rounds={view.shorts} first={shorts} action={tr("Use these", "Usar estes")} done={setShorts} close={() => setChoosing(false)} />}
          <Songs open={songs} close={() => setSongs(false)} choose={(music) => change({ music })} />
          {!whole && (
            <Group title={tr("For phones", "Para o celular")}>
              <Row label="Shorts" hint={shorts ? tr("Chosen by you", "Escolhidos por você") : tr("Vertical, up to 90 s, with the best rounds and without music", "Verticais, de até 90 s, com os melhores rounds e sem música")}>
                {shorts ? <Button look="plain" onClick={() => setShorts(null)}>{tr("Back to automatic", "Voltar ao automático")}</Button>
                  : <Stepper label={tr("Number of Shorts", "Quantidade de Shorts")} value={settings.shorts} set={(n) => change({ shorts: n })} min={0} max={Math.max(settings.shorts, view?.shorts.length ?? 0)} />}
              </Row>
              <Row label={tr("Rounds of the Shorts", "Rounds dos Shorts")} hint={shorts ? (shorts.map((g) => g.length).join(" + ") || "0") + (shorts.flat().length === 1 ? " round" : " rounds") : tr("The app chooses them", "O app escolhe")}>
                <Button disabled={!view?.shorts.length} onClick={() => setChoosing(true)}>{tr("Choose…", "Escolher…")}</Button>
              </Row>
            </Group>
          )}
        </aside>
      </div>

      <footer className="generate">
        <div>
          <strong>{view ? (count ? `${count} ${count === 1 ? "round" : "rounds"}, ${mmss(view.seconds)}` : tr("Nothing selected", "Nada selecionado")) : tr("Analyzing…", "Analisando…")}</strong>
        </div>
        <Button look="primary" disabled={!count || busy} onClick={() => start([...skip], settings)} icon={<Clapperboard size={16} />}>
          {busy ? tr("Recording in progress", "Gravação em andamento") : settings.recorder === "script" ? tr("Make the script", "Gerar roteiro") : tr("Make the video", "Gerar vídeo")}
        </Button>
      </footer>
    </div>
  );
}

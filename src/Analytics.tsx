import { ExternalLink, RefreshCw } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { api, type Dashboard, type Reach } from "./api";
import { Spark } from "./charts";
import { locale, tr } from "./i18n";
import { Button, Segmented, Select, useTry } from "./ui";

const number = (n?: number) => n == null ? "—" : n.toLocaleString(locale, { maximumFractionDigits: 1 });
const date = (s: string) => new Date(s + "T12:00").toLocaleDateString(locale, { day: "numeric", month: "short" });

const categories: Record<string, string> = {
  YT_SEARCH: tr("YouTube search", "Pesquisa do YouTube"), YT_CHANNEL: tr("Channel pages", "Páginas do canal"),
  RELATED_VIDEO: tr("Suggested videos", "Vídeos sugeridos"), SHORTS: tr("Shorts feed", "Feed dos Shorts"),
  EXT_URL: tr("External", "Externo"), NO_LINK_OTHER: tr("Direct or unknown", "Direto ou desconhecido"),
  YT_OTHER_PAGE: tr("Other YouTube features", "Outros recursos do YouTube"), SUBSCRIBER: tr("Browse features", "Recursos de navegação"),
  MOBILE: tr("Mobile phone", "Celular"), DESKTOP: tr("Computer", "Computador"), TV: "TV", TABLET: "Tablet",
  VIDEO_ON_DEMAND: tr("Videos", "Vídeos"), LIVE_STREAM: tr("Live streams", "Transmissões ao vivo"),
  SUBSCRIBED: tr("Subscribed", "Inscritos"), UNSUBSCRIBED: tr("Not subscribed", "Não inscritos"),
};

function Breakdown({ title, rows, time = false }: { title: string; rows: [string, number][]; time?: boolean }) {
  const total = rows.reduce((sum, r) => sum + r[1], 0);
  return <section className="panel">
    <h2>{title}</h2>
    <small>{time ? tr("Watch time (h)", "Tempo assistido (h)") : tr("Views", "Visualizações")}</small>
    {!total ? <p>{tr("Not enough data yet.", "Ainda sem dados suficientes.")}</p> : rows.map(([key, value]) => {
      const pct = 100 * value / total;
      const label = key === "SHORTS" && rows.some(r => r[0] === "VIDEO_ON_DEMAND") ? "Shorts" : categories[key] || key.replaceAll("_", " ");
      return <div className="yt-bar" key={key}>
        <div className="yt-heading"><span>{label}</span><span>{number(time ? value / 60 : value)} · <strong>{number(pct)}%</strong></span></div>
        <div><div style={{ width: pct + "%" }} /></div>
      </div>;
    })}
  </section>;
}

function Trend({ data, retention = false }: { data: Dashboard; retention?: boolean }) {
  const [at, setAt] = useState<number | null>(null);
  const values = retention ? data.retention.map((r) => r[1] * 100) : data.daily.map((r) => r[1]);
  const label = (i: number) => retention ? number(data.retention[i][0] * 100) + "%" : date(data.daily[i][0]);
  const i = at ?? values.length - 1;
  return <div className="panel">
    <div className="yt-heading"><h2>{retention ? tr("Audience retention", "Retenção de público") : tr("Daily views", "Visualizações por dia")}</h2>
      {values[i] != null && <span>{label(i)} · {number(values[i])}{retention && "%"}</span>}</div>
    {values.length > 1 ? <>
      <Spark values={values} range={[0, Math.max(1, ...values)]} at={at} setAt={setAt} />
      <div className="yt-heading"><small>{label(0)}</small><small>{label(values.length - 1)}</small></div>
    </> : !values.length && <p>{tr("No data for this period yet.", "Ainda sem dados neste período.")}</p>}
  </div>;
}

/** The same child view as the song picker, here with the channel's own Studio. */
function Studio({ video, path, back }: { video: string; path: string; back: () => void }) {
  const area = useRef<HTMLDivElement>(null);
  const attempt = useTry();
  useEffect(() => {
    const place = () => {
      const r = area.current!.getBoundingClientRect(), k = devicePixelRatio;
      return { x: r.x * k, y: r.y * k, w: r.width * k, h: r.height * k };
    };
    const page = "https://studio.youtube.com/" + path;
    const resize = new ResizeObserver(() => { if (area.current) attempt(() => api.placeMusic(place())); });
    const timer = setTimeout(() => attempt(async () => {
      await api.openMusic(page, place());
      if (area.current) resize.observe(area.current);
      else await api.closeMusic();
    }), 300);
    return () => { clearTimeout(timer); resize.disconnect(); void api.closeMusic(); };
  }, [path]);
  return <div className="page yt-studio">
    <header className="page-head"><Button look="plain" onClick={back}>{tr("‹ Analytics", "‹ Desempenho")}</Button>
      <Button icon={<ExternalLink size={15} />} onClick={() => attempt(() => api.visit(video, true))}>{tr("Open in browser", "Abrir no navegador")}</Button>
    </header>
    <div ref={area} />
  </div>;
}

export function Analytics({ settings }: { settings: () => void }) {
  const [studioPath, setStudio] = useState<string | null>(null);
  const [period, setPeriod] = useState("28");
  const [video, setVideo] = useState("");
  const [revision, refresh] = useState(0);
  const [account, setAccount] = useState<Awaited<ReturnType<typeof api.youtube>>>();
  const [data, setData] = useState<Dashboard>();
  const [reach, setReach] = useState<Reach>();
  const [issue, setIssue] = useState("");
  const [reachError, setReachError] = useState("");
  const [busy, setBusy] = useState(false);
  const attempt = useTry();
  const days = Number(period);
  useEffect(() => {
    let live = true;
    setIssue("");
    setData(undefined);
    api.youtube().then(async (a) => {
      if (!live) return;
      setAccount(a);
      if (!a.channel) return;
      const result = await api.dashboard(days, video);
      if (live) setData(result);
    }).catch((e) => live && setIssue(String(e)));
    return () => { live = false; };
  }, [days, video, revision]);
  useEffect(() => {
    let live = true;
    setReach(undefined);
    setReachError("");
    if (account?.channel) api.reach(days).then((r) => live && setReach(r), (e) => live && setReachError(String(e)));
    return () => { live = false; };
  }, [account?.channel, days, revision]);
  const [extra, setExtra] = useState<NonNullable<Awaited<ReturnType<typeof api.studio>>>>({});
  const [reading, setReading] = useState(false);
  const impressions = reach?.state === "ready" ? reach.totals[video || "all"] : undefined;
  const needReach = !impressions && !!(reach || reachError);
  useEffect(() => {
    let live = true;
    setExtra({});
    if (!data || (!reach && !reachError) || studioPath !== null) { setReading(false); return; }
    setReading(true);
    const pages = [...(needReach ? ["reach"] : []), ...(!data.comments ? ["comments"] : []), "hours"];
    const read = async () => {
      for (const page of pages) {
        const result = await api.studio(data.channelId, video, days, page).catch(() => null);
        if (!live) return;
        if (result) setExtra(old => ({ ...old, ...result }));
        if (result?.login) break;
      }
      setReading(false);
    };
    void read();
    return () => { live = false; };
  }, [data, reach, reachError, studioPath]);
  const signIn = () => attempt(async () => {
    setBusy(true);
    try { await api.youtubeSignIn(); setVideo(""); refresh((v) => v + 1); } finally { setBusy(false); }
  });
  const t = data?.total;
  const comments = data?.comments ?? extra.comments;
  const fromStudio = needReach && extra.days === days && extra.impressions && extra.ctr;
  const through = data?.daily.at(-1)?.[0];
  const metrics = [
    [tr("Views", "Visualizações"), number(t?.[0])],
    [tr("Watch time (h)", "Tempo assistido (h)"), t ? number(t[1] / 60) : "—"],
    [tr("Average viewed", "Percentual médio assistido"), t ? number(t[2]) + "%" : "—"],
    [tr("Net subscribers", "Saldo de inscritos"), t ? number(t[5] - t[6]) : "—"],
    [tr("Likes", "Curtidas"), number(t?.[3])],
    [tr("Comments", "Comentários"), number(t?.[4])],
    [tr("Impressions", "Impressões"), fromStudio ? extra.impressions! : number(impressions?.[0])],
    [tr("Click-through rate", "Taxa de cliques"), fromStudio ? extra.ctr! : impressions?.[0] ? number(100 * impressions[1] / impressions[0]) + "%" : "—"],
    [tr("Average view duration", "Duração média"), t?.[7] != null ? Math.floor(t[7] / 60) + ":" + String(Math.floor(t[7] % 60)).padStart(2, "0") : "—"],
    [tr("Engaged views", "Visualizações engajadas"), number(t?.[9])],
    [tr("Shares", "Compartilhamentos"), number(t?.[8])],
    [tr("Subscribers gained / lost", "Inscritos ganhos / perdidos"), t ? "+" + number(t[5]) + " / −" + number(t[6]) : "—"],
  ];
  if (studioPath !== null) return <Studio video={video} path={studioPath} back={() => setStudio(null)} />;
  const target = video ? `video/${video}/` : data?.channelId ? `channel/${data.channelId}/` : "";
  const studio = <Button onClick={() => setStudio(video ? target + "analytics/tab-overview/period-default" : "")}>YouTube Studio</Button>;
  return <div className="page analytics">
    <header className="page-head"><h1>YouTube</h1><div className="actions">
      {studio}
      <Button icon={<RefreshCw size={15} />} onClick={() => refresh((v) => v + 1)}>{tr("Refresh", "Atualizar")}</Button>
    </div></header>
    {issue && <p role="alert">{issue}</p>}
    {account && (!account.channel || issue || data?.issue) && <section className="panel">
      <p>{data?.issue}</p>
      <p>{tr("Enable YouTube Data, Analytics and Reporting APIs in Google Cloud and grant read access to analytics.", "Ative as APIs YouTube Data, Analytics e Reporting no Google Cloud e permita a leitura das estatísticas.")}</p>
      <Button look="primary" disabled={busy} onClick={account.ready ? signIn : settings}>{!account.ready ? tr("Set up keys", "Configurar chaves") : account.channel ? tr("Reconnect YouTube", "Reconectar YouTube") : tr("Sign in to YouTube", "Entrar no YouTube")}</Button>
    </section>}
    {account?.channel && <>
      <div className="yt-heading">
        <h2>{account.channel}{data?.subscribers != null && <small> · {number(Number(data.subscribers))} {tr("subscribers", "inscritos")}</small>}</h2>
        <Segmented label={tr("Period", "Período")} value={period} set={setPeriod} options={["7", "28", "90"].map((n) => [n, n + tr(" days", " dias")])} />
      </div>
      {!data && !issue && <p role="status">{tr("Loading analytics…", "Carregando estatísticas…")}</p>}
    </>}
    {data && <>
      <div className="yt-heading">
        <Select label={tr("Video", "Vídeo")} value={video || "all"} set={(v) => setVideo(v === "all" ? "" : v)}
          options={[["all", tr("All videos", "Todos os vídeos")], ...Object.entries(data.titles)]} />
        {video && <Button look="plain" onClick={() => attempt(() => api.visit(video))}>{tr("Watch on YouTube", "Ver no YouTube")}</Button>}
        <small>{date(data.start)} – {date(data.end)}</small>
      </div>
      {through && through < data.end && <p>{tr("YouTube has processed daily views through", "O YouTube processou as visualizações diárias até")} {date(through)}.</p>}
      {extra.hours && <p>{tr("Views in the last 48 hours", "Visualizações nas últimas 48 horas")} · <strong>{extra.hours}</strong></p>}
      {(!data.issue || t || impressions) && <div className="yt-metrics">{metrics.map(([label, value]) => <div className="panel" key={label}><small>{label}</small><strong>{value}</strong></div>)}</div>}
      {reading && <p role="status">{tr("Checking YouTube Studio…", "Consultando o YouTube Studio…")}</p>}
      {extra.login && <p>{tr("Sign in to Studio in this app to load the missing data.", "Entre no Studio neste app para carregar os dados faltantes.")} {studio}</p>}
      {fromStudio ? <p>{tr("Impressions and click-through rate from Studio", "Impressões e taxa de cliques do Studio")} · {days} {tr("days", "dias")}</p>
        : reachError ? <p>{!reading && !extra.login && reachError} <Button look="plain" onClick={() => setStudio(target + (video ? "analytics/tab-reach_viewers/period-default" : "analytics/tab-content/period-default"))}>{tr("View reach in Studio", "Ver alcance no Studio")}</Button></p>
        : reach?.state === "off" ? <Button disabled={busy} onClick={() => attempt(async () => {
          setBusy(true);
          try { await api.reach(days, true); refresh((v) => v + 1); } finally { setBusy(false); }
        })}>{tr("Enable daily impressions reports", "Ativar relatórios diários de impressões")}</Button>
        : reach?.state === "pending" ? <p>{tr("YouTube is preparing the reach reports.", "O YouTube está preparando os relatórios de alcance.")}</p>
        : !reach ? <p>{tr("Loading reach…", "Carregando alcance…")}</p>
        : reach.state === "ready" && reach.days < days && <p>{tr("Impressions and CTR cover", "Impressões e CTR cobrem")} {reach.days}/{days} {tr("days", "dias")}.</p>}
      {(!data.issue || data.daily.length > 0 || data.retention.length > 0) && <div className="yt-pair">
        <Trend data={data} />
        {video ? <Trend data={data} retention /> : <section className="panel">
          <h2>{tr("Most viewed", "Mais vistos")}</h2>
          {data.top.slice(0, 6).map(([id, views]) => <button className="yt-heading" key={id} onClick={() => setVideo(id)}>
            <span className="ellipsis">{data.titles[id] || id}</span><strong>{number(views)}</strong>
          </button>)}
        </section>}
      </div>}
      <div className="yt-pair">
        <Breakdown title={tr("How viewers find your content", "Como encontram seu conteúdo")} rows={data.traffic ?? []} />
        <Breakdown title={tr("Device type", "Tipo de dispositivo")} rows={data.devices ?? []} time />
        {!video && <Breakdown title={tr("Content type", "Tipo de conteúdo")} rows={data.formats ?? []} />}
        <Breakdown title={tr("Watch time by subscription", "Tempo assistido por inscrição")} rows={data.audience ?? []} time />
      </div>
      {!!data.lifetime?.length && <section className="panel">
        <h2>{tr("Recent videos · lifetime totals", "Vídeos recentes · totais desde a publicação")}</h2>
        {data.lifetime.slice(0, 6).filter(([id]) => !video || id === video).map(([id, views, likes, comments]) =>
          <button className="yt-heading" key={id} onClick={() => setVideo(id)}>
            <span className="ellipsis">{data.titles[id]}</span>
            <small>{[views, likes, comments].map((v, i) => v == null ? null : number(Number(v)) + " " + metrics[[0, 4, 5][i]][0]).filter(Boolean).join(" · ")}</small>
          </button>)}
      </section>}
      <section className="panel"><h2>{tr("Latest comments", "Comentários recentes")}</h2>
        {!comments ? <Button look="plain" onClick={() => setStudio(target + (video ? "comments" : "comments/inbox"))}>{tr("View comments in Studio", "Ver comentários no Studio")}</Button> : !comments.length ? <p>{tr("No comments yet.", "Ainda sem comentários.")}</p>
          : comments.map((c, i) => <article key={i}>
            <strong>{c.author}</strong> {c.at && <small>{new Date(c.at).toLocaleDateString(locale)}</small>}
            <p>{c.text}</p>
            {c.video && <button onClick={() => attempt(() => api.visit(c.video))}>{data.titles[c.video] || tr("Watch on YouTube", "Ver no YouTube")} ↗</button>}
          </article>)}
      </section>
    </>}
  </div>;
}

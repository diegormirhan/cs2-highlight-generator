import { ExternalLink, Upload as Send, X } from "lucide-react";
import { Dialog } from "radix-ui";
import { useEffect, useState } from "react";
import { api, type Entry, isShort, type Settings, type Upload } from "./api";
import { Cover } from "./Player";
import { Button, Row, Segmented, Switch, useTry } from "./ui";
import { tr } from "./i18n";

const WHO = { private: tr("Only you can watch it", "Só você pode ver"), unlisted: tr("Whoever has the link can watch it", "Quem tiver o link pode ver"), public: tr("Everybody can watch it", "Todo mundo pode ver") };

type Props = {
  entry: Entry; version: number; tags: string; edit: (p: Partial<Entry>) => void; editTags: (t: string) => void;
  settings: Settings; change: (s: Partial<Settings>) => void; upload: Upload | null; site: () => void; close: () => void;
};

/** The last look at a video before it goes to YouTube: what will be there, in which channel and who can watch it. Then, how it goes. */
export function Publish({ entry: e, version, tags, edit, editTags, settings, change, upload, site, close }: Props) {
  const [channel, setChannel] = useState<string | null>(); // undefined: not known yet
  const [signing, setSigning] = useState(false);
  const [kids, setKids] = useState(false);
  const attempt = useTry();
  const look = () => api.youtube().then((y) => setChannel(y.channel));
  const mine = upload?.video === e.video ? upload : null, going = mine && mine.state !== "error" ? mine : null;
  const waiting = !mine && (upload?.state === "sending" || upload?.state === "thumbnail"), percent = Math.round(mine?.percent ?? 0);
  useEffect(() => { attempt(look); }, [mine?.state]); // an expired sign-in only shows up when publishing
  const signIn = () => attempt(async () => {
    setSigning(true);
    try { await api.youtubeSignIn(); } finally { setSigning(false); await look(); }
  });
  const signOut = () => attempt(() => api.youtubeSignOut().then(look));

  return (
    <Dialog.Root open onOpenChange={(v) => !v && close()}>
      <Dialog.Portal>
        <Dialog.Overlay className="scrim" />
        <Dialog.Content className="sheet publish" aria-describedby={undefined}>
          <header>
            <Dialog.Title>{tr("Publish on YouTube", "Publicar no YouTube")}</Dialog.Title>
            <Dialog.Close asChild><Button look="plain" aria-label={tr("Close", "Fechar")} icon={<X size={17} />} /></Dialog.Close>
          </header>
          <div className={`publish-body ${isShort(e.video) ? "tall" : ""}`}>
            <div className="publish-cover"><Cover entry={e} version={version} /></div>
            {going ? (
              <div className="publish-state" role="status">
                <strong>{e.title}</strong>
                <p>{going.state === "sending" ? (percent < 1 ? tr("Talking to YouTube…", "Falando com o YouTube…") : percent < 100 ? tr(`Sending… ${percent}%`, `Enviando… ${percent}%`) : tr("Sent. YouTube is putting it together…", "Enviado. O YouTube está juntando as partes…"))
                  : going.state === "done" ? `${tr("Published on YouTube.", "Publicado no YouTube.")} ${going.problem}`
                  : isShort(e.video) ? tr("Published. YouTube only takes the thumbnail after processing the Short: keep the app open.", "Publicado. O YouTube só aceita a thumbnail depois de processar o Short: deixe o app aberto.") : tr("Published. Now the thumbnail…", "Publicado. Agora a thumbnail…")}</p>
                {going.state === "sending" && <div className="bar" role="progressbar" aria-label={tr("Sending the video", "Envio do vídeo")} aria-valuenow={percent}><span style={{ width: `${percent}%` }} /></div>}
              </div>
            ) : <>
              <div className="fields">
                <div className="field"><div className="field-head"><label htmlFor="yt-title">{tr("Title", "Título")}</label><small>{e.title.length}/100</small></div>
                  <input id="yt-title" value={e.title} maxLength={100} aria-invalid={!e.title.trim()} onChange={(x) => edit({ title: x.target.value })} /></div>
                <div className="field"><div className="field-head"><label htmlFor="yt-desc">{tr("Description", "Descrição")}</label></div>
                  <textarea id="yt-desc" rows={4} value={e.description} onChange={(x) => edit({ description: x.target.value })} /></div>
                <div className="field"><div className="field-head"><label htmlFor="yt-tags">Tags</label></div>
                  <input id="yt-tags" value={tags} onChange={(x) => editTags(x.target.value)} /></div>
              </div>
              <div className="rows">
                <Row label={channel ?? tr("YouTube channel", "Canal do YouTube")} hint={channel ? tr("The channel where the video goes", "O canal onde o vídeo vai ficar") : signing ? tr("Finish in your browser…", "Termine no seu navegador…")
                  : tr("You sign in on Google's page, in your browser. The app uses it only to send videos and read the name of the channel", "Você entra na página do Google, no seu navegador. O app só usa para enviar vídeos e ler o nome do canal")}>
                  {channel ? <Button onClick={signOut}>{tr("Sign out", "Sair")}</Button> : signing ? <Button onClick={signOut}>{tr("Cancel", "Cancelar")}</Button>
                    : channel === null && <Button look="primary" onClick={signIn}>{tr("Sign in with Google", "Entrar com o Google")}</Button>}
                </Row>
                <Row label={tr("Visibility", "Visibilidade")} hint={WHO[settings.youtube_privacy]}>
                  <Segmented label={tr("Visibility", "Visibilidade")} value={settings.youtube_privacy} set={(youtube_privacy) => change({ youtube_privacy })}
                    options={[["private", tr("Private", "Privado")], ["unlisted", tr("Unlisted", "Não listado")], ["public", tr("Public", "Público")]]} />
                </Row>
                <Row label={tr("Made for kids", "Feito para crianças")} hint={tr("YouTube asks this of every video", "O YouTube pergunta isso em todo vídeo")}><Switch label={tr("Made for kids", "Feito para crianças")} on={kids} set={setKids} /></Row>
              </div>
            </>}
          </div>
          <footer>
            {mine?.state === "error" ? <p className="problem" role="alert">{mine.problem}</p>
              : <p className="note">{going?.state === "sending" ? tr("You can close this window: it goes on by itself.", "Pode fechar esta janela: o envio continua.") : going ? "" : waiting ? tr("Wait for the other video to finish.", "Espere o outro vídeo terminar.")
                : e.published ? tr("This video is already marked as published.", "Este vídeo já está marcado como publicado.")
                : tr("By publishing, you agree with the YouTube Terms of Service.", "Ao publicar, você concorda com os Termos de Serviço do YouTube.")}</p>}
            <div className="actions">
              {going ? <>
                {going.state === "sending" ? <Button look="danger" onClick={() => attempt(api.stopPublishing)}>{tr("Cancel upload", "Cancelar envio")}</Button>
                  : <Button icon={<ExternalLink size={15} />} onClick={() => attempt(api.openPublished)}>{tr("Open on YouTube", "Abrir no YouTube")}</Button>}
                <Button look={going.state === "sending" ? undefined : "primary"} onClick={close}>{tr("Close", "Fechar")}</Button>
              </> : <>
                <Button look="plain" title={tr("To schedule it, or anything else YouTube has there", "Para agendar, ou o que mais o YouTube tiver lá")} onClick={() => { close(); site(); }}>{tr("Post on the site", "Postar pelo site")}</Button>
                <Button look="primary" icon={<Send size={15} />} disabled={!channel || !e.title.trim() || waiting} onClick={() => attempt(() => api.publish(e, settings.youtube_privacy, kids))}>{tr("Publish", "Publicar")}</Button>
              </>}
            </div>
          </footer>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

import { invoke } from "@tauri-apps/api/core";
import { PanelsTopLeft } from "lucide-react";
import { Dock, tools, options, toggle, type Options } from "./Dock";
import { useEffect, useState } from "react";
import { tr } from "./i18n";
import { Button, Group, Row, Select, Stepper, SwitchRow } from "./ui";
import { ShortcutButton } from "./SettingsPage";

export default function OverlaySettings() {
  const [s, set] = useState<Options>();
  const [link, showLink] = useState("");
  const [error, warn] = useState("");
  const [busy, wait] = useState(false);
  useEffect(() => { options().then(set, e => warn(String(e))); }, []);
  const update = async (patch: Partial<Options>) => {
    if (!s || busy) return;
    if (patch.key && !patch.key.includes("+") && !/^F([1-9]|1[0-9]|2[0-4])$/.test(patch.key)) {
      warn(tr("Use Ctrl, Alt or Shift with the key, or select a function key.", "Combine a tecla com Ctrl, Alt ou Shift, ou escolha uma tecla de função."));
      return;
    }
    wait(true);
    warn("");
    try {
      set(await options({ ...s, ...patch }));
    } catch (e) { warn(String(e)); } finally { wait(false); }
  };
  return <div className="page settings-page">
    <header className="page-head"><h1>Overlay</h1>
      <Button icon={<PanelsTopLeft size={16} />} disabled={!s?.on || busy} onClick={() => toggle().catch(e => warn(String(e)))}>{tr("Open overlay", "Abrir overlay")}</Button>
    </header>
    {error && <p role="alert" className="ov-error">{error}</p>}
    {s && <>
      <Group note={tr("The shortcut also works outside CS2. Press it again or use Esc to close.", "O atalho também funciona fora do jogo. Para fechar, repita o atalho ou aperte Esc.")}>
        <SwitchRow label={tr("Enable overlay", "Ativar overlay")} on={s.on} disabled={busy} set={on => update({on})} />
        <Row label={tr("Shortcut", "Atalho")}><ShortcutButton value={s.key} set={key => update({key})} /></Row>
        <Row label={tr("Open with", "Abrir em")}><Select label={tr("Open with", "Abrir em")} value={s.page} options={[["bar", tr("Toolbar only", "Só a barra")], ...tools.filter(([id]) => !s.hidden.includes(id)).map(([id,name]):[string,string] => [id,name])]} set={page => update({page:page as Options["page"]})} /></Row>
        <Row label={tr("Dim background", "Escurecer fundo")}><Stepper label={tr("Dim background", "Escurecer fundo")} value={s.dim} min={0} max={85} step={5} unit="%" set={dim => update({dim})} /></Row>
      </Group>
      <Group title={tr("Steam overlay","Overlay da Steam")} note={tr("With the app running, open Shift+Tab and paste the local link in the Steam browser. Notes stay in that browser.", "Com o app aberto, aperte Shift+Tab e cole o link local no navegador da Steam. As anotações ficam nesse navegador.")}>
        <Row label={tr("Strategies in fullscreen","Estratégias em tela cheia")} hint={link}>
          <Button onClick={async () => {
            try {
              const url = await invoke<string>("strategy_page") + "?lang=" + tr("en","pt");
              showLink(url);
              await navigator.clipboard.writeText(url);
            } catch (e) { warn(String(e)); }
          }}>{link ? tr("Copy again","Copiar novamente") : tr("Copy local link","Copiar link local")}</Button>
        </Row>
      </Group>
      <div className="ov-example" style={{boxShadow: `inset 0 0 0 500px rgb(8 10 16 / ${s.dim}%)`}}>
        <Dock hidden={s.hidden} page={s.page} choose={page => update({page})} close={() => update({page:"bar"})} />
      </div>
      <p className="note">{tr("Choose an icon to set the first panel.", "Clique em um ícone para escolher o painel inicial.")}</p>
      <Group title={tr("Toolbar icons", "Ícones da barra")}>
        {tools.map(([id, name]) => <SwitchRow key={id} label={name} on={!s.hidden.includes(id)} disabled={busy}
          set={show => update({ hidden: show ? s.hidden.filter(t => t !== id) : [...s.hidden, id],
            page: !show && s.page === id ? "bar" : s.page })} />)}
      </Group>
    </>}
  </div>;
}

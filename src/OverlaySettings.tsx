import { invoke } from "@tauri-apps/api/core";
import { PanelsTopLeft } from "lucide-react";
import { Dock, tools, options, toggle, type Options } from "./Dock";
import { type CSSProperties, useEffect, useState } from "react";
import { tr } from "./i18n";
import { Button, Group, Row, Stepper, SwitchRow } from "./ui";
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
        <Row label={tr("Dim background", "Escurecer fundo")}><Stepper label={tr("Dim background", "Escurecer fundo")} value={s.dim} min={0} max={85} step={5} unit="%" set={dim => update({dim})} /></Row>
        <Row label={tr("Window size", "Tamanho da janela")} hint={tr("100% takes the whole monitor, down to the toolbar.", "100% ocupa o monitor inteiro, até a barra de ícones.")}><Stepper label={tr("Window size", "Tamanho da janela")} value={s.size} min={50} max={100} step={5} unit="%" set={size => update({size})} /></Row>
      </Group>
      <div className="ov-example" inert style={{ "--size": s.size, "--w": screen.width, "--h": screen.height } as CSSProperties}>
        <div className="ov" style={{ backgroundColor: `rgb(4 7 12 / ${s.dim}%)` }}>
          <div className="ov-panel">{s.size}%</div>
          <Dock hidden={s.hidden} page="nades" choose={() => {}} close={() => {}} />
        </div>
      </div>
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
      <Group title={tr("Toolbar icons", "Ícones da barra")}>
        {tools.map(([id, name]) => <SwitchRow key={id} label={name} on={!s.hidden.includes(id)} disabled={busy}
          set={show => update({ hidden: show ? s.hidden.filter(t => t !== id) : [...s.hidden, id] })} />)}
      </Group>
    </>}
  </div>;
}

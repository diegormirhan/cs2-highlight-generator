import { Check } from "lucide-react";
import { DropdownMenu } from "radix-ui";
import { useState } from "react";
import type { Big, Card } from "./api";
import { tr } from "./i18n";

export const BIG: Record<Big, string> = {
  death: tr("Victims' views", "Visão das vítimas"), path: tr("Camera path", "Caminho de câmera"), freeze: tr("Freeze frame", "Imagem congelada"),
  dive: tr("Dive from above", "Mergulho do alto"), travel: tr("Tracking shot", "Travelling lateral"), dolly: tr("Dolly zoom", "Dolly zoom"), xray: tr("Behind the wall", "Atrás da parede"),
  orbit: tr("Orbit", "Órbita"), bullet: tr("Bullet camera", "Câmera da bala"), angle: tr("Another angle", "Outro ângulo"), enemy: tr("Replay by the enemy", "Replay do inimigo"), split: tr("Split screen", "Tela dividida"),
};

/** What each one shows, and what a round needs to take it. */
const ABOUT: Record<Big, [string, string]> = {
  death: [tr("Replay the kills from each victim's point of view", "Reveja as kills do ponto de vista de cada vítima"), tr("Needs 2 kills or more, and no clutch", "Precisa de 2 kills ou mais, sem clutch")],
  path: [tr("From in front of the victim to your eyes", "Da frente da vítima até os seus olhos"), tr("Needs an enemy walking forward, with no smoke in between", "Precisa de um inimigo andando para a frente, sem smoke no caminho")],
  freeze: [tr("The last kill stops, with 3K, 4K or ACE over it", "A última kill para, com 3K, 4K ou ACE por cima"), tr("Needs 2 kills or more, or a clutch", "Precisa de 2 kills ou mais, ou de um clutch")],
  dive: [tr("From high over the map into your eyes", "Do alto do mapa até os seus olhos"), tr("Needs 3 kills or a clutch, and a free way from the sky", "Precisa de 3 kills ou clutch, e caminho livre desde o céu")],
  travel: [tr("Beside you as you move, before the first kill", "Ao seu lado enquanto você anda, antes da primeira kill"), tr("Needs you running, with room at your side", "Precisa de você correndo, com espaço ao lado")],
  dolly: [tr("The background stretches, before the first kill", "O fundo se estica, antes da primeira kill"), tr("Needs 3 kills or a clutch, and room behind you", "Precisa de 3 kills ou clutch, e espaço atrás de você")],
  xray: [tr("The enemy behind the wall, before your shot", "O inimigo atrás da parede, antes do seu tiro"), tr("Needs a kill through a wall, or your aim waiting for the enemy", "Precisa de kill pela parede, ou da sua mira já esperando o inimigo")],
  orbit: [tr("Around you, with time almost stopped, at the last kill", "Em volta de você, com o tempo quase parado, na última kill"), tr("Needs 2 kills or a clutch, and room around you", "Precisa de 2 kills ou clutch, e espaço em volta de você")],
  bullet: [tr("The kill again, following the bullet", "A kill de novo, seguindo a bala"), tr("Needs a long shot, with nothing in between", "Precisa de um tiro de longe, sem nada no caminho")],
  angle: [tr("The kill again, from outside", "A kill de novo, vista de fora"), tr("Needs a place that shows you and the enemy", "Precisa de um lugar que mostre você e o inimigo")],
  enemy: [tr("A flick or a kill through a wall, as the enemy saw it", "Um flick ou uma kill pela parede, como o inimigo viu"), tr("Needs a flick or a kill through a wall, and no clutch", "Precisa de um flick ou kill pela parede, sem clutch")],
  split: [tr("You and the enemy side by side, at the last kill", "Você e o inimigo lado a lado, na última kill"), tr("Needs 2 kills or more, or a clutch", "Precisa de 2 kills ou mais, ou de um clutch")],
};
export const about = (big: Big) => ABOUT[big][0];

const PREVIEWS = import.meta.glob<string>("./effects/*.webp", { eager: true, query: "?url", import: "default" });

/** The big effect of one round, with a preview of the one under the mouse or the focus. `chosen`: undefined = the app chooses. */
export function EffectMenu({ card, chosen, choose, close }: { card: Card; chosen?: Big | null; choose: (big?: Big | null) => void; close: () => void }) {
  const [preview, see] = useState<Big | "auto" | "none">(chosen === undefined ? "auto" : chosen ?? "none");
  const seen = preview === "auto" ? (chosen === undefined ? card.big : null) : preview === "none" ? null : preview;
  const item = (value: Big | "auto" | "none", text: string, off = false) => (
    <DropdownMenu.RadioItem key={value} value={value} className="item" disabled={off} onFocus={() => see(value)} onPointerEnter={() => see(value)}>
      <span className="tick"><DropdownMenu.ItemIndicator><Check size={14} strokeWidth={2.5} /></DropdownMenu.ItemIndicator></span>
      {text}
    </DropdownMenu.RadioItem>
  );
  const all = Object.keys(BIG) as Big[], can = card.can ?? [];
  return (
    <DropdownMenu.Root open onOpenChange={(open) => { if (!open) close(); }}>
      <DropdownMenu.Trigger className="effect-anchor" tabIndex={-1} aria-hidden />
      <DropdownMenu.Portal>
        <DropdownMenu.Content className="menu effect-menu" align="start" side="top" sideOffset={8} collisionPadding={12} onCloseAutoFocus={(e) => e.preventDefault()} aria-label={tr(`Effect of round ${card.round}`, `Efeito do round ${card.round}`)}>
          <DropdownMenu.RadioGroup value={chosen === undefined ? "auto" : chosen ?? "none"} onValueChange={(v) => choose(v === "auto" ? undefined : v === "none" ? null : v as Big)}>
            {item("auto", tr("Automatic", "Automático"))}
            {item("none", tr("None", "Nenhum"))}
            <DropdownMenu.Separator className="line" />
            {all.filter((b) => can.includes(b)).map((b) => item(b, BIG[b]))}
            {all.some((b) => !can.includes(b)) && <DropdownMenu.Label>{tr("Not in this round", "Não cabem neste round")}</DropdownMenu.Label>}
            {all.filter((b) => !can.includes(b)).map((b) => item(b, BIG[b], true))}
          </DropdownMenu.RadioGroup>
          <figure>
            {seen ? <img key={seen} src={PREVIEWS[`./effects/${seen}.webp`]} width={320} height={180} alt="" /> : <span className="blank" />}
            <figcaption>
              <strong>{seen ? BIG[seen] : preview === "auto" ? tr("Automatic", "Automático") : tr("No effect", "Sem efeito")}</strong>
              <span>{seen ? about(seen) : preview === "auto" ? tr("Let the app choose for this round.", "Deixe o app escolher para este round.") : tr("Skip the big effect for this round.", "Pule o efeito grande deste round.")}</span>
              {seen && !can.includes(seen) && <small>{ABOUT[seen][1]}.</small>}
            </figcaption>
          </figure>
        </DropdownMenu.Content>
      </DropdownMenu.Portal>
    </DropdownMenu.Root>
  );
}

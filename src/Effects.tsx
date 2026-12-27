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

/** Manual choices are available on every round. */
const ABOUT: Record<Big, string> = {
  death: tr("Replay the kills from each victim's point of view", "Reveja as kills do ponto de vista de cada vítima"),
  path: tr("From in front of the victim to your eyes", "Da frente da vítima até os seus olhos"),
  freeze: tr("Freeze the last kill and show the round highlight", "Congele a última kill e mostre o destaque do round"),
  dive: tr("From high over the map into your eyes", "Do alto do mapa até os seus olhos"),
  travel: tr("Beside you as you move, before the first kill", "Ao seu lado enquanto você anda, antes da primeira kill"),
  dolly: tr("The background stretches, before the first kill", "O fundo se estica, antes da primeira kill"),
  xray: tr("The enemy behind the wall, before your shot", "O inimigo atrás da parede, antes do seu tiro"),
  orbit: tr("Around you, with time almost stopped, at the last kill", "Em volta de você, com o tempo quase parado, na última kill"),
  bullet: tr("The kill again, following the bullet", "A kill de novo, seguindo a bala"),
  angle: tr("The kill again, from outside", "A kill de novo, vista de fora"),
  enemy: tr("Replay the kill from the enemy’s point of view", "Reveja a kill do ponto de vista do inimigo"),
  split: tr("You and the enemy side by side, at the last kill", "Você e o inimigo lado a lado, na última kill"),
};
export const about = (big: Big) => ABOUT[big];

const PREVIEWS = import.meta.glob<string>("./effects/*.webp", { eager: true, query: "?url", import: "default" });

/** The big effect of one round, with a preview of the one under the mouse or the focus. `chosen`: undefined = the app chooses. */
export function EffectMenu({ card, chosen, choose, close }: { card: Card; chosen?: Big | null; choose: (big?: Big | null) => void; close: () => void }) {
  const [preview, see] = useState<Big | "auto" | "none">(chosen === undefined ? "auto" : chosen ?? "none");
  const seen = preview === "auto" ? (chosen === undefined ? card.big : null) : preview === "none" ? null : preview;
  const item = (value: Big | "auto" | "none", text: string) => (
    <DropdownMenu.RadioItem key={value} value={value} className="item" onFocus={() => see(value)} onPointerEnter={() => see(value)}>
      <span className="tick"><DropdownMenu.ItemIndicator><Check size={14} strokeWidth={2.5} /></DropdownMenu.ItemIndicator></span>
      {text}
    </DropdownMenu.RadioItem>
  );
  const all = Object.keys(BIG) as Big[];
  return (
    <DropdownMenu.Root open onOpenChange={(open) => { if (!open) close(); }}>
      <DropdownMenu.Trigger className="effect-anchor" tabIndex={-1} aria-hidden />
      <DropdownMenu.Portal>
        <DropdownMenu.Content className="menu effect-menu" align="start" side="top" sideOffset={8} collisionPadding={12} onCloseAutoFocus={(e) => e.preventDefault()} aria-label={tr(`Effect of round ${card.round}`, `Efeito do round ${card.round}`)}>
          <DropdownMenu.RadioGroup value={chosen === undefined ? "auto" : chosen ?? "none"} onValueChange={(v) => choose(v === "auto" ? undefined : v === "none" ? null : v as Big)}>
            {item("auto", tr("Automatic", "Automático"))}
            {item("none", tr("None", "Nenhum"))}
            <DropdownMenu.Separator className="line" />
            {all.map((b) => item(b, BIG[b]))}
          </DropdownMenu.RadioGroup>
          <figure>
            {seen ? <img key={seen} src={PREVIEWS[`./effects/${seen}.webp`]} width={320} height={180} alt="" /> : <span className="blank" />}
            <figcaption>
              <strong>{seen ? BIG[seen] : preview === "auto" ? tr("Automatic", "Automático") : tr("No effect", "Sem efeito")}</strong>
              <span>{seen ? about(seen) : preview === "auto" ? tr("Let the app choose for this round.", "Deixe o app escolher para este round.") : tr("Skip the big effect for this round.", "Pule o efeito grande deste round.")}</span>
            </figcaption>
          </figure>
        </DropdownMenu.Content>
      </DropdownMenu.Portal>
    </DropdownMenu.Root>
  );
}

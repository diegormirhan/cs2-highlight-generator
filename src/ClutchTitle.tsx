import { Shuffle } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { tr } from "./i18n";
import { Group } from "./ui";

/** The ways the "1xN" comes in, by the id the engine knows. A new one needs its preview in `titles` and a line here. */
const TITLES: Record<string, string> = {
  storm: tr("Lightning", "Raio"),
  shatter: tr("Shatter", "Estilhaço"),
  plasma: "Plasma",
  wire: tr("Electric edge", "Borda elétrica"),
  waves: tr("Waves", "Ondas"),
  count: tr("Count", "Contagem"),
  slice: tr("Slice", "Corte"),
  negative: tr("Negative", "Negativo"),
  street: tr("On the map", "Preso no mapa"),
  echo: tr("Echo", "Eco"),
  impact: tr("Impact", "Impacto"),
};
const PLASMA = [
  ["plasma", tr("Cyan","Ciano"), "#22d6ff"],
  ["plasma_violet", tr("Violet","Violeta"), "#c47aff"],
  ["plasma_gold", tr("Amber","Âmbar"), "#ffaf32"],
];
const PREVIEWS = import.meta.glob<string>("./titles/*.webp", { eager: true, query: "?url", import: "default" });

/** The first picture of a preview, which starts with the letters in place: a list where everything moves is hard to choose from. */
function Still({ src }: { src: string }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  useEffect(() => {
    const img = new Image();
    img.onload = () => canvas.current?.getContext("2d")?.drawImage(img, 0, 0, 320, 180);
    img.src = src;
    return () => { img.onload = null; };
  }, [src]);
  return <canvas width={320} height={180} ref={canvas} aria-hidden />;
}

/** Chooses the 1xN before the video is made. `clutches`: the ones this video has; undefined outside of a match. */
export function ClutchTitle({ value, set, clutches }: { value: string; set: (id: string) => void; clutches?: { round: number; against: number }[] }) {
  const [over, see] = useState("");
  const plasma = PLASMA.some(([id]) => id === value);
  const chosen = plasma ? "plasma" : Object.hasOwn(TITLES, value) ? value : "auto";
  const where = clutches?.map((c) => `1x${c.against} ${tr("in round", "no round")} ${c.round}`).join(", ");
  return <Group title={tr("1xN title", "Título 1xN")} note={clutches && (where ? tr(`In this video: ${where}.`, `Neste vídeo: ${where}.`) : tr("This video has no 1xN. The choice stays for the next ones.", "Este vídeo não tem 1xN. Sua escolha vale para os próximos."))}>
    <div className="titles" role="radiogroup" aria-label={tr("1xN title", "Título 1xN")}>
      <button type="button" role="radio" aria-checked={chosen === "auto"} onClick={() => set("auto")}>
        <span className="any"><Shuffle size={22} aria-hidden /></span>
        <strong>{tr("Take turns", "Alternar")}</strong>
      </button>
      {Object.entries(TITLES).map(([id, name]) => {
        const style = id === "plasma" && plasma ? value : id;
        const src = PREVIEWS[`./titles/${style}.webp`];
        return <button key={id} type="button" role="radio" aria-checked={chosen === id} onClick={() => set(style)}
          onPointerEnter={() => see(id)} onPointerLeave={() => see("")} onFocus={() => see(id)} onBlur={() => see("")}>
          {over === id ? <img src={src} width={320} height={180} alt="" /> : <Still src={src} />}
          <strong>{name}</strong>
        </button>;
      })}
    </div>
    {plasma && <div className="plasma-colors">
      <span>{tr("Plasma color","Cor do plasma")}</span>
      <div className="swatches" role="radiogroup" aria-label={tr("Plasma color","Cor do plasma")}>
        {PLASMA.map(([id,label,background]) => <button key={id} type="button" role="radio" aria-label={label} title={label}
          aria-checked={value === id} style={{background}} onClick={() => set(id)}/>)}
      </div>
    </div>}
  </Group>;
}

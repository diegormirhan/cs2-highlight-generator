import { useEffect, useRef } from "react";

const skies: Record<string, [number[], number[]]> = {
  sunset: [[139, 83, 139], [255, 174, 85]],
  storm: [[36, 46, 65], [134, 148, 159]],
  night: [[6, 11, 32], [32, 55, 96]],
  blue: [[26, 104, 222], [127, 206, 255]],
};

// A single fixed outdoor shot keeps the options comparable, without starting CS2.
export function Look({ filter, sky, weather }: { filter?: string; sky?: string; weather?: string }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  useEffect(() => {
    const ctx = canvas.current!.getContext("2d");
    if (!ctx) return;
    const image = new Image();
    image.onload = () => {
      ctx.drawImage(image, 0, 0, 240, 144);
      const frame = ctx.getImageData(0, 0, 240, 144);
      const d = frame.data;
      for (let i = 0; i < d.length; i += 4) {
        const r = d[i], g = d[i+1], b = d[i+2];
        const y = Math.floor(i / 960);
        const l = .299*r + .587*g + .114*b;
        if (sky && skies[sky] && b > r + 10 && b > g && y < 82) {
          const [top, bottom] = skies[sky];
          for (let c = 0; c < 3; c++) d[i+c] = top[c] + (bottom[c]-top[c]) * y / 82 + (b-g) * .15;
        } else if (sky === "night") {
          d[i] *= .38; d[i+1] *= .44; d[i+2] *= .68;
        } else if (sky === "storm" || weather === "rain") {
          d[i] *= .69; d[i+1] *= .75; d[i+2] *= .86;
        } else if (sky === "sunset") {
          d[i] *= 1.06; d[i+1] *= .87; d[i+2] *= .72;
        } else if (filter === "noir") {
          d[i] = d[i+1] = d[i+2] = (l - 128) * 1.32 + 128;
        } else if (filter === "warm" || filter === "cold" || filter === "cinema") {
          const tone = filter === "cinema" ? (l - 128) / 128 : filter === "warm" ? 1 : -1;
          d[i] += 16 * tone; d[i+2] -= 20 * tone;
          if (filter === "cinema") for (let c = 0; c < 3; c++) d[i+c] = (d[i+c] - 128) * 1.18 + 128;
        }
      }
      ctx.putImageData(frame, 0, 0);
    };
    image.src = new URL("./maps/mirage.webp", import.meta.url).href;
    return () => { image.onload = null; };
  }, [filter, sky, weather]);
  return <span aria-hidden className={"look " + (weather || "")}><canvas ref={canvas} width={240} height={144} /></span>;
}

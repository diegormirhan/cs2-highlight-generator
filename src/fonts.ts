// YouTube titles are plain text: their "fonts" are other Unicode characters that look like styled letters.
import { tr } from "./i18n";

const LATIN = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz", DIGITS = "0123456789";

/** Styled letters starting at `letters` (and digits at `digits`), in alphabet order. */
const from = (letters: number, digits = 0, odd: Record<string, string> = {}) => {
  const map: Record<string, string> = {};
  [...LATIN].forEach((c, i) => { map[c] = odd[c] ?? String.fromCodePoint(letters + i); });
  if (digits) [...DIGITS].forEach((c, i) => { map[c] = String.fromCodePoint(digits + i); });
  return map;
};
const spelled = (upper: string, lower = upper) => Object.fromEntries([...upper, ...lower].map((c, i) => [LATIN[i], c]));

/** The names are ids too: `fontName` is what a person reads. */
export const FONTS: Record<string, Record<string, string>> = {
  Normal: {},
  Bold: from(0x1d5d4, 0x1d7ec),
  Italic: from(0x1d608),
  "Bold italic": from(0x1d63c, 0x1d7ec),
  Serif: from(0x1d400, 0x1d7ce),
  "Serif italic": from(0x1d468, 0x1d7ce),
  Script: from(0x1d4d0),
  Gothic: from(0x1d56c),
  Outline: from(0x1d538, 0x1d7d8, { C: "ℂ", H: "ℍ", N: "ℕ", P: "ℙ", Q: "ℚ", R: "ℝ", Z: "ℤ" }),
  Typewriter: from(0x1d670, 0x1d7f6),
  "Small caps": spelled(LATIN.slice(0, 26), "ᴀʙᴄᴅᴇꜰɢʜɪᴊᴋʟᴍɴᴏᴘǫʀꜱᴛᴜᴠᴡxʏᴢ"),
  Squared: spelled([...LATIN.slice(0, 26)].map((_, i) => String.fromCodePoint(0x1f130 + i)).join("")),
};
const PT: Record<string, string> = {
  Bold: "Negrito", Italic: "Itálico", "Bold italic": "Negrito itálico", Serif: "Serifada", "Serif italic": "Serifada itálica", Script: "Cursiva", Gothic: "Gótica",
  Outline: "Vazada", Typewriter: "Máquina", "Small caps": "Versalete", Squared: "Quadrada",
};
export const fontName = (font: string) => tr(font, PT[font] ?? font);

const PLAIN = new Map(Object.values(FONTS).flatMap((f) => Object.entries(f).map(([plain, styled]) => [styled, plain] as const)));

export const styled = (text: string, font: string) =>
  [...text].map((c) => PLAIN.get(c) ?? c).map((c) => FONTS[font][c] ?? c).join("");

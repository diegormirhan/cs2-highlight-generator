import { invoke } from "@tauri-apps/api/core";

/** Known before anything is drawn. Changing it in the settings loads the page again. */
const language = await invoke<"en" | "pt">("language");

export const locale = language === "pt" ? "pt-BR" : "en-US";
document.documentElement.lang = locale;

/** Every text of the interface is written in both languages, side by side. */
export const tr = <T,>(en: T, pt: T): T => (language === "pt" ? pt : en);

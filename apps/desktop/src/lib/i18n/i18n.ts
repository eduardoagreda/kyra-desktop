// Which language the interface is in, and its texts. Pure: the reactive language lives in `language.svelte.ts`.

import type { LanguageChoice } from "../platform/protocol";
import { en, es, type MessageKey } from "./messages";

export type Lang = "en" | "es";

const TEXTS: Record<Lang, Record<MessageKey, string>> = { en, es };

/** The language chosen in Settings, or else the first of the system's that Kyra has; English when none. */
export function resolveLanguage(choice: LanguageChoice, system: readonly string[]): Lang {
  if (choice !== "system") return choice;
  for (const tag of system) {
    const base = tag.toLowerCase().split("-")[0];
    if (base === "es" || base === "en") return base;
  }
  return "en";
}

/** The text of `key` in `lang`, with each `{name}` replaced by its value; a value not given stays as written. */
export function translate(lang: Lang, key: MessageKey, values: Record<string, string | number> = {}): string {
  return TEXTS[lang][key].replace(/\{(\w+)\}/g, (whole, name: string) => (name in values ? String(values[name]) : whole));
}

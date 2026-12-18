// The language on screen. A component that shows `t(...)` is drawn again when it changes.

import type { LanguageChoice } from "../platform/protocol";
import { resolveLanguage, translate, type Lang } from "./i18n";
import type { MessageKey } from "./messages";

const current = $state<{ lang: Lang }>({ lang: resolveLanguage("system", systemLanguages()) });

function systemLanguages(): readonly string[] {
  return typeof navigator === "undefined" ? [] : navigator.languages;
}

/** Applies the choice saved in Settings. */
export function setLanguage(choice: LanguageChoice): void {
  current.lang = resolveLanguage(choice, systemLanguages());
}

export const language = (): Lang => current.lang;

export const t = (key: MessageKey, values?: Record<string, string | number>): string => translate(current.lang, key, values);

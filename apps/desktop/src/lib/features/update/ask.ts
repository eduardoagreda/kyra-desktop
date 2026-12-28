// What is typed into an agent's lane to ask it to save what it learned. Pure.

import { t } from "../../i18n/language.svelte";

/** The Enter goes this long after the text: sent together, an agent can take it for a newline of a paste. */
export const ASK_ENTER_MS = 150;

/** One line: a newline would send the request early, and any other control character is a key to the agent. */
const oneLine = (text: string) => text.replace(/[\x00-\x20\x7f-\x9f\u2028\u2029]+/g, " ").trim();

/** The two inputs of a request: the text on one line, the default when there is none, and then Enter. */
export function askBytes(text: string): Uint8Array[] {
  return [new TextEncoder().encode(oneLine(text) || t("update.saveRequest")), Uint8Array.of(0x0d)];
}

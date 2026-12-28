// The first drawing of a window, told to Rust: a new version that never says it is taken out again, and the
// version put back learns what was undone.

import type { ReviewTimers } from "../review/review";
import type { Undone } from "../../platform/tauri";
import { t } from "../../i18n/language.svelte";
import type { MessageKey } from "../../i18n/messages";

export const OPENED_RETRY_MS = 2000;
/** Together, the minute a new version has to open. */
export const OPENED_TRIES = 30;

export type OpenedDeps = {
  /** Lists the lanes: a version whose service does not answer has not opened well. */
  list: () => Promise<unknown>;
  /** Resolves once what there is to show is on screen. */
  drawn: () => Promise<void>;
  opened: () => Promise<Undone | null>;
  undone: (undone: Undone) => void;
  timers: ReviewTimers;
};

export async function sayOpened(deps: OpenedDeps): Promise<void> {
  for (let attempt = 1; ; attempt++) {
    try {
      await deps.list();
      break;
    } catch (cause) {
      console.error("session_list failed", cause);
      if (attempt >= OPENED_TRIES) return;
      await new Promise<void>((resolve) => deps.timers.setTimer(() => resolve(), OPENED_RETRY_MS));
    }
  }
  try {
    await deps.drawn();
    const undone = await deps.opened();
    if (undone) deps.undone(undone);
  } catch (cause) {
    console.error("update_opened failed", cause);
  }
}

const REASONS: Record<string, MessageKey> = {
  "did-not-open": "update.undone.didNotOpen",
  "not-put-in-place": "update.undone.notInstalled",
};

export function undoneMessage({ version, reason }: Undone): string {
  if (reason === "state-not-restored") return t("update.undone.keptCopies", { version });
  const known = REASONS[reason];
  return t("update.undone", { version, reason: known ? t(known) : reason });
}

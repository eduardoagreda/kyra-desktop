// The first drawing of a window, told to Rust: a new version that never says it is taken out again, and the
// version put back learns what was undone.

// The same clock the review takes; nothing here is of the review.
import type { ReviewTimers as Timers } from "../review/review";
import type { Undone } from "../../platform/tauri";
import { t } from "../../i18n/language.svelte";
import type { MessageKey } from "../../i18n/messages";

export const OPENED_RETRY_MS = 2000;
/** The tries at listing the lanes. With a wait between one and the next, 30 waits: the minute a new version has to
 * open. After the last one fails, nothing is said. */
export const OPENED_TRIES = 31;

export type OpenedDeps = {
  /** Lists the lanes: a version whose service does not answer has not opened well. */
  list: () => Promise<unknown>;
  /** Resolves once what there is to show is on screen. */
  drawn: () => Promise<void>;
  opened: () => Promise<Undone | null>;
  undone: (undone: Undone) => void;
  timers: Timers;
};

export async function sayOpened(deps: OpenedDeps): Promise<void> {
  for (let attempt = 1; ; attempt++) {
    try {
      await deps.list();
      break;
    } catch (cause) {
      console.error("the lanes could not be listed", cause);
      if (attempt >= OPENED_TRIES) return;
      await new Promise<void>((resolve) => deps.timers.setTimer(() => resolve(), OPENED_RETRY_MS));
    }
  }
  try {
    await deps.drawn();
  } catch (cause) {
    // A version that cannot draw its window has not opened.
    console.error("the window was not drawn", cause);
    return;
  }
  try {
    const undone = await deps.opened();
    if (undone) deps.undone(undone);
  } catch (cause) {
    console.error("update_opened failed", cause);
  }
}

/** Kyra's start around saying it opened. That is said only once all of `before` went well; `then` runs whatever
 * became of either, each step by itself. */
export async function afterOpening(before: Promise<unknown>[], say: () => Promise<void>, then: (() => unknown)[]): Promise<void> {
  try {
    await Promise.all(before);
    await say();
  } catch (cause) {
    console.error("saying that Kyra opened did not end well", cause);
    await Promise.allSettled(before);
  }
  for (const step of then) void Promise.resolve().then(step).catch((cause) => console.error("a start step failed", cause));
}

const REASONS = new Map<string, MessageKey>([
  ["did-not-open", "update.undone.didNotOpen"],
  ["not-put-in-place", "update.undone.notInstalled"],
]);

export function undoneMessage({ version, reason }: Undone): string {
  if (reason === "state-not-restored") return t("update.undone.keptCopies", { version });
  const known = REASONS.get(reason);
  return t("update.undone", { version, reason: known ? t(known) : reason });
}

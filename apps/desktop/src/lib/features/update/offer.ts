// A version newer than the running one stays pending while the app runs; its dialog is a notice, opened by itself once
// per version. Pure.

import type { Offer } from "../../platform/protocol";

export type { Offer };

/** How long after a look that ended well Kyra does not look again by itself. */
export const LOOK_AGAIN_MS = 60 * 60 * 1000;

/** The waits before asking again when Kyra's own check failed; after the last one the next moment to look is waited for. */
export const CHECK_RETRY_MS = [60_000, 5 * 60_000, 30 * 60_000];

/** Whether to open the dialog. `announced` is the last version whose dialog was closed; `asked`, that the person asked
 * to see it. */
export function onOffer(offer: Offer | null, announced: string | null, asked: boolean): { show: boolean } {
  return { show: offer !== null && (asked || offer.version !== announced) };
}

/** What closing the dialog saves: this version does not open it by itself again. */
export function announce(offer: Offer): { announcedVersion: string } {
  return { announcedVersion: offer.version };
}

/** `offer`, unless it is a pre-release and they are not wanted: the choice may change after it was asked for. */
export function wanted(offer: Offer | null, prereleases: boolean): Offer | null {
  return offer !== null && !prereleases && offer.version.split("+")[0].includes("-") ? null : offer;
}

/** The dialog is never over another one: it waits for them all, "What's new" first. */
export function mayShowOffer(others: { news: boolean; settings: boolean; quit: boolean; close: boolean; restart: boolean }): boolean {
  return !Object.values(others).some(Boolean);
}

/** Whether Settings may open, from the menu or from the mark of a pending version: not over a question. */
export function mayOpenSettings(questions: { quit: boolean; close: boolean; restart: boolean }): boolean {
  return !Object.values(questions).some(Boolean);
}

/** Where a check asked from Settings is: not asked, running, answered, or failed. */
export type Check = "none" | "checking" | "done" | { reason: string };

export type CheckStatus =
  | { say: "nothing" }
  | { say: "available"; version: string }
  | { say: "upToDate" }
  | { say: "failed"; reason: string };

/** What Settings says of new versions: a pending one however the check ended, else the answer of the check. */
export function checkStatus(check: Check, pending: string | null): CheckStatus {
  if (check === "checking") return { say: "nothing" };
  if (pending !== null) return { say: "available", version: pending };
  if (check === "none") return { say: "nothing" };
  return check === "done" ? { say: "upToDate" } : { say: "failed", reason: check.reason };
}

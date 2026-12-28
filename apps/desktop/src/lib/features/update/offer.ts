// A version newer than the running one stays pending while the app runs; its dialog is a notice, opened by itself once
// per version. Pure.

import type { Offer } from "../../platform/protocol";

export type { Offer };

/** How often Kyra asks again while it stays open. */
export const CHECK_EVERY_MS = 24 * 60 * 60 * 1000;

/** Whether to open the dialog. `announced` is the last version whose dialog was closed; `asked`, that the person asked
 * to see it. */
export function onOffer(offer: Offer | null, announced: string | null, asked: boolean): { show: boolean } {
  return { show: offer !== null && (asked || offer.version !== announced) };
}

/** What closing the dialog saves: this version does not open it by itself again. */
export function announce(offer: Offer): { announcedVersion: string } {
  return { announcedVersion: offer.version };
}

/** The dialog is never over another one: it waits for them all, "What's new" first. */
export function mayShowOffer(others: { news: boolean; settings: boolean; quit: boolean; close: boolean; restart: boolean }): boolean {
  return !Object.values(others).some(Boolean);
}

/** Whether Settings may open, from the menu or from the mark of a pending version: not over a question. */
export function mayOpenSettings(questions: { quit: boolean; close: boolean; restart: boolean }): boolean {
  return !Object.values(questions).some(Boolean);
}

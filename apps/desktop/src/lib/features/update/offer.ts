// When the dialog that offers a new version shows. Pure.

import type { Offer } from "../../platform/protocol";

export type { Offer };

/** How often Kyra asks again while it stays open. */
export const CHECK_EVERY_MS = 24 * 60 * 60 * 1000;

/** `skipped` is the version put off with "Later"; `asked`, that the person asked from Settings. */
export function onOffer(offer: Offer | null, skipped: string | null, asked: boolean): { show: boolean } {
  return { show: offer !== null && (asked || offer.version !== skipped) };
}

/** What "Later" saves: this version is not offered again by itself. */
export function later(offer: Offer): { skippedVersion: string } {
  return { skippedVersion: offer.version };
}

/** The offer is never over another dialog: it waits for them all, "What's new" first. */
export function mayShowOffer(others: { news: boolean; settings: boolean; quit: boolean; close: boolean; restart: boolean }): boolean {
  return !Object.values(others).some(Boolean);
}

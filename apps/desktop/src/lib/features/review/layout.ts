// How the review and the terminal share the window: which layout is in use, how far each divider may go, and which
// pane "One at a time" shows. Pure.

import type { ReviewLayout } from "../../platform/protocol";

/** Under this width of the review area, "One at a time" is used until there is room. */
export const NARROW_PX = 900;

/**
 * Eight rows of the tallest line height the terminal has (17 px) and the 4 px around them in Terminal.svelte.
 * Below this a program in the terminal has too few rows to draw itself.
 */
export const MIN_STRIP_PX = 8 * 17 + 2 * 4;

/** The document's share of the review's width: neither pane is ever dragged out of sight. */
export const MIN_SHARE = 0.2;
export const MAX_SHARE = 0.8;

/** One press of an arrow key on a divider: 2 % of the width, or 16 px of the height. */
export const SHARE_STEP = 0.02;
export const STRIP_STEP_PX = 16;

/** A width that is not measured yet (0) never makes the layout narrow. */
export function effectiveLayout(preferred: ReviewLayout, areaWidth: number): ReviewLayout {
  return areaWidth > 0 && areaWidth < NARROW_PX ? "one-at-a-time" : preferred;
}

const between = (value: number, low: number, high: number) => Math.min(high, Math.max(low, value));

/** The strip's height: at least 8 rows, and at most half the area; where the area is too short for both, the rows win. */
const clampStrip = (px: number, areaHeight: number) => Math.max(MIN_STRIP_PX, Math.min(px, Math.floor(areaHeight / 2)));

const clampShare = (share: number, fallback: number) =>
  Number.isFinite(share) ? between(share, MIN_SHARE, MAX_SHARE) : fallback;

/** `areaHeight` is the height of the review and the terminal together; 0 while it is not measured. */
export function clampSizes<T extends { docsShare: number; terminalStripPx: number }>(sizes: T, areaHeight: number): T {
  const strip = areaHeight > 0 ? clampStrip(sizes.terminalStripPx, areaHeight) : sizes.terminalStripPx;
  return { ...sizes, docsShare: clampShare(sizes.docsShare, 0.45), terminalStripPx: strip };
}

/** The share of the document for a pointer at `x`: what is to the right of it. */
export const shareAt = (x: number, box: { left: number; width: number }): number =>
  clampShare(1 - (x - box.left) / box.width, 0.45);

/** The strip's height for a pointer at `y`: what is under it. */
export const stripAt = (y: number, box: { top: number; height: number }): number =>
  clampStrip(box.top + box.height - y, box.height);

/** Left makes the document wider, right narrower; null for any other key. */
export function stepShare(share: number, key: string): number | null {
  if (key === "ArrowLeft") return clampShare(share + SHARE_STEP, share);
  if (key === "ArrowRight") return clampShare(share - SHARE_STEP, share);
  return null;
}

/** Up makes the strip taller, down shorter; null for any other key. */
export function stepStrip(px: number, key: string, areaHeight: number): number | null {
  if (key === "ArrowUp") return clampStrip(px + STRIP_STEP_PX, areaHeight);
  if (key === "ArrowDown") return clampStrip(px - STRIP_STEP_PX, areaHeight);
  return null;
}

/** What "One at a time" takes turns to show. */
export type Pane = "terminal" | "code" | "docs";

/** In the order of the switch. Without changes there is no code pane. */
export const panesOf = ({ hasCode }: { hasCode: boolean }): Pane[] =>
  hasCode ? ["terminal", "code", "docs"] : ["terminal", "docs"];

/** The terminal unless the user picked another pane that is still there. */
export const shownPane = (chosen: Pane | undefined, available: Pane[]): Pane =>
  chosen !== undefined && available.includes(chosen) ? chosen : "terminal";

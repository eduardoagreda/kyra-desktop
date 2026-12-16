// How the code pane keeps its place and how wide its lines are. No DOM beyond an element's `scrollTop`.

import type { Line } from "../../platform/review";
import { keepPlace, ROW_PX } from "./window";

/** Columns between tab stops. */
export const TAB = 4;

/**
 * Keeps a pane and the review's `scrollTop` in step: `report` gets only what the review doesn't know. One for each
 * file on screen, whose pane starts at the top.
 */
export function createPosition(report: (scrollTop: number) => void) {
  /** The place the review has. */
  let known = 0;

  function scrolled(scrollTop: number) {
    // Over the top it bounces.
    const top = Math.max(0, scrollTop);
    if (top === known) return;
    known = top;
    report(top);
  }

  return {
    scrolled,

    /**
     * Call it once the new rows are laid out, with where the pane was `before` that. It moves by as much as the review
     * did, so a scroll that was not told yet isn't lost; when the pane can't get there, the review hears where it is.
     */
    move(pane: { scrollTop: number }, before: number, wanted: number) {
      const shift = wanted - known;
      known = wanted;
      if (shift !== 0) pane.scrollTop = before + shift;
      scrolled(pane.scrollTop);
    },
  };
}

/** A change jumped to and where that left the pane. Near the end of a file it can't be at the top. */
export type Jump = { row: number; top: number };

/** The row that previous and next count from. */
export const changeAt = (top: number, jump: Jump | null): number =>
  jump?.top === top ? jump.row : Math.floor(top / ROW_PX);

const isChange = (line: Line | undefined) => line?.kind === "add" || line?.kind === "del";

/**
 * `jump` once `before` became `after` and the pane went from `oldTop` to `top`; null when the user had scrolled away
 * from it or the change is gone.
 */
export function jumpAfter(jump: Jump | null, before: Line[], after: Line[], oldTop: number, top: number): Jump | null {
  if (jump?.top !== oldTop) return null;
  let row = keepPlace(before, after, jump.row * ROW_PX) / ROW_PX;
  if (!isChange(after[row])) return null;
  while (isChange(after[row - 1])) row--;
  return { row, top };
}

const NOT_ONE_COLUMN = /[^\x20-\x7e]/;

function width(text: string): number {
  if (!NOT_ONE_COLUMN.test(text)) return text.length;
  let column = 0;
  for (const char of text) {
    if (char === "\t") column += TAB - (column % TAB);
    // From here on most letters take two columns. One too many only leaves some space to the right.
    else column += char >= "ᄀ" ? 2 : 1;
  }
  return column;
}

/** Columns of the widest line. Only some lines are drawn, so the pane can't measure it. */
export const columns = (lines: Line[]): number => lines.reduce((widest, line) => Math.max(widest, width(line.text)), 0);

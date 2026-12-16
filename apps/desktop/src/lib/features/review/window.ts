// Which rows of a long file are drawn, where its changes are and how it keeps its place. Pure, no DOM.

import type { Line } from "../../platform/review";

/** Height of one line of code. */
export const ROW_PX = 18;

/** The rows to draw, `to` excluded: those on screen and `overscan` more on each side. */
export function visibleRows(
  total: number,
  scrollTop: number,
  height: number,
  overscan = 20,
): { from: number; to: number } {
  const top = Math.max(0, Math.min(scrollTop, total * ROW_PX - height));
  return {
    from: Math.max(0, Math.floor(top / ROW_PX) - overscan),
    to: Math.min(total, Math.ceil((top + height) / ROW_PX) + overscan),
  };
}

const isChange = (line: Line | undefined) => line?.kind === "add" || line?.kind === "del";

/** First row of each run of added and removed lines. */
export function changeStarts(lines: Line[]): number[] {
  const starts: number[] = [];
  lines.forEach((line, row) => {
    if (isChange(line) && !isChange(lines[row - 1])) starts.push(row);
  });
  return starts;
}

export function nextChange(starts: number[], row: number): number | null {
  return starts.find((start) => start > row) ?? null;
}

export function previousChange(starts: number[], row: number): number | null {
  return starts.findLast((start) => start < row) ?? null;
}

const sameText = (a: Line, b: Line) => a.text === b.text && (a.kind === "gap") === (b.kind === "gap");

/** The line number on disk at `row`; a removed line or a gap has that of the line above. */
function numberAt(lines: Line[], row: number): number {
  for (; row >= 0; row--) {
    const number = lines[row].new;
    if (number !== null) return number;
  }
  return 0;
}

/**
 * Where to scroll so the first visible line stays put when `before` becomes `after`.
 *
 * What is equal at both ends of the file is the same lines, so a blank line or a `}` there can't be taken for
 * another. Only between the two ends is the line looked for by its text, the nearest to its old number.
 */
export function keepPlace(before: Line[], after: Line[], scrollTop: number): number {
  if (before.length === 0 || after.length === 0) return 0;
  const top = Math.max(0, Math.min(scrollTop, before.length * ROW_PX - 1));
  const row = Math.floor(top / ROW_PX);
  const at = (newRow: number) => newRow * ROW_PX + (top - row * ROW_PX);

  const shorter = Math.min(before.length, after.length);
  let head = 0;
  while (head < shorter && sameText(before[head], after[head])) head++;
  if (row < head) return at(row);
  let tail = 0;
  while (tail < shorter - head && sameText(before[before.length - 1 - tail], after[after.length - 1 - tail])) tail++;
  if (row >= before.length - tail) return at(row + after.length - before.length);

  const end = after.length - tail;
  const wanted = numberAt(before, row);
  let number = numberAt(after, head - 1);
  let found = { row: Math.min(row, end, after.length - 1), distance: Infinity };
  for (let candidate = head; candidate < end; candidate++) {
    number = after[candidate].new ?? number;
    const distance = Math.abs(number - wanted);
    if (distance < found.distance && sameText(after[candidate], before[row])) found = { row: candidate, distance };
  }
  return at(found.row);
}

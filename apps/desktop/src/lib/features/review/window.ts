// Which rows of a long file are drawn, where its changes are and how it keeps its place. Pure, no DOM.

import type { Line } from "../../platform/review";

/** Height of one line of code. */
export const ROW_PX = 18;

/** The rows of `rowPx` to draw, `to` excluded: those on screen and `overscan` more on each side. */
export function visibleRows(
  total: number,
  scrollTop: number,
  height: number,
  overscan = 20,
  rowPx = ROW_PX,
): { from: number; to: number } {
  const top = Math.max(0, Math.min(scrollTop, total * rowPx - height));
  return {
    from: Math.max(0, Math.floor(top / rowPx) - overscan),
    to: Math.min(total, Math.ceil((top + height) / rowPx) + overscan),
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

type Pair = { old: number; new: number; previous?: Pair };

/** Rows from `start` to `end` whose text appears once among them. Gaps are all alike and never count. */
function uniqueRows(lines: Line[], start: number, end: number): Map<string, number> {
  const rows = new Map<string, number>();
  const repeated = new Set<string>();
  for (let row = start; row < end; row++) {
    const { kind, text } = lines[row];
    if (kind === "gap" || repeated.has(text)) continue;
    if (rows.delete(text)) repeated.add(text);
    else rows.set(text, row);
  }
  return rows;
}

/** The longest series of pairs in which both rows grow, its last pair first. `pairs` come by old row. */
function inOrder(pairs: Pair[]): Pair | undefined {
  // The pair with the lowest new row that ends a series of each length.
  const ends: Pair[] = [];
  for (const pair of pairs) {
    let [low, high] = [0, ends.length];
    while (low < high) {
      const middle = (low + high) >> 1;
      if (ends[middle].new < pair.new) low = middle + 1;
      else high = middle;
    }
    pair.previous = ends[low - 1];
    ends[low] = pair;
  }
  return ends.at(-1);
}

/** Each round needs lines that only the one before told apart; real files take a few. */
const MAX_ROUNDS = 32;

/**
 * The row in `after` of the line at `row` in `before`: a patience diff that only follows the part `row` is in.
 * Equal lines at both ends of the part are pairs, and so are the lines that appear once on each side; the nearest
 * pairs around `row` are the next part. Text that repeats is never guessed at.
 *
 * A line with no pair goes by the nearest one that has it, at the same distance. On a tie that is the one below,
 * which is on screen.
 */
function rowAfter(before: Line[], after: Line[], row: number): number {
  let [oldStart, oldEnd, newStart, newEnd] = [0, before.length, 0, after.length];
  for (let round = 0; round < MAX_ROUNDS; round++) {
    while (oldStart < oldEnd && newStart < newEnd && sameText(before[oldStart], after[newStart])) {
      if (oldStart === row) return newStart;
      oldStart++;
      newStart++;
    }
    while (oldStart < oldEnd && newStart < newEnd && sameText(before[oldEnd - 1], after[newEnd - 1])) {
      oldEnd--;
      newEnd--;
      if (oldEnd === row) return newEnd;
    }
    const now = uniqueRows(after, newStart, newEnd);
    const pairs: Pair[] = [];
    for (const [text, old] of uniqueRows(before, oldStart, oldEnd)) {
      const found = now.get(text);
      if (found !== undefined) pairs.push({ old, new: found });
    }
    let pair = inOrder(pairs);
    if (!pair) break;
    for (; pair && pair.old >= row; pair = pair.previous) [oldEnd, newEnd] = [pair.old, pair.new];
    if (oldEnd === row) return newEnd;
    if (pair) [oldStart, newStart] = [pair.old + 1, pair.new + 1];
  }
  const above = oldStart > 0 ? row - oldStart + 1 : Infinity;
  const below = oldEnd < before.length ? oldEnd - row : Infinity;
  if (above === Infinity && below === Infinity) return row;
  return above < below ? newStart - 1 + above : newEnd - below;
}

/** Where to scroll so the first visible line stays put when `before` becomes `after`. */
export function keepPlace(before: Line[], after: Line[], scrollTop: number): number {
  if (before.length === 0 || after.length === 0) return 0;
  const top = Math.max(0, Math.min(scrollTop, before.length * ROW_PX - 1));
  const row = Math.floor(top / ROW_PX);
  const kept = Math.max(0, Math.min(rowAfter(before, after, row), after.length - 1));
  return kept * ROW_PX + (top - row * ROW_PX);
}

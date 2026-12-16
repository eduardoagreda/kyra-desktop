// The syntax color of the open file, row by row. It arrives later than the text and only for the version it was
// asked for. No DOM.

import type { FileView, Line } from "../../platform/review";
import { tokenize, type Token } from "./highlight";

/**
 * Characters above which a file is not colored, some 12,000 lines of code: its tokens weigh many times its text.
 * A file shown in parts is not colored either: it is over 2 MB, and where each part begins (inside a comment?) is
 * not known.
 */
export const COLOR_LIMIT = 500_000;

/** By row. A row without tokens is drawn plain: a removed line, or one whose color has not arrived. */
export type RowColors = (Token[] | undefined)[];

/** The lines that are on disk, which is what a tokenizer can follow; null when they are not to be colored. */
function linesOnDisk(view: FileView): Line[] | null {
  if (view.kind !== "text" || view.partial) return null;
  const lines = view.lines.filter((line) => line.new !== null);
  const size = lines.reduce((total, line) => total + line.text.length + 1, -1);
  return lines.length > 0 && size <= COLOR_LIMIT ? lines : null;
}

/** `tokens` of the lines on disk, placed at the rows of `lines`. */
function byRow(lines: Line[], tokens: Token[][]): RowColors {
  let next = 0;
  return lines.map((line) => (line.new === null ? undefined : tokens[next++]));
}

export function createColoring(path: string, onChange: (rows: RowColors) => void, tokenizeText = tokenize) {
  let shown: FileView | null = null;
  let rows: RowColors = [];
  let running: AbortController | null = null;

  function set(next: RowColors) {
    rows = next;
    onChange(rows);
  }

  /** The colors of the version before, for the lines that are still there: without them a refresh would blink. */
  function kept(before: FileView | null, after: Line[]): RowColors {
    if (before?.kind !== "text") return [];
    const known = new Map<string, Token[]>();
    before.lines.forEach((line, row) => {
      const tokens = rows[row];
      if (tokens) known.set(line.text, tokens);
    });
    return after.map((line) => (line.new === null ? undefined : known.get(line.text)));
  }

  return {
    show(view: FileView) {
      if (view === shown) return;
      running?.abort();
      const before = shown;
      shown = view;
      const onDisk = linesOnDisk(view);
      if (view.kind !== "text" || !onDisk) return set([]);
      set(kept(before, view.lines));
      const mine = (running = new AbortController());
      tokenizeText(onDisk.map((line) => line.text).join("\n"), path, mine.signal).then(
        (tokens) => {
          if (!mine.signal.aborted) set(tokens ? byRow(view.lines, tokens) : []);
        },
        (error) => {
          if (mine.signal.aborted) return;
          console.error("coloring a file failed", error);
          set([]);
        },
      );
    },
    stop: () => running?.abort(),
  };
}

// The documents (`.md`) a terminal names: which part of a line is a path, and the link over it. A path is a link only
// when the document exists, which `find` answers without opening it.

import type { IBufferRange, ILink, ILinkProvider, Terminal } from "@xterm/xterm";
import { opensLink } from "./links";

/** Between two paths: blanks a `\` does not escape, quotes, what draws boxes, and what joins a path to what is before it. */
const RUNS = /(?:\\ |[^\s"'`“”‘’«»<>|,;=\u2500-\u257f])+/gu;
/** The `(` after a word or a `]`, as in `Update(docs/a.md)` and `[the plan](docs/a.md)`: the path starts after it. */
const CALLED = /[\p{L}\p{N}_\]]\(/gu;
const BEFORE = /^[([{*@:!?]+/;
/** Up to the first `.md` that ends a name: not `.mdx`, `.md.bak` nor a folder `x.md/`. */
const DOCUMENT = /^.*?[^/]\.md(?!\.?[\p{L}\p{N}_/-])/iu;
/** Where a path with spaces may start: after a quote, or at a `/` or `~/` that begins a word. */
const STARTS = /(?<=["'`“‘«])[^\s"'`”’»]|(?<=^|[\s([{])~?\//gu;
/** The starts looked at before a path, the nearest ones: each is one more question to the disk. */
const MAX_STARTS = 6;
/** The rows of a wrapped line looked at on each side of the one asked for. */
const ROWS = 40;

export type Candidate = {
  path: string;
  start: number;
  end: number;
  /** The same end read from further back, the longest first: a path with spaces, or with brackets in a name. */
  longer: { path: string; start: number }[];
};

const unescaped = (path: string) => path.replaceAll("\\ ", " ");

/** What may be the path of a document in `text`, and where. */
export function candidates(text: string): Candidate[] {
  const found: Candidate[] = [];
  const starts = [...text.matchAll(STARTS)].map((match) => match.index);
  for (const run of text.matchAll(RUNS)) {
    if (run[0].includes("://")) continue;
    let start = run.index;
    let rest = run[0];
    const unopened = start + (BEFORE.exec(rest)?.[0].length ?? 0);
    const drop = (length: number) => {
      start += length;
      rest = rest.slice(length);
    };
    const called = [...rest.matchAll(CALLED)].at(-1);
    if (called) drop(called.index + called[0].length);
    drop(BEFORE.exec(rest)?.[0].length ?? 0);
    const path = DOCUMENT.exec(rest)?.[0];
    if (!path) continue;
    const end = start + path.length;
    const before = starts.filter((each) => each < run.index).slice(-MAX_STARTS);
    const longer = [...new Set([...before, run.index, unopened])]
      .filter((each) => each < start)
      .map((each) => ({ path: unescaped(text.slice(each, end)), start: each }));
    found.push({ path: unescaped(path), start, end, longer });
  }
  return found;
}

/** The cells of a letter, counted from 1. */
type Cells = { y: number; from: number; to: number };

/** The whole line the row `y` is part of, and the cells of each unit of its text. */
function lineAt(term: Terminal, y: number): { text: string; cells: Cells[] } {
  const buffer = term.buffer.active;
  let first = y;
  while (first > 1 && y - first < ROWS && buffer.getLine(first - 1)?.isWrapped) first--;
  let text = "";
  const cells: Cells[] = [];
  for (let row = first; row <= y + ROWS; row++) {
    const line = buffer.getLine(row - 1);
    if (!line || (row > first && !line.isWrapped)) break;
    for (let x = 0; x < line.length; x++) {
      const cell = line.getCell(x)!;
      const width = cell.getWidth();
      // The second half of a wide letter.
      if (width === 0) continue;
      const chars = cell.getChars();
      if (chars === "" && x === line.length - 1) {
        const next = buffer.getLine(row);
        // A wide letter did not fit here and went to the next row: nothing was written in this cell.
        if (next?.isWrapped && next.getCell(0)?.getWidth() === 2) continue;
      }
      const letter = chars || " ";
      text += letter;
      for (let unit = 0; unit < letter.length; unit++) cells.push({ y: row, from: x + 1, to: x + width });
    }
  }
  return { text, cells };
}

/**
 * The links of the documents a terminal names. `find` gives the real path of each one, or null; `open` gets that path
 * on a click with Cmd or Ctrl held.
 */
export function docLinkProvider(
  term: Terminal,
  find: (written: string[]) => Promise<(string | null)[]>,
  open: (path: string) => void,
): ILinkProvider {
  return {
    provideLinks(y, callback) {
      const { text, cells } = lineAt(term, y);
      const reach = (start: number, end: number): IBufferRange => ({
        start: { x: cells[start].from, y: cells[start].y },
        end: { x: cells[end - 1].to, y: cells[end - 1].y },
      });
      const isHere = (range: IBufferRange) => range.start.y <= y && y <= range.end.y;
      const here = candidates(text)
        .map(({ path, start, end, longer }) => [...longer, { path, start }].map((way) => ({ path: way.path, range: reach(way.start, end) })))
        .filter((ways) => isHere(ways[0].range));
      if (here.length === 0) return callback(undefined);
      find(here.flatMap((ways) => ways.map(({ path }) => path))).then(
        (paths) => {
          let asked = 0;
          const links = here.flatMap((ways): ILink[] => {
            const reals = paths.slice(asked, (asked += ways.length));
            const which = reals.findIndex((real) => real);
            const real = reals[which];
            if (!real || !isHere(ways[which].range)) return [];
            const { path, range } = ways[which];
            return [{ range, text: path, activate: (event) => opensLink(event) && open(real) }];
          });
          callback(links.length > 0 ? links : undefined);
        },
        (error) => {
          console.error("review_find_docs failed", error);
          callback(undefined);
        },
      );
    },
  };
}

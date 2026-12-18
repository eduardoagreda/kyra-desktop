// What changed since the version the author last saw, from CHANGELOG.md. Pure.
//
// A change of the last number (0.3.0 → 0.3.1) says nothing. A change of the middle or the first number says every
// version since the one seen: one section for 0.2 → 0.3, all of them up to 1.0 for 0.x → 1.0, and the skipped ones too.

export type Note = { version: string; body: string };

type Triple = [number, number, number];

const HEADING = /^## \[?(\d+\.\d+\.\d+)\]?.*$/;

function parse(version: string): Triple | null {
  const match = /^(\d+)\.(\d+)\.(\d+)$/.exec(version);
  return match ? [Number(match[1]), Number(match[2]), Number(match[3])] : null;
}

function compare(a: Triple, b: Triple): number {
  return a[0] - b[0] || a[1] - b[1] || a[2] - b[2];
}

/** One section per `## x.y.z` heading, in the order of the file (newest first); the text before the first is left out. */
export function parseChangelog(text: string): Note[] {
  const notes: Note[] = [];
  let current: { version: string; lines: string[] } | null = null;
  const close = () => {
    if (current) notes.push({ version: current.version, body: current.lines.join("\n").trim() });
  };
  for (const line of text.replace(/\r\n?/g, "\n").split("\n")) {
    const heading = HEADING.exec(line);
    if (heading) {
      close();
      current = { version: heading[1], lines: [] };
    } else {
      current?.lines.push(line);
    }
  }
  close();
  return notes;
}

/** The sections to show now, newest first; empty when there is nothing to say. `seen` is null on the first run. */
export function notesToShow(notes: Note[], seen: string | null, current: string): Note[] {
  const from = seen === null ? null : parse(seen);
  const to = parse(current);
  if (from === null || to === null) return [];
  if (from[0] === to[0] && from[1] === to[1]) return [];
  if (compare(to, from) < 0) return [];
  return notes.filter((note) => {
    const version = parse(note.version);
    return version !== null && compare(version, from) > 0 && compare(version, to) <= 0;
  });
}

/**
 * What to do when Kyra opens: the sections to show, and the version to save as seen (null: nothing to write). The first
 * run records the version silently; going back to an older version keeps the newer one as seen.
 */
export function onStart(notes: Note[], seen: string | null, current: string): { show: Note[]; record: string | null } {
  const to = parse(current);
  if (to === null) return { show: [], record: null };
  const from = seen === null ? null : parse(seen);
  if (from !== null && compare(to, from) <= 0) return { show: [], record: null };
  return { show: notesToShow(notes, seen, current), record: current };
}

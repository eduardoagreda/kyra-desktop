// What the list of changed files says. Pure.

import type { Base, ChangedFile, DocEntry, InMain } from "../../platform/review";
import type { LaneReview } from "./review";
import { visibleRows } from "./window";

/** Height of each file in the list, and of each heading. */
export const LIST_ROW_PX = 22;

/** Whether there are changes to look at. Without them the terminal has all the space, even with a file open. */
export const hasCode = ({ changes }: Pick<LaneReview, "changes">): boolean =>
  changes !== null && changes.files.length > 0;

/** Whether the document is of the lane: it names it, or its branch changed it. */
export const isOfLane = ({ matches, changed }: DocEntry): boolean => matches || changed;

/**
 * Whether the review has anything to take space for: changes, or a document that belongs to the lane. A document that
 * does not belong to it never makes the review appear by itself.
 */
export const hasView = ({ changes, docs }: Pick<LaneReview, "changes" | "docs">): boolean =>
  hasCode({ changes }) || docs.some(isOfLane);

export const heading = (base: Base, whole = false): string => {
  if (whole) return base.label === null ? "All uncommitted changes" : `Whole branch vs ${base.label}`;
  if (base.unusual) return "Changes to review";
  return base.label === null ? "Uncommitted changes" : `Changes vs ${base.label}`;
};

/** What the switch between what is left to review and the whole branch does next. */
export const wholeLabel = (base: Base, whole: boolean): string => {
  if (whole) return "Back to what is left to review";
  return base.label === null ? "Show all uncommitted" : "Show whole branch";
};

/** Whether the branch is in the main one already, and what that was compared with; null when it is not known. */
export function inMainText(base: Base, found: InMain | null, date: (ms: number) => string): { text: string; title: string } | null {
  if (found === null || base.label === null) return null;
  const { files, total, asOfMs } = found;
  const main = base.label.replace(/^origin\//, "");
  const text = files === total ? `In ${main}` : files === 0 ? `Not in ${main}` : `${files} of ${total} in ${main}`;
  const fetched = asOfMs === null ? "" : `, last fetched ${date(asOfMs)}`;
  return { text, title: `The whole branch compared with ${base.label}${fetched}` };
}

/** The files in the order they are listed; a group without files is left out. */
export function groups(files: ChangedFile[], unusual = false): { title: string; files: ChangedFile[] }[] {
  return [
    { title: "Uncommitted", files: files.filter((file) => file.uncommitted) },
    { title: unusual ? "Committed" : "Committed on this branch", files: files.filter((file) => !file.uncommitted) },
  ].filter((group) => group.files.length > 0);
}

export function totals(files: ChangedFile[]): { added: number; removed: number } {
  const sum = (key: "added" | "removed") => files.reduce((total, file) => total + (file[key] ?? 0), 0);
  return { added: sum("added"), removed: sum("removed") };
}

/** `folder` ends in a slash, or is empty. */
export function nameParts(path: string): { folder: string; name: string } {
  const start = path.lastIndexOf("/") + 1;
  return { folder: path.slice(0, start), name: path.slice(start) };
}

/** What went wrong, for the user. `failed`: the lane's checkout could not be looked for. */
export function problemOf({ root, problem }: Pick<LaneReview, "root" | "problem">, failed: boolean): string | null {
  // Without a checkout, the problem known is about the folder the lane was in before.
  return failed && (root === null || problem === null) ? "Could not read the changes. Kyra will try again." : problem;
}

/**
 * Which of the `total` files of a group are drawn when the list is `scrollTop` below its first one. The one with the
 * focus always is, or it would lose it; and its neighbours, which are where Tab goes from it. `focused` counts from the
 * first file of the group, so below 0 or from `total` on it is in another group; null: none.
 */
export function drawnFiles(total: number, scrollTop: number, height: number, focused: number | null): number[] {
  const { from, to } = visibleRows(total, scrollTop, height, 20, LIST_ROW_PX);
  const rows = new Set(Array.from({ length: to - from }, (_, i) => from + i));
  if (focused !== null) {
    for (const row of [focused - 1, focused, focused + 1]) if (row >= 0 && row < total) rows.add(row);
  }
  return [...rows].sort((a, b) => a - b);
}

/** Where the list goes so that the file at `rowTop` is in view: no further than it takes. */
export const scrollToShow = (rowTop: number, scrollTop: number, height: number): number =>
  Math.min(rowTop, Math.max(scrollTop, rowTop + LIST_ROW_PX - height));

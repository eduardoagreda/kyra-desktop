// What the list of changed files says. Pure.

import type { Base, ChangedFile, DocEntry, InMain } from "../../platform/review";
import type { LaneReview } from "./review";
import { visibleRows } from "./window";
import { t } from "../../i18n/language.svelte";
import type { MessageKey } from "../../i18n/messages";

/**
 * What the review says about itself is kept as English text in the lane's state, and translated where it is shown, with
 * `say`, so that it follows the language. What the backend said is not here, and stays as it came.
 */
export const NOT_A_REPO = "Not a git repository";
export const UNREADABLE = "Could not read the changes. Kyra will try again when something changes.";
export const NOT_MARKED = "Could not mark the changes as reviewed.";
export const DOCS_UNREADABLE = "Could not read the documents. Kyra will try again when something changes.";
export const LOOSE_UNREADABLE = "Could not read the document. It may be gone, be too large, or Kyra may not have access to its folder.";
export const RETRY = "Could not read the changes. Kyra will try again.";
export const PENDING = "Looking for changes…";
export const LOOKING = "Looking for this terminal's checkout…";
export const NO_CHANGES = "No changes";

const SAYINGS: Record<string, MessageKey> = {
  [NOT_A_REPO]: "review.notARepo",
  [UNREADABLE]: "review.unreadable",
  [NOT_MARKED]: "review.notMarked",
  [DOCS_UNREADABLE]: "review.docsUnreadable",
  [LOOSE_UNREADABLE]: "review.looseUnreadable",
  [RETRY]: "review.retry",
  [PENDING]: "review.pending",
  [LOOKING]: "review.looking",
  [NO_CHANGES]: "review.noChanges",
};

/** The text in the language on screen when it is one the review says itself; any other is returned as it is. */
export const say = (text: string): string => (Object.hasOwn(SAYINGS, text) ? t(SAYINGS[text]) : text);

/** Height of each file in the list, and of each heading. */
export const LIST_ROW_PX = 22;

/** Whether there are changes to look at. Without them the terminal has all the space, even with a file open. */
export const hasCode = ({ changes }: Pick<LaneReview, "changes">): boolean =>
  changes !== null && changes.files.length > 0;

/** Whether the document is of the lane: it names it, or its branch changed it. */
export const isOfLane = ({ matches, changed }: DocEntry): boolean => matches || changed;

/**
 * Whether the checkout has anything to show: changes, or a document that belongs to the lane. A document that does not
 * belong to it never makes the review appear by itself.
 */
export const hasReview = ({ changes, docs }: Pick<LaneReview, "changes" | "docs">): boolean =>
  hasCode({ changes }) || docs.some(isOfLane);

/** Whether a document was asked for by its path: it is on screen, or why it is not. */
export const hasLoose = ({ loose, looseProblem }: Pick<LaneReview, "loose" | "looseProblem">): boolean =>
  loose !== null || looseProblem !== null;

/** Whether the review has anything to take space for: what the checkout has, or a document opened by its path. */
export const hasView = (lane: Pick<LaneReview, "changes" | "docs" | "loose" | "looseProblem">): boolean =>
  hasReview(lane) || hasLoose(lane);

export const heading = (base: Base, whole = false): string => {
  if (whole) return base.label === null ? t("review.heading.allUncommitted") : t("review.heading.wholeBranch", { base: base.label });
  if (base.unusual) return t("review.heading.toReview");
  return base.label === null ? t("review.heading.uncommitted") : t("review.heading.changesVs", { base: base.label });
};

/** What the switch between what is left to review and the whole branch does next. */
export const wholeLabel = (base: Base, whole: boolean): string => {
  if (whole) return t("review.whole.back");
  return base.label === null ? t("review.whole.showUncommitted") : t("review.whole.showBranch");
};

/** Whether the branch is in the main one already, and what that was compared with; null when it is not known. */
export function inMainText(base: Base, found: InMain | null, date: (ms: number) => string): { text: string; title: string } | null {
  if (found === null || base.label === null) return null;
  const { files, total, asOfMs } = found;
  const main = base.label.replace(/^origin\//, "");
  const text =
    files === total
      ? t("review.inMain.in", { main })
      : files === 0
        ? t("review.inMain.notIn", { main })
        : t("review.inMain.some", { files, total, main });
  const title =
    asOfMs === null
      ? t("review.inMain.title", { base: base.label })
      : t("review.inMain.titleFetched", { base: base.label, date: date(asOfMs) });
  return { text, title };
}

/** The files in the order they are listed; a group without files is left out. */
export function groups(files: ChangedFile[], unusual = false): { title: string; files: ChangedFile[] }[] {
  return [
    { title: t("review.group.uncommitted"), files: files.filter((file) => file.uncommitted) },
    { title: unusual ? t("review.group.committed") : t("review.group.committedBranch"), files: files.filter((file) => !file.uncommitted) },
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
  return failed && (root === null || problem === null) ? RETRY : problem;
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

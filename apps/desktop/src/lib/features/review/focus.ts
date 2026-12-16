// Who gets the keyboard when what had it leaves the screen: the browser would leave it connected to nothing.

/** Where in the review the focus is. */
export type Place = { part: "code" } | { part: "doc" } | { part: "list"; path: string };

/** What in the review can take the focus now. */
export type Takers = { code: boolean; doc: boolean; paths: string[]; openPath: string | null };

/** An element that is removed leaves the focus to the body, which does nothing with it. */
export const isHeld = ({ activeElement, body }: Pick<Document, "activeElement" | "body">): boolean =>
  activeElement !== null && activeElement !== body;

/** After the review came or went. An open dialog counts even if a click beside it took its focus. */
export const returnsToTerminal = (now: { open: boolean; held: boolean; dialog: boolean }): boolean =>
  !now.open && !now.held && !now.dialog;

/** Who takes the focus after a change on screen, given where it was `before`; null when nobody has to. */
export function focusAfter(before: Place | null, held: boolean, now: Takers): Place | "terminal" | null {
  if (before === null || held) return null;
  if (before.part === "doc") return now.doc ? before : "terminal";
  if (before.part === "list" && now.paths.includes(before.path)) return before;
  if (before.part === "code" && now.code) return before;
  if (now.openPath !== null && now.paths.includes(now.openPath)) return { part: "list", path: now.openPath };
  return now.code ? { part: "code" } : "terminal";
}

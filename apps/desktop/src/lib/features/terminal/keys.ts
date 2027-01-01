// Keys xterm would encode differently from Terminal.app, translated before xterm sees them.

import { keyOf } from "../../platform/shortcuts";
import { system } from "../../platform/theme";

const WORD_JUMPS: Record<string, string> = { ArrowLeft: "\x1bb", ArrowRight: "\x1bf" };

/** Option+Left/Right as ESC b / ESC f, which zsh and readline bind to backward/forward-word.
 * xterm would send ESC[1;3D, which a default zsh leaves unbound. Null: let xterm handle the key. */
export function wordJump(ev: KeyboardEvent): string | null {
  if (ev.type !== "keydown" || !ev.altKey || ev.shiftKey || ev.ctrlKey || ev.metaKey) return null;
  return WORD_JUMPS[ev.key] ?? null;
}

const LINE_JUMPS: Record<string, string> = { Home: "\x1bOH", End: "\x1bOF" };

/** Unmodified Home/End (fn+Left/Right on a Mac) as xterm-256color's terminfo khome/kend, which zsh binds.
 * xterm would send ESC[H / ESC[F outside application cursor mode. Null: let xterm handle the key. */
export function lineJump(ev: KeyboardEvent): string | null {
  if (ev.type !== "keydown" || ev.altKey || ev.shiftKey || ev.ctrlKey || ev.metaKey) return null;
  return LINE_JUMPS[ev.key] ?? null;
}

/** Ctrl and that letter on Windows or Linux, Shift or not. Ctrl with Alt is AltGr, which writes a letter. */
function ctrlLetter(ev: KeyboardEvent, letter: string): boolean {
  return system() !== "macos" && ev.type === "keydown" && ev.ctrlKey && !ev.altKey && !ev.metaKey && keyOf(ev) === letter;
}

/** Ctrl+C with a selection copies it. With none it is left to xterm, which interrupts the program. */
export function copyKey(ev: KeyboardEvent, hasSelection: boolean): "copy" | null {
  return hasSelection && ctrlLetter(ev, "c") ? "copy" : null;
}

/** Ctrl+V, which xterm would send as ^V: left to the webview, it pastes, and xterm hears the paste. */
export const pasteKey = (ev: KeyboardEvent) => ctrlLetter(ev, "v");

/**
 * Ctrl+Q quits on Windows and Linux, and was also what lets an output paused with Ctrl+S go on: Ctrl+Shift+Q sends the
 * terminal that byte. Null: let xterm handle the key.
 */
export const resumeKey = (ev: KeyboardEvent): string | null => (ev.shiftKey && ctrlLetter(ev, "q") ? "\x11" : null);

/**
 * WebKitGTK gives no key code to a letter of a layout that is not Latin, and xterm then sends nothing for its Ctrl:
 * the control byte of the key's place, as other terminals of Linux send. Null: let xterm handle the key.
 */
export function placeControl(ev: KeyboardEvent): string | null {
  if (system() !== "linux" || ev.type !== "keydown" || !ev.ctrlKey || ev.altKey || ev.shiftKey || ev.metaKey) return null;
  // A letter of the Latin script is one of a Latin layout, with or without a code.
  if (ev.keyCode !== 0 || ev.key.charCodeAt(0) <= 127 || /\p{Script=Latin}/u.test(ev.key) || !ev.code.startsWith("Key")) return null;
  return String.fromCharCode(ev.code.charCodeAt(3) - "A".charCodeAt(0) + 1);
}

// Letters typed with a dead key (´ then a) reach xterm as a composition in its hidden textarea.

import type { Terminal } from "@xterm/xterm";
import { onLinux } from "../../platform/theme";

/**
 * Starts every composition at the end of the textarea. xterm reads the composed letter from there, but WebKit
 * inserts it at the caret, which Cmd+Left, Cmd+Up or a right click move without xterm knowing: it then sent an
 * earlier space (as U+00A0) in place of the letter, or nothing.
 */
export function composeAtEnd(textarea: HTMLTextAreaElement) {
  textarea.addEventListener("compositionstart", () => {
    const end = textarea.value.length;
    textarea.setSelectionRange(end, end);
  });
}

/** The key an input method took: what it writes, if anything, comes apart from it. */
const TAKEN = 229;

/**
 * Sends at once what an input method (ibus, Ubuntu's own) commits. In a window of wry WebKitGTK says that a composition
 * ended without having said it started. xterm finds the text of one by where it started, a moment later: it sent
 * earlier letters again, and lost the last one when another key came first. So xterm is not told of these; the ones
 * that do start stay its own.
 */
export function typeCommitted(term: Terminal, linux = onLinux()) {
  const around = term.element;
  if (!linux || !around) return;
  let composing = false;
  let taken = false;
  // On the element around the textarea and in the capture phase: before xterm's own listeners.
  const before = <K extends keyof HTMLElementEventMap>(type: K, listener: (event: HTMLElementEventMap[K]) => void) =>
    around.addEventListener(type, listener, true);
  before("compositionstart", () => (composing = true));
  before("compositionend", (event) => {
    if (!composing) event.stopPropagation();
    composing = false;
  });
  before("keydown", (event) => {
    taken = !composing && event.keyCode === TAKEN;
    if (taken) event.stopPropagation();
  });
  before("input", (event) => {
    const { inputType, data } = event as InputEvent;
    if (composing || !data) return;
    if (inputType !== "insertFromComposition" && !(taken && inputType === "insertText")) return;
    event.stopPropagation();
    term.input(data);
  });
}

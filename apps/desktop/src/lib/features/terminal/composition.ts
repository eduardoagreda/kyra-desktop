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
 * Sends at once what an input method (ibus, Ubuntu's own) or a dead key commits, and leaves the textarea as it was.
 * In a window of wry WebKitGTK says that a composition ended without having said it started, or ends an empty one just
 * before. xterm looks for the text of one a moment later, by where it started: it sent letters again, and lost the
 * last one when another key came first. Now it finds nothing there to send.
 */
export function typeCommitted(term: Terminal, linux = onLinux()) {
  const around = term.element;
  const textarea = term.textarea;
  if (!linux || !around || !textarea) return;
  let composing = false;
  let taken = false;
  let value = "";
  // On the element around the textarea and in the capture phase: before xterm's own listeners.
  const before = <K extends keyof HTMLElementEventMap>(type: K, listener: (event: HTMLElementEventMap[K]) => void) =>
    around.addEventListener(type, listener, true);
  before("compositionstart", () => (composing = true));
  before("compositionend", (event) => {
    // One that did start is xterm's to end: it takes away what it shows of it.
    if (!composing) event.stopPropagation();
    composing = false;
  });
  before("keydown", (event) => {
    taken = !composing && event.keyCode === TAKEN;
    if (taken) event.stopPropagation();
  });
  before("beforeinput", () => (value = textarea.value));
  before("input", (event) => {
    const { inputType, data } = event as InputEvent;
    if (!data || !(inputType === "insertFromComposition" || (taken && inputType === "insertText"))) return;
    event.stopPropagation();
    textarea.value = value;
    term.input(data);
  });
}

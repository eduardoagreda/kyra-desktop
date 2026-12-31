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
 * Sends at once what an input method (ibus, Ubuntu's own) or a dead key commits, and leaves nothing in the textarea.
 * In a window of wry WebKitGTK says that a composition ended without having said it started, or ends an empty one just
 * before. xterm sends the text of one a moment later, by where it started and ended: it lost the last letter when
 * another key came first, and sent again what the textarea still had, as the capitals typed or a selection.
 */
export function typeCommitted(term: Terminal, linux = onLinux()) {
  const around = term.element;
  const textarea = term.textarea;
  if (!linux || !around || !textarea) return;
  let composing = false;
  let taken = false;
  /** xterm has yet to look for the text of a composition that ended. */
  let ending = false;
  // On the element around the textarea and in the capture phase: before xterm's own listeners.
  const before = <K extends keyof HTMLElementEventMap>(type: K, listener: (event: HTMLElementEventMap[K]) => void) =>
    around.addEventListener(type, listener, true);
  // A selection stays there for the menu's Copy until something is typed.
  const empty = () => (textarea.value = "");
  /** Just before xterm looks: a selection made since the end would go to the shell. */
  const settle = () => {
    if (ending && !composing) empty();
    ending = false;
  };
  before("compositionstart", () => {
    composing = true;
    empty();
  });
  before("compositionend", (event) => {
    // One that did start is xterm's to end: it takes away what it shows of it.
    if (composing) {
      ending = true;
      setTimeout(settle, 0);
    } else event.stopPropagation();
    composing = false;
    empty();
  });
  before("keydown", (event) => {
    taken = !composing && event.keyCode === TAKEN;
    if (taken) event.stopPropagation();
    else settle();
    // After AltGr xterm waits for a keypress to write its character. A letter of an input method brings none, nor does
    // AltGr alone, and xterm then dropped the next key.
    if (event.key === "AltGraph") event.stopPropagation();
  });
  before("input", (event) => {
    const { inputType, data } = event as InputEvent;
    const committed = inputType === "insertFromComposition" || (taken && inputType === "insertText");
    if (committed || !composing) empty();
    if (!committed || !data) return;
    event.stopPropagation();
    term.input(data);
  });
}

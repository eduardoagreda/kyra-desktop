// Letters typed with a dead key (´ then a) reach xterm as a composition in its hidden textarea.

import { onLinux } from "../../platform/theme";

/**
 * Starts every composition at the end of the textarea. xterm reads the composed letter from there, but WebKit
 * inserts it at the caret, which Cmd+Left, Cmd+Up or a right click move without xterm knowing: it then sent an
 * earlier space (as U+00A0) in place of the letter, or nothing.
 */
export function composeAtEnd(textarea: HTMLTextAreaElement, linux = onLinux()) {
  textarea.addEventListener("compositionstart", () => {
    const end = textarea.value.length;
    textarea.setSelectionRange(end, end);
  });
  if (linux) sayStart(textarea);
}

/**
 * Tells xterm of a composition that WebKitGTK only says has ended, as it does in a window of wry with an input
 * method (ibus, Ubuntu's own): xterm took the letter from where an earlier one started, and sent those between again.
 */
function sayStart(textarea: HTMLTextAreaElement) {
  let composing = false;
  textarea.addEventListener("compositionstart", () => (composing = true));
  textarea.addEventListener("compositionend", () => (composing = false));
  textarea.addEventListener("beforeinput", (event) => {
    if (event.inputType !== "insertFromComposition" || composing) return;
    textarea.dispatchEvent(new CompositionEvent("compositionstart", { data: "" }));
  });
}

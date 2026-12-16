// Letters typed with a dead key (´ then a) reach xterm as a composition in its hidden textarea.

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

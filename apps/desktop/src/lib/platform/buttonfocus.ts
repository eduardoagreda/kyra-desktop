// Who has the keyboard after a click on a button. On macOS a button does not take it: what had it is left without it,
// and what the button does gives it back to the terminal, or to nobody. WebKitGTK gives it to the button, where what is
// typed next is lost.

import { onLinux } from "./theme";

/**
 * Makes a click on any button of `doc` leave the focus on Linux as macOS does, no better: giving it back is of
 * each handler. The keyboard still reaches buttons.
 */
export function keepFocusOffButtons(doc: Document, linux = onLinux()): () => void {
  if (!linux) return () => {};
  const pressed = (event: MouseEvent) => {
    const button = (event.target as Element).closest("button");
    // One that says itself where the focus goes.
    if (!button || event.defaultPrevented) return;
    event.preventDefault();
    const around = button.parentElement?.closest<HTMLElement>("[tabindex]");
    if (around) around.focus({ preventScroll: true });
    else (doc.activeElement as HTMLElement | null)?.blur();
  };
  doc.addEventListener("mousedown", pressed);
  return () => doc.removeEventListener("mousedown", pressed);
}

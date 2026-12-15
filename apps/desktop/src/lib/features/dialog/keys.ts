// The keys every Kyra dialog shares: Enter accepts, Esc cancels, wherever focus was left.

export type DialogAction = "confirm" | "cancel" | "pass";

/** Esc cancels; Enter accepts unless a button inside the dialog has focus, which then acts itself. */
export function dialogKey(key: string, focusedTag: string): DialogAction {
  if (key === "Escape") return "cancel";
  if (key === "Enter" && focusedTag !== "BUTTON") return "confirm";
  return "pass";
}

/** A window-level capture `keydown` handler for an open dialog: it runs before the terminal and the lane ×,
 * so a key never reaches what sits behind the dialog. */
export function dialogKeydown(dialog: () => HTMLElement, onConfirm: () => void, onCancel: () => void) {
  return (event: KeyboardEvent) => {
    const target = event.target as HTMLElement;
    const action = dialogKey(event.key, dialog().contains(target) ? target.tagName : "DIV");
    if (action === "pass") return;
    event.preventDefault();
    event.stopPropagation();
    if (action === "cancel") onCancel();
    else onConfirm();
  };
}

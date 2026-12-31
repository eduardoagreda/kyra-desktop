// The keys of the app on the three systems. The menu holds them (src-tauri/src/menu.rs), and takes them but on Windows.

import { system } from "./theme";

/** The character a shortcut is known by: what the key writes, or what its place does where it writes none of Latin. */
export function keyOf(ev: KeyboardEvent): string {
  if (ev.key.charCodeAt(0) > 127) {
    if (ev.code.startsWith("Key")) return ev.code.slice(3).toLowerCase();
    if (ev.code === "Comma") return ",";
  }
  return ev.key.toLowerCase();
}

export type Shortcut = "newTerminal" | "settings" | "quit" | "close" | "folder";

const PLAIN: Record<string, Shortcut> = { t: "newTerminal", ",": "settings", q: "quit" };
const SHIFTED: Record<string, Shortcut> = { w: "close", l: "folder" };

/**
 * On Windows a key pressed in the webview never reaches the menu of the window, so the page takes the menu's keys
 * itself. Ctrl with Alt is AltGr there, which writes a letter.
 */
export function windowsShortcut(ev: KeyboardEvent): Shortcut | null {
  if (system() !== "windows" || ev.type !== "keydown" || !ev.ctrlKey || ev.altKey || ev.metaKey) return null;
  return (ev.shiftKey ? SHIFTED : PLAIN)[keyOf(ev)] ?? null;
}

/** Those a shell and the agents use without Shift: they keep it on Windows and Linux. */
const KEEP_SHIFT = ["W", "L", "D"];

export function shortcutName(key: string): string {
  if (system() === "macos") return `Cmd+${key}`;
  return `${KEEP_SHIFT.includes(key) ? "Ctrl+Shift" : "Ctrl"}+${key}`;
}

/** The edit a key asks of a text field where the webview binds none: WebKitGTK leaves Ctrl+Z undone. */
export function fieldEdit(ev: KeyboardEvent): "undo" | "redo" | null {
  if (system() !== "linux" || ev.type !== "keydown" || !ev.ctrlKey || ev.altKey || ev.metaKey || keyOf(ev) !== "z") return null;
  return ev.shiftKey ? "redo" : "undo";
}

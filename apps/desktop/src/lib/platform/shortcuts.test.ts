import { afterEach, describe, expect, it, vi } from "vitest";
import { fieldEdit, keyOf, shortcutName, windowsShortcut } from "./shortcuts";

const AGENTS = {
  windows: "Mozilla/5.0 (Windows NT 10.0; Win64; x64)",
  linux: "Mozilla/5.0 (X11; Linux x86_64)",
  macos: "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)",
};
const on = (name: keyof typeof AGENTS) => vi.stubGlobal("navigator", { userAgent: AGENTS[name] });
afterEach(() => vi.unstubAllGlobals());

const key = (value: string, mods: Partial<KeyboardEvent> = {}) =>
  ({ type: "keydown", key: value, code: "", altKey: false, shiftKey: false, ctrlKey: true, metaKey: false, ...mods }) as KeyboardEvent;

describe("the letter of a key", () => {
  it("is the one it writes, in either case", () => {
    expect([key("t"), key("T"), key(",")].map(keyOf)).toEqual(["t", "t", ","]);
  });

  it("is that of its place where the layout writes no Latin one", () => {
    expect(keyOf(key("е", { code: "KeyT" }))).toBe("t");
    expect(keyOf(key("б", { code: "Comma" }))).toBe(",");
  });

  it("is what a Latin layout writes there, wherever the place is", () => {
    expect(keyOf(key("t", { code: "KeyK" }))).toBe("t");
    expect(keyOf(key("'", { code: "KeyQ" }))).toBe("'");
  });
});

describe("the shortcuts the page takes on Windows, where a menu hears nothing of its webview", () => {
  it("are those of the menu", () => {
    on("windows");
    expect([key("t"), key(","), key("q")].map(windowsShortcut)).toEqual(["newTerminal", "settings", "quit"]);
    const shifted = [key("W", { shiftKey: true }), key("L", { shiftKey: true })];
    expect(shifted.map(windowsShortcut)).toEqual(["close", "folder"]);
  });

  it("leave the keys of the program to it", () => {
    on("windows");
    const left = [
      key("w"),
      key("l"),
      key("d"),
      key("D", { shiftKey: true }),
      key("c"),
      key("v"),
      key("r"),
      key("T", { shiftKey: true }),
      key("Q", { shiftKey: true }),
      key("t", { ctrlKey: false }),
      // AltGr is Ctrl+Alt there.
      key("t", { altKey: true }),
      key("q", { altKey: true }),
      key("t", { metaKey: true }),
      key("t", { type: "keyup" }),
    ];
    expect(left.map(windowsShortcut)).toEqual(left.map(() => null));
  });

  it.each(["linux", "macos"] as const)("are left to the menu on %s", (system) => {
    on(system);
    expect([key("t"), key(","), key("q"), key("W", { shiftKey: true })].map(windowsShortcut)).toEqual([null, null, null, null]);
  });
});

describe("a shortcut, as it is named in a message", () => {
  it.each([
    ["macos", ["Cmd+T", "Cmd+,", "Cmd+Q", "Cmd+W", "Cmd+L", "Cmd+D"]],
    ["linux", ["Ctrl+T", "Ctrl+,", "Ctrl+Q", "Ctrl+Shift+W", "Ctrl+Shift+L", "Ctrl+Shift+D"]],
    ["windows", ["Ctrl+T", "Ctrl+,", "Ctrl+Q", "Ctrl+Shift+W", "Ctrl+Shift+L", "Ctrl+Shift+D"]],
  ] as const)("is that of %s", (system, names) => {
    on(system);
    expect(["T", ",", "Q", "W", "L", "D"].map(shortcutName)).toEqual(names);
  });
});

describe("Ctrl+Z in a text field of Linux, which WebKitGTK does not bind", () => {
  const z = (mods: Partial<KeyboardEvent> = {}) => key("z", mods);

  it("undoes, and with Shift does again", () => {
    on("linux");
    expect([z(), key("Z", { shiftKey: true })].map(fieldEdit)).toEqual(["undo", "redo"]);
  });

  it("is left alone elsewhere, and without Ctrl alone", () => {
    on("linux");
    expect([z({ altKey: true }), z({ metaKey: true }), z({ ctrlKey: false }), z({ type: "keyup" })].map(fieldEdit)).toEqual([null, null, null, null]);
    for (const system of ["windows", "macos"] as const) {
      on(system);
      expect(fieldEdit(z())).toBe(null);
    }
  });
});

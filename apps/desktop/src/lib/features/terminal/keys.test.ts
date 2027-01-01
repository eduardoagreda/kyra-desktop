import { afterEach, describe, expect, it, vi } from "vitest";
import { copyKey, lineJump, pasteKey, placeControl, wordJump } from "./keys";

const key = (code: string, mods: Partial<KeyboardEvent> = {}, type = "keydown") =>
  ({ type, key: code, altKey: false, shiftKey: false, ctrlKey: false, metaKey: false, ...mods }) as KeyboardEvent;

describe("Option+arrow moves by word, as Terminal.app does", () => {
  it("Option+Left and Option+Right send the shell's backward-word and forward-word", () => {
    expect(wordJump(key("ArrowLeft", { altKey: true }))).toBe("\x1bb");
    expect(wordJump(key("ArrowRight", { altKey: true }))).toBe("\x1bf");
  });

  it("every other arrow combination is left to xterm", () => {
    const untouched = [
      key("ArrowLeft"),
      key("ArrowRight"),
      key("ArrowLeft", { altKey: true, shiftKey: true }),
      key("ArrowLeft", { altKey: true, metaKey: true }),
      key("ArrowRight", { altKey: true, ctrlKey: true }),
      key("ArrowUp", { altKey: true }),
      key("ArrowLeft", { altKey: true }, "keyup"),
    ];
    expect(untouched.map(wordJump)).toEqual(untouched.map(() => null));
  });
});

describe("fn+Left/Right (Home/End) move to the line's start and end", () => {
  it("Home and End send the terminfo khome and kend of xterm-256color", () => {
    expect(lineJump(key("Home"))).toBe("\x1bOH");
    expect(lineJump(key("End"))).toBe("\x1bOF");
  });

  it("modified or released Home/End and other keys are left to xterm", () => {
    const untouched = [
      key("Home", { shiftKey: true }),
      key("End", { metaKey: true }),
      key("Home", { ctrlKey: true }),
      key("End", { altKey: true }),
      key("Home", {}, "keyup"),
      key("PageUp"),
    ];
    expect(untouched.map(lineJump)).toEqual(untouched.map(() => null));
  });
});

const AGENTS = {
  windows: "Mozilla/5.0 (Windows NT 10.0; Win64; x64)",
  linux: "Mozilla/5.0 (X11; Linux x86_64)",
  macos: "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)",
};
const on = (name: keyof typeof AGENTS) => vi.stubGlobal("navigator", { userAgent: AGENTS[name] });
const ctrl = (value: string, mods: Partial<KeyboardEvent> = {}, type = "keydown") => key(value, { ctrlKey: true, ...mods }, type);

describe("Ctrl+C and Ctrl+V of Windows and Linux", () => {
  afterEach(() => vi.unstubAllGlobals());

  it.each(["windows", "linux"] as const)("copy a selection and paste, with and without Shift, on %s", (system) => {
    on(system);
    for (const ev of [ctrl("c"), ctrl("C", { shiftKey: true }), ctrl("C")]) expect(copyKey(ev, true)).toBe("copy");
    expect(copyKey(ctrl("с", { code: "KeyC" }), true)).toBe("copy");
    for (const ev of [ctrl("v"), ctrl("V", { shiftKey: true })]) expect(pasteKey(ev)).toBe(true);
  });

  it("leave Ctrl+C to the program with nothing selected", () => {
    on("linux");
    expect(copyKey(ctrl("c"), false)).toBe(null);
    expect(copyKey(ctrl("C", { shiftKey: true }), false)).toBe(null);
  });

  it("leave AltGr, Cmd, a released key and no Ctrl alone", () => {
    on("windows");
    for (const letter of ["c", "v"]) {
      const others = [ctrl(letter, { altKey: true }), ctrl(letter, { metaKey: true }), ctrl(letter, {}, "keyup"), key(letter)];
      for (const ev of others) expect([copyKey(ev, true), pasteKey(ev)]).toEqual([null, false]);
    }
  });

  it("change nothing on macOS", () => {
    on("macos");
    for (const ev of [ctrl("c"), ctrl("v"), key("c", { metaKey: true }), key("v", { metaKey: true })])
      expect([copyKey(ev, true), pasteKey(ev)]).toEqual([null, false]);
  });
});

describe("Ctrl and a letter of a layout that is not Latin, on Linux", () => {
  afterEach(() => vi.unstubAllGlobals());
  const placed = (value: string, code: string, keyCode: number, mods: Partial<KeyboardEvent> = {}) =>
    placeControl(ctrl(value, { code, keyCode, ...mods }));

  it("is the control byte of the key's place", () => {
    on("linux");
    expect([placed("ф", "KeyA", 0), placed("с", "KeyC", 0), placed("я", "KeyZ", 0)]).toEqual(["\x01", "\x03", "\x1a"]);
  });

  it("changes nothing of a Latin layout, wherever its letters are", () => {
    on("linux");
    // QWERTY, Dvorak and AZERTY, whose letters have a code of their own.
    const latin = [placed("c", "KeyC", 67), placed("c", "KeyI", 67), placed("a", "KeyQ", 65)];
    // Latin letters outside ASCII, of which WebKitGTK gives no code either: Turkish's dotless i, bepo's e acute.
    latin.push(placed("ı", "KeyI", 0), placed("é", "KeyW", 0), placed("É", "KeyW", 0));
    expect(latin).toEqual([null, null, null, null, null, null]);
    // A letter of none of the places of a letter, and a Latin key with no code at all.
    expect([placed("ü", "BracketLeft", 0), placed("c", "KeyC", 0)]).toEqual([null, null]);
  });

  it("is left to xterm with Shift, AltGr, Cmd, on release, and on the other systems", () => {
    on("linux");
    for (const mods of [{ shiftKey: true }, { altKey: true }, { metaKey: true }, { ctrlKey: false }, { type: "keyup" }])
      expect(placed("с", "KeyC", 0, mods)).toBe(null);
    for (const system of ["windows", "macos"] as const) {
      on(system);
      expect(placed("с", "KeyC", 0)).toBe(null);
    }
  });
});

import { describe, expect, it } from "vitest";
import { lineJump, wordJump } from "./keys";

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

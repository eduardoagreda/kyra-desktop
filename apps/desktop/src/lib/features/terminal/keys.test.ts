import { describe, expect, it } from "vitest";
import { wordJump } from "./keys";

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

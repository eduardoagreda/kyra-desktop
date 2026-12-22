import type { Terminal } from "@xterm/xterm";
import xterm from "@xterm/xterm/lib/xterm.mjs?raw";
import { expect, test } from "vitest";
import { measureLettersExactly } from "./letters";
import terminal from "./Terminal.svelte?raw";

const LETTER = 7.82666;

/** xterm's own way: `offsetWidth` is a whole number of pixels, so 32 letters of 7.82666 px measure 7.8125 each. */
function fakeTerminal() {
  const element = {
    textContent: "",
    get offsetWidth() {
      return Math.round(this.textContent.length * LETTER);
    },
    getBoundingClientRect() {
      return { width: this.textContent.length * LETTER };
    },
  };
  let kept: number | undefined;
  const cache = {
    _measureElements: [element],
    _measure(text: string, variant: number) {
      const el = this._measureElements[variant];
      el.textContent = text.repeat(32);
      return el.offsetWidth / 32;
    },
    get: () => (kept ??= cache._measure("W", 0)),
    clear: () => (kept = undefined),
  };
  const renderer = {
    _widthCache: cache,
    spacing: 0,
    _setDefaultSpacing() {
      this.spacing = LETTER - cache.get();
    },
  };
  renderer._setDefaultSpacing();
  const term = { _core: { _renderService: { _renderer: { value: renderer } } } };
  return { term: term as unknown as Terminal, renderer };
}

test("a full row of letters is no wider than its columns", () => {
  const { term, renderer } = fakeTerminal();
  const overflow = () => 148 * renderer.spacing;
  expect(overflow()).toBeGreaterThan(2);
  measureLettersExactly(term);
  expect(Math.abs(overflow())).toBeLessThan(0.05);
});

test("an xterm drawn another way is left as it is", () => {
  expect(() => measureLettersExactly({} as Terminal)).not.toThrow();
  const other = { _core: { _renderService: { _renderer: { value: {} } } } };
  expect(() => measureLettersExactly(other as unknown as Terminal)).not.toThrow();
});

// These names are private to xterm: an update that renames one would bring the cut letters back in silence.
test("xterm still has the parts that are corrected", () => {
  for (const name of ["_renderService", "_renderer", "_widthCache", "_measureElements", "_measure(", "_setDefaultSpacing("])
    expect(xterm).toContain(name);
});

test("the letters are measured once the terminal is open and before it is fitted", () => {
  const at = (text: string) => terminal.indexOf(text);
  expect(at("term.open(host);")).toBeGreaterThan(0);
  expect(at("measureLettersExactly(term);")).toBeGreaterThan(at("term.open(host);"));
  expect(at("measureLettersExactly(term);")).toBeLessThan(at("    fitToHost();"));
});

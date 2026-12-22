// xterm draws each row as text and clips it at the row's width, so letters it takes for narrower than they are push
// the last one out of sight.

import type { Terminal } from "@xterm/xterm";

/** The part of xterm's renderer that measures letters; private to xterm, so any of it may be missing. */
interface LetterRenderer {
  _widthCache?: {
    _measureElements: HTMLElement[];
    _measure: (text: string, variant: number) => number;
    clear: () => void;
  };
  _setDefaultSpacing?: () => void;
}

const REPEAT = 32;

/**
 * Measures letters with their fractions of a pixel. xterm rounds the width of 32 of them to a whole pixel and makes up
 * the difference with spacing: at 13px of Menlo that is 2px too many in a row of 148 columns, cut from its last letter.
 * Call it once the terminal is open.
 */
export function measureLettersExactly(terminal: Terminal) {
  const renderer: LetterRenderer | undefined = (terminal as any)._core?._renderService?._renderer?.value;
  const cache = renderer?._widthCache;
  if (!cache || !renderer._setDefaultSpacing) return;
  cache._measure = (text, variant) => {
    const el = cache._measureElements[variant];
    el.textContent = text.repeat(REPEAT);
    return el.getBoundingClientRect().width / REPEAT;
  };
  cache.clear();
  renderer._setDefaultSpacing();
}

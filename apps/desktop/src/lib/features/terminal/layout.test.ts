import { expect, test } from "vitest";
import terminal from "./Terminal.svelte?raw";

// No layout is computed in these tests, so the rule itself is pinned. `clip` makes no scroll container: without the
// minimum, the terminal keeps the height it had before the strip, and the whole window scrolls.
test("a terminal that clips what does not fit can be as short as its strip", () => {
  const rule = /\.terminal \{([^}]*)\}/.exec(terminal)?.[1];
  expect(rule).toContain("overflow: clip;");
  expect(rule).toContain("min-height: 0;");
});

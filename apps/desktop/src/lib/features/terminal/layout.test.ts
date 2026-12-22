import { expect, test } from "vitest";
import terminal from "./Terminal.svelte?raw";

// No layout is computed in these tests, so the rule itself is pinned. `clip` makes no scroll container: without the
// minimum, the terminal keeps the height it had before the strip, and the whole window scrolls.
test("a terminal that clips what does not fit can be as short as its strip", () => {
  const rule = /\.terminal \{([^}]*)\}/.exec(terminal)?.[1];
  expect(rule).toContain("overflow: clip;");
  expect(rule).toContain("min-height: 0;");
});

const rule = (selector: string) => new RegExp(`\n  \\${selector} \\{([^}]*)\\}`).exec(terminal)?.[1];

// The fit add-on counts columns and rows from the size of xterm's parent, padding included: any padding there is room
// the terminal is told about and does not have.
test("the_room_the_terminal_is_told_about_has_no_padding_in_it", () => {
  expect(rule(".screen")).not.toContain("padding");
  expect(rule(".terminal")).toContain("padding: 4px;");
  expect(rule(".terminal")).toContain("box-sizing: border-box;");
});

test("the terminal is created and repainted with the scrollbar's width and colours", () => {
  expect(terminal).toContain("...terminalScrollbar,");
  expect(terminal).toContain("theme: terminalThemeAt(opacity),");
  expect(terminal).toContain("live.options.theme = theme;");
  expect(terminal).toContain("const theme = terminalThemeAt(opacity);");
});

// xterm scrolls with its own slider; its stylesheet still gives the old viewport `overflow-y: scroll`, and where the
// system always shows scroll bars that draws a second, native track over the terminal, in the system's own colours.
test("the_old_viewport_draws_no_native_scroll_bar", () => {
  const viewport = /\.screen :global\(\.xterm \.xterm-viewport\) \{([^}]*)\}/.exec(terminal)?.[1];
  expect(viewport).toContain("overflow-y: hidden;");
  expect(viewport).toContain("background-color: transparent;");
});

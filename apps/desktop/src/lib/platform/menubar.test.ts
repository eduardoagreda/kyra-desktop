import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { palette } from "./theme";

// Read as a file: vitest gives the import of any .css as empty.
const css = readFileSync("src-tauri/src/menubar.css", "utf8");

describe("the menu bar of Linux, which GTK paints", () => {
  const written = [...css.matchAll(/@define-color kyra_(\w+) (.+);/g)].map(([, name, color]) => [name, color]);

  it("has its colors from the palette", () => {
    expect(written.map(([name]) => name)).toEqual(expect.arrayContaining(["surface", "text"]));
    for (const [name, color] of written) expect([name, color]).toEqual([name, palette[name as keyof typeof palette]]);
  });

  it("paints the bar and its menus, which GTK leaves see-through", () => {
    const rule = /^menubar,\s*menubar menu \{([^}]*)\}/m.exec(css)?.[1];
    expect(rule).toMatch(/^\s*background-color: @kyra_surface;$/m);
  });

  it("writes no other color", () => {
    expect(css.replace(/@define-color .+/g, "")).not.toMatch(/#[0-9a-f]{3,}\b|rgba?\(/i);
  });
});

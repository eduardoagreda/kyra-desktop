import { describe, expect, it } from "vitest";
import { cssVariables, palette, terminalFont, terminalTheme } from "./theme";

const components = import.meta.glob("../../**/*.svelte", { query: "?raw", import: "default", eager: true }) as Record<
  string,
  string
>;
const COLOR_LITERAL = /#[0-9a-fA-F]{3,8}\b|rgba?\(/;

describe("theme", () => {
  it("the terminal draws from the palette", () => {
    expect(terminalTheme.background).toBe(palette.canvas);
    expect(terminalTheme.foreground).toBe(palette.text);
    expect(terminalTheme.cursor).toBe(palette.accent);
  });

  it("the terminal text is smaller than xterm's 15px default, in the macOS monospace font", () => {
    expect(terminalFont.fontSize).toBe(13);
    expect(terminalFont.fontFamily.split(",")[0]).toBe('"SF Mono"');
  });

  it("declares one CSS variable per palette color, with its value", () => {
    const css = cssVariables();
    const declared = css.match(/--k-[a-z-]+:/g) ?? [];
    expect(declared.length).toBe(Object.keys(palette).length);
    expect(css).toContain(`--k-accent: ${palette.accent};`);
    expect(css).toContain(`--k-accent-strong: ${palette.accentStrong};`);
  });

  it("asks only Linux to draw its own controls dark", () => {
    expect(cssVariables(true)).toContain("color-scheme: dark;");
    expect(cssVariables(false)).not.toContain("color-scheme");
  });

  it("no component hardcodes a color outside the theme", () => {
    expect(Object.keys(components).length).toBeGreaterThanOrEqual(7);
    const offenders = Object.entries(components)
      .filter(([, source]) => COLOR_LITERAL.test(source))
      .map(([path]) => path);
    expect(offenders).toEqual([]);
  });
});

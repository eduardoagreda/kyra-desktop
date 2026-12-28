import { describe, expect, it } from "vitest";
import { SURFACES, cssVariables, palette, repoColor, terminalFont, terminalScrollbar, terminalTheme } from "./theme";

const components = import.meta.glob("../../**/*.svelte", { query: "?raw", import: "default", eager: true }) as Record<
  string,
  string
>;
const XTERM_ALPHA = /^#[0-9a-f]{8}$/;
const COLOR_LITERAL = /#[0-9a-fA-F]{3,8}\b|rgba?\(/;

describe("theme", () => {
  it("the terminal draws from the palette", () => {
    expect(terminalTheme.background).toBe(palette.canvas);
    expect(terminalTheme.foreground).toBe(palette.text);
    expect(terminalTheme.cursor).toBe(palette.accent);
  });

  it("the_scrollbar_uses_the_palette", () => {
    const { scrollbarSliderBackground, scrollbarSliderHoverBackground, scrollbarSliderActiveBackground } = terminalTheme;
    const bar = [scrollbarSliderBackground, scrollbarSliderHoverBackground, scrollbarSliderActiveBackground];
    for (const color of bar) expect(color?.slice(0, 7)).toBe(palette.muted);
    const [rest, hover, active] = bar.map((color) => parseInt(color!.slice(7), 16));
    expect(rest).toBeGreaterThan(0);
    expect(hover).toBeGreaterThan(rest);
    expect(active).toBeGreaterThan(hover);
    expect(active).toBeLessThan(255);
  });

  it("the_scrollbar_colours_are_in_a_form_xterm_reads", () => {
    expect(terminalTheme.scrollbarSliderBackground).toMatch(XTERM_ALPHA);
    expect(terminalTheme.scrollbarSliderHoverBackground).toMatch(XTERM_ALPHA);
    expect(terminalTheme.scrollbarSliderActiveBackground).toMatch(XTERM_ALPHA);
  });

  it("the_overview_ruler_draws_no_line", () => {
    expect(terminalTheme.overviewRulerBorder).toMatch(/^#[0-9a-f]{6}00$/);
  });

  it("the scrollbar is thinner than xterm's 14px, through the option the fit add-on reads", () => {
    expect(terminalScrollbar).toEqual({ overviewRuler: { width: 8 } });
  });

  it("the_selection_is_in_a_form_xterm_reads: the accent at the strength the rest of the app selects with", () => {
    expect(terminalTheme.selectionBackground).toMatch(XTERM_ALPHA);
    expect(terminalTheme.selectionBackground).toBe(`${palette.accent}59`);
    expect(palette.selection).toBe("rgb(135 103 237 / 35%)");
  });

  it("the terminal text is smaller than xterm's 15px default, in the macOS monospace font", () => {
    expect(terminalFont.fontSize).toBe(13);
    expect(terminalFont.fontFamily.split(",")[0]).toBe('"SF Mono"');
  });

  it("declares one CSS variable per palette color, with its value", () => {
    const css = cssVariables();
    const declared = css.match(/--k-[a-z-]+:/g) ?? [];
    expect(declared.length).toBe(Object.keys(palette).length + SURFACES.length);
    expect(css).toContain(`--k-accent: ${palette.accent};`);
    expect(css).toContain(`--k-accent-strong: ${palette.accentStrong};`);
  });

  it("every dialog stays solid whatever the window's opacity, so the terminal does not show through its text", () => {
    // Those that draw their own box; the others get it, solid, from the shared one.
    const dialogs = Object.entries(components).filter(([path, source]) => /Dialog\.svelte$/.test(path) && !source.includes("<NotesDialog"));
    expect(dialogs.length).toBeGreaterThanOrEqual(4);
    const seeThrough = dialogs
      .filter(([, source]) => !SURFACES.every((name) => source.includes(`--k-${name}: var(--k-solid-${name});`)))
      .map(([path]) => path);
    expect(seeThrough).toEqual([]);
  });

  it("the_documents_popover_is_solid: the file tree over the terminal stays readable at any opacity", () => {
    const [, source] = Object.entries(components).find(([path]) => path.endsWith("review/DocPane.svelte")) ?? [];
    const popover = source?.match(/\.popover \{[^}]*\}/)?.[0] ?? "";
    expect(SURFACES.filter((name) => !popover.includes(`--k-${name}: var(--k-solid-${name});`))).toEqual([]);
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

describe("the colors of the repos of a SOL", () => {
  it("tell four repos apart, then start again, none of them a color that already means something", () => {
    const four = [0, 1, 2, 3].map(repoColor);
    expect(new Set(four).size).toBe(4);
    expect(repoColor(4)).toBe(repoColor(0));
    const meaning = [palette.success, palette.danger, palette.attention, palette.accent, palette.addedText, palette.claude];
    for (const color of four) expect(meaning).not.toContain(color);
  });
});

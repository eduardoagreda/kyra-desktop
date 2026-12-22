// @vitest-environment happy-dom
import { expect, test } from "vitest";
import { applyGlass, hexWithAlpha, terminalBackground, terminalThemeAt, withAlpha } from "./glass";
import { SURFACES, cssVariables, palette, terminalTheme } from "./theme";

const spy = () => {
  const calls: string[] = [];
  return { calls, window: { glass: async () => void calls.push("glass"), clear: async () => void calls.push("clear") } };
};

test("a color at an opacity keeps its hue", () => {
  expect(withAlpha("#17161f", 70)).toBe("rgb(23 22 31 / 70%)");
});

test("below 100% the surfaces let the desktop through and the glass comes on", async () => {
  const root = document.createElement("div");
  const { calls, window } = spy();
  await applyGlass(70, root, window);
  expect(root.style.getPropertyValue("--k-canvas")).toBe(withAlpha(palette.canvas, 70));
  expect(root.style.getPropertyValue("--k-surface")).toBe(withAlpha(palette.surface, 70));
  expect(calls).toEqual(["glass"]);
  expect(terminalBackground(60)).toBe(`${palette.canvas}00`);
});

test("at 100% the window is as it always was", async () => {
  const root = document.createElement("div");
  const { calls, window } = spy();
  await applyGlass(70, root, window);
  await applyGlass(100, root, window);
  expect(root.style.getPropertyValue("--k-canvas")).toBe("");
  expect(calls).toEqual(["glass", "clear"]);
  expect(terminalBackground(100)).toBe(palette.canvas);
});

test("below 100% the glass thins each surface but never its solid copy, which keeps the opaque color", async () => {
  const root = document.createElement("div");
  const { window } = spy();
  await applyGlass(30, root, window);
  for (const name of SURFACES) {
    expect(root.style.getPropertyValue(`--k-${name}`)).not.toBe("");
    expect(root.style.getPropertyValue(`--k-${name}`)).not.toBe(palette[name]);
    expect(root.style.getPropertyValue(`--k-solid-${name}`)).toBe("");
    expect(cssVariables(false)).toContain(`--k-solid-${name}: ${palette[name]};`);
  }
});

test("a color at an opacity is still written as xterm reads it", () => {
  expect(hexWithAlpha("#17161f", 60)).toBe("#17161f99");
  expect(hexWithAlpha("#17161f", 0)).toBe("#17161f00");
});

const BAR = ["scrollbarSliderBackground", "scrollbarSliderHoverBackground", "scrollbarSliderActiveBackground"] as const;
const alpha = (color: string) => parseInt(color.slice(7), 16);

test("at 100% the terminal has its theme as written", () => {
  expect(terminalThemeAt(100)).toEqual(terminalTheme);
});

test("through glass the scrollbar fades less than the window, and stays visible", () => {
  for (const opacity of [90, 70, 30]) {
    const theme = terminalThemeAt(opacity);
    expect(theme.background).toBe(terminalBackground(opacity));
    expect(theme.foreground).toBe(terminalTheme.foreground);
    expect(theme.selectionBackground).toBe(terminalTheme.selectionBackground);
    for (const key of BAR) {
      const full = alpha(terminalTheme[key]);
      expect(theme[key]).toMatch(/^#[0-9a-f]{8}$/);
      expect(theme[key].slice(0, 7)).toBe(palette.muted);
      expect(alpha(theme[key])).toBeLessThan(full);
      expect(alpha(theme[key])).toBeGreaterThan((full * opacity) / 100);
    }
  }
});

test("the scrollbar loses half of what the window loses", () => {
  // 40% at rest: at 30% opacity the window loses 70 points, the bar 35% of its strength.
  expect(terminalThemeAt(30).scrollbarSliderBackground).toBe(hexWithAlpha(palette.muted, 26));
});

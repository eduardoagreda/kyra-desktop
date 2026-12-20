// @vitest-environment happy-dom
import { expect, test } from "vitest";
import { applyGlass, terminalBackground, withAlpha } from "./glass";
import { SURFACES, cssVariables, palette } from "./theme";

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

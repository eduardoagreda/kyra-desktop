import { expect, test, vi } from "vitest";
import { palette } from "../../platform/theme";
import { FakeWorker } from "./fakeworker";
import { tokenize } from "./highlight";

type Rgb = [number, number, number];

/** `#rrggbb`, or `rgb(r g b / a%)` laid over `under`. */
function rgb(color: string, under: Rgb = [0, 0, 0]): Rgb {
  if (color.startsWith("#")) return [1, 3, 5].map((i) => parseInt(color.slice(i, i + 2), 16)) as Rgb;
  const [r, g, b, alpha] = color.match(/[\d.]+/g)!.map(Number);
  return [r, g, b].map((channel, i) => (channel * alpha + under[i] * (100 - alpha)) / 100) as Rgb;
}
function luminance(color: Rgb): number {
  const [r, g, b] = color.map((channel) => {
    const c = channel / 255;
    return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}
/** WCAG contrast; 4.5 is enough for small text. */
function contrast(a: Rgb, b: Rgb): number {
  const [dark, light] = [luminance(a), luminance(b)].sort((x, y) => x - y);
  return (light + 0.05) / (dark + 0.05);
}

const canvas = rgb(palette.canvas);
const added = rgb(palette.addedLine, canvas);
const removed = rgb(palette.removedLine, canvas);

test("code, line numbers and signs can be read on added and removed lines", () => {
  for (const line of [canvas, added, removed]) {
    expect(contrast(rgb(palette.text), line)).toBeGreaterThanOrEqual(4.5);
    expect(contrast(rgb(palette.muted), line)).toBeGreaterThanOrEqual(4.5);
  }
  expect(contrast(rgb(palette.addedText), added)).toBeGreaterThanOrEqual(4.5);
  expect(contrast(rgb(palette.removedText), removed)).toBeGreaterThanOrEqual(4.5);
});

test("the counts can be read in the list, also on the open file", () => {
  const list = rgb(palette.surface);
  for (const row of [list, rgb(palette.selection, list)]) {
    expect(contrast(rgb(palette.addedText), row)).toBeGreaterThanOrEqual(4.5);
    expect(contrast(rgb(palette.removedText), row)).toBeGreaterThanOrEqual(4.5);
    expect(contrast(rgb(palette.text), row)).toBeGreaterThanOrEqual(4.5);
  }
  expect(contrast(rgb(palette.muted), list)).toBeGreaterThanOrEqual(4.5);
});

test("an added line looks different from a removed one and from the rest", () => {
  expect(new Set([canvas, added, removed].map(String)).size).toBe(3);
});

test("every syntax color can be read on a plain and on an added line", async () => {
  vi.stubGlobal("Worker", FakeWorker);
  const code = [
    "/** Doc @param a */",
    "import { b } from 'c'; // why",
    "export abstract class A<T> extends B implements C { private readonly x?: string = `a ${1 + 2} \\n`; }",
    "async function f(a: number, ...b: any[]) { if (!a) throw new Error(/r+[a-z]/g); return null ?? this.x(true); }",
    "@decorator enum D { E = 0x1F }",
  ].join("\n");
  const colors = new Set((await tokenize(code, "a.tsx"))!.flat().map((token) => token.color));
  expect(colors.size).toBeGreaterThan(6);
  for (const color of colors) {
    expect(contrast(rgb(color), canvas), color).toBeGreaterThanOrEqual(4.5);
    expect(contrast(rgb(color), added), color).toBeGreaterThanOrEqual(4.5);
  }
});

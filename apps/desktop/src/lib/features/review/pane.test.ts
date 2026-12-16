import { expect, test } from "vitest";
import type { Line } from "../../platform/review";
import { changeAt, columns, createPosition, jumpAfter } from "./pane";
import { ROW_PX } from "./window";

const line = (text: string): Line => ({ kind: "same", old: 1, new: 1, text });

/** An element that can't scroll past `max`, as the browser does it. */
function element(max: number) {
  let top = 0;
  return {
    get scrollTop() {
      return top;
    },
    set scrollTop(value: number) {
      top = Math.max(0, Math.min(value, max));
    },
  };
}
function harness(max = 10_000) {
  const reports: number[] = [];
  const pane = element(max);
  return { pane, reports, position: createPosition((top) => reports.push(top)) };
}

test("the pane lands where the review says, and that is not told back", () => {
  const { pane, reports, position } = harness();
  position.move(pane, pane.scrollTop, 900);
  position.scrolled(pane.scrollTop);
  expect([pane.scrollTop, reports]).toEqual([900, []]);
});

test("what the user scrolls is told once", () => {
  const { pane, reports, position } = harness();
  pane.scrollTop = 50;
  position.scrolled(pane.scrollTop);
  position.scrolled(pane.scrollTop);
  expect(reports).toEqual([50]);
});

test("a place past the end is told as the one the pane could reach", () => {
  const { pane, reports, position } = harness(700);
  position.move(pane, 0, 900);
  expect([pane.scrollTop, reports]).toEqual([700, [700]]);
  position.move(pane, 700, 700);
  expect(pane.scrollTop).toBe(700);
});

test("a scroll the review has not heard of yet is kept when the file is refreshed", () => {
  const { pane, reports, position } = harness();
  position.move(pane, 0, 900);
  pane.scrollTop = 930;
  // Two lines were added above.
  position.move(pane, pane.scrollTop, 900 + 2 * ROW_PX);
  expect([pane.scrollTop, reports]).toEqual([966, [966]]);
});

test("a refresh that moves nothing leaves the pane alone", () => {
  const { pane, position } = harness();
  position.move(pane, 0, 900);
  let writes = 0;
  position.move({ get scrollTop() { return 900; }, set scrollTop(_) { writes++; } }, 900, 900);
  expect(writes).toBe(0);
});

test("the bounce above the first line is not a place", () => {
  const { reports, position } = harness();
  position.scrolled(-30);
  position.scrolled(0);
  expect(reports).toEqual([]);
});

test("the change in view is the one jumped to, also when the pane could not bring it to the top", () => {
  expect(changeAt(40 * ROW_PX + 5, null)).toBe(40);
  const jump = { row: 98, top: 80 * ROW_PX };
  expect(changeAt(80 * ROW_PX, jump)).toBe(98);
  expect(changeAt(79 * ROW_PX, jump)).toBe(79);
});

/** `+` added, anything else unchanged. */
const file = (...rows: string[]) =>
  rows.map((row): Line => (row[0] === "+" ? { kind: "add", old: null, new: 1, text: row.slice(1) } : line(row)));

test("a refresh keeps the change jumped to, wherever it went", () => {
  const before = file("a", "b", "+c", "d", "+e", "f");
  const jump = { row: 4, top: 20 };
  expect(jumpAfter(jump, before, file("x", "y", "a", "b", "+c", "d", "+e", "f"), 20, 56)).toEqual({ row: 6, top: 56 });
  // A line more at the start of the change, and another text in it.
  expect(jumpAfter(jump, before, file("a", "b", "+c", "d", "+new", "+e", "f"), 20, 20)).toEqual({ row: 4, top: 20 });
  expect(jumpAfter(jump, before, file("a", "b", "+c", "d", "+other", "f"), 20, 20)).toEqual({ row: 4, top: 20 });
});

test("a refresh forgets a change that is gone, or that the user scrolled away from", () => {
  const before = file("a", "+b", "c");
  expect(jumpAfter(null, before, before, 20, 20)).toBeNull();
  expect(jumpAfter({ row: 1, top: 20 }, before, file("a", "b", "c"), 20, 20)).toBeNull();
  expect(jumpAfter({ row: 1, top: 20 }, before, [], 20, 0)).toBeNull();
  expect(jumpAfter({ row: 1, top: 20 }, before, before, 38, 38)).toBeNull();
});

test("the widest line counts tabs to their stop and wide letters as two", () => {
  expect(columns([])).toBe(0);
  expect(columns([line("abc"), line("a")])).toBe(3);
  expect(columns([line("\ta")])).toBe(5);
  expect(columns([line("abc\td")])).toBe(5);
  expect(columns([line("日本")])).toBe(4);
  expect(columns([line("é")])).toBe(1);
});

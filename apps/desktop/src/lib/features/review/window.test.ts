import { expect, test } from "vitest";
import type { Line } from "../../platform/review";
import { ROW_PX, changeStarts, keepPlace, nextChange, previousChange, visibleRows } from "./window";

/** Numbers the lines the way the backend does: `+` added, `-` removed, `~` a gap, anything else unchanged. */
function lines(...rows: string[]): Line[] {
  let [before, now] = [0, 0];
  return rows.map((row) => {
    const text = row.slice(1);
    if (row[0] === "+") return { kind: "add", old: null, new: ++now, text };
    if (row[0] === "-") return { kind: "del", old: ++before, new: null, text };
    if (row[0] === "~") return { kind: "gap", old: null, new: null, text: "" };
    return { kind: "same", old: ++before, new: ++now, text: row };
  });
}
const numbered = (count: number, prefix = "line ") => Array.from({ length: count }, (_, i) => `${prefix}${i}`);
const textAt = (view: Line[], scrollTop: number) => view[Math.floor(scrollTop / ROW_PX)].text;

test("only the rows on screen are drawn, with some to spare on each side", () => {
  expect(visibleRows(1000, 100 * ROW_PX, 10 * ROW_PX, 5)).toEqual({ from: 95, to: 115 });
  expect(visibleRows(1000, 100 * ROW_PX + 1, 10 * ROW_PX, 0)).toEqual({ from: 100, to: 111 });
});

test("the rows to draw never leave the file", () => {
  expect(visibleRows(0, 500, 300)).toEqual({ from: 0, to: 0 });
  expect(visibleRows(20, -50, 10 * ROW_PX, 0)).toEqual({ from: 0, to: 10 });
  expect(visibleRows(20, 0, 100 * ROW_PX, 3)).toEqual({ from: 0, to: 20 });
});

test("a scroll past the end shows the last screen, not an empty one", () => {
  expect(visibleRows(20, 9000 * ROW_PX, 10 * ROW_PX, 0)).toEqual({ from: 10, to: 20 });
});

test("each run of added and removed lines starts once", () => {
  expect(changeStarts(lines("-a", "+b", "c", "+d", "~", "-e"))).toEqual([0, 3, 5]);
  expect(changeStarts(lines("a", "b"))).toEqual([]);
  expect(changeStarts([])).toEqual([]);
});

test("the next and the previous change are strictly after and before the row", () => {
  const starts = [2, 8, 20];
  expect([0, 2, 10, 20].map((row) => nextChange(starts, row))).toEqual([2, 8, 20, null]);
  expect([2, 3, 20, 99].map((row) => previousChange(starts, row))).toEqual([null, 2, 8, 20]);
  expect([nextChange([], 0), previousChange([], 0)]).toEqual([null, null]);
});

test("lines inserted above push the reading position down by as much", () => {
  const before = lines(...numbered(50));
  const after = lines(...numbered(10, "+new "), ...numbered(50));
  expect(keepPlace(before, after, 20 * ROW_PX + 7)).toBe(30 * ROW_PX + 7);
});

test("lines removed above pull it up, and changes below leave it alone", () => {
  const before = lines(...numbered(50));
  expect(keepPlace(before, before.slice(5), 20 * ROW_PX)).toBe(15 * ROW_PX);
  expect(keepPlace(before, lines(...numbered(40), "+x", "+y"), 20 * ROW_PX + 3)).toBe(20 * ROW_PX + 3);
});

test("a line above an edit stays, also when the edit brings the same text", () => {
  const before = lines("-x", "-y", "twin", "a", "b");
  const after = lines("-x", "-y", "twin", "+twin", "b");
  expect(keepPlace(before, after, 2 * ROW_PX)).toBe(2 * ROW_PX);
  expect(keepPlace(lines("twin", "a", "b", "c"), lines("twin", "a", "+twin", "c"), 0)).toBe(0);
});

test("a line whose text repeats keeps its place when lines are inserted above", () => {
  const body = ["a", "}", "b", "}", "c", "}", "d"];
  const after = lines("+1", "+2", ...body);
  const kept = keepPlace(lines(...body), after, 3 * ROW_PX);
  expect(kept).toBe(5 * ROW_PX);
});

test("between two edits the same text nearest to the old line number wins", () => {
  const before = lines("top", "x", "x", "target", "y", "end");
  const after = lines("target", "+n", "+n", "+n", "target", "+n", "+n", "+n", "target", "+END");
  expect(keepPlace(before, after, 3 * ROW_PX)).toBe(4 * ROW_PX);
});

test("a line that is gone leaves the view where it was, not at a twin outside the edit", () => {
  const rest = [...numbered(20, "tail "), "twin", "end"];
  const before = lines(...numbered(30), "twin", ...rest);
  const replaced = lines(...numbered(30), "+other", ...rest);
  expect(keepPlace(before, replaced, 30 * ROW_PX + 4)).toBe(30 * ROW_PX + 4);
  const removed = lines(...numbered(30), ...rest);
  expect(textAt(removed, keepPlace(before, removed, 30 * ROW_PX))).toBe("tail 0");
});

test("lines that are gone down to the end leave the view at the last line", () => {
  expect(keepPlace(lines(...numbered(50)), lines(...numbered(10)), 40 * ROW_PX)).toBe(9 * ROW_PX);
});

test("a removed line and a gap can be the first visible line", () => {
  const before = lines("a", "-old", "b", "~", "c");
  const after = lines("+1", "a", "-old", "b", "~", "c");
  expect(keepPlace(before, after, ROW_PX)).toBe(2 * ROW_PX);
  expect(keepPlace(before, after, 3 * ROW_PX)).toBe(4 * ROW_PX);
});

test("empty files and a scroll outside the file do not fail", () => {
  const some = lines("a", "b", "c");
  expect(keepPlace([], some, 90)).toBe(0);
  expect(keepPlace(some, [], 90)).toBe(0);
  expect(keepPlace(some, some, -40)).toBe(0);
  expect(textAt(some, keepPlace(some, some, 9000))).toBe("c");
});

test("50,000 lines stay fast, also when they are all the same", () => {
  const before = lines("first", ...Array(50_000).fill("}"), "last");
  const after = lines("+FIRST", ...Array(50_010).fill("}"), "+LAST");
  const started = performance.now();
  keepPlace(before, after, 25_000 * ROW_PX);
  const starts = changeStarts(after);
  nextChange(starts, 25_000);
  visibleRows(after.length, 25_000 * ROW_PX, 900);
  expect(performance.now() - started).toBeLessThan(200);
});

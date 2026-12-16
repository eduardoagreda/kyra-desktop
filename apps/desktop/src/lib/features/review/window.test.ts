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

test("rows of another height are counted by it", () => {
  expect(visibleRows(1000, 100 * 22, 10 * 22, 5, 22)).toEqual({ from: 95, to: 115 });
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

test("between two edits a repeated line keeps its own place, not that of a closer twin", () => {
  const block = (name: string) => [`fn ${name}() {`, "  match self {", "  }", "}", ""];
  const before = lines("use a;", ...block("one"), ...block("two"), ...block("three"), "end");
  const after = lines(
    "use a;", ...numbered(5, "+import "), ...block("one"), ...block("two"), "+more", ...block("three"), "+END",
  );
  // Every line of `two`, and its twins in the other functions are as near as 5 rows.
  for (const row of [6, 7, 8, 9, 10]) {
    expect(keepPlace(before, after, row * ROW_PX + 4)).toBe((row + 5) * ROW_PX + 4);
  }
});

test("lines told apart only by the lines around them keep their place", () => {
  const before = lines("a", "x", "}", "x", "only here", "x", "}", "x", "z");
  const after = lines("+A", "+x", "+}", "x", "}", "x", "only here", "x", "}", "x", "+Z");
  expect([1, 2, 3, 5, 6, 7].map((row) => keepPlace(before, after, row * ROW_PX) / ROW_PX)).toEqual([3, 4, 5, 7, 8, 9]);
});

test("an edited top line is held by its nearest neighbour that is still there", () => {
  const before = lines(...numbered(40));
  const edit = (at: number) => {
    const rows = numbered(40);
    rows[at] = "+edited";
    return lines(...numbered(7, "+new "), ...rows, "+last");
  };
  expect(keepPlace(before, edit(20), 20 * ROW_PX + 5)).toBe(27 * ROW_PX + 5);
});

test("a removed top line leaves the lines below it where they were on screen", () => {
  const rest = [...numbered(20, "tail "), "twin", "end"];
  const before = lines(...numbered(30), "twin", ...rest);
  const removed = lines("+new", ...numbered(30), ...rest);
  const row = keepPlace(before, removed, 30 * ROW_PX) / ROW_PX;
  expect(removed[row + 1].text).toBe("tail 0");
});

test("the nearest neighbour can be above or below, and the start of the file is none", () => {
  const before = lines("top", "a", "b", "c", "d", "e", "bottom");
  const after = lines("+0", "top", "+1", "+2", "+3", "bottom", "+9");
  expect(keepPlace(before, after, 2 * ROW_PX)).toBe(3 * ROW_PX);
  expect(keepPlace(before, after, 5 * ROW_PX)).toBe(4 * ROW_PX);
  expect(keepPlace(lines("a", "b", "c", "kept"), lines("+1", "+2", "+3", "+4", "+5", "kept"), 0)).toBe(2 * ROW_PX);
});

test("a file with nothing left of it keeps the row while there is one", () => {
  expect(keepPlace(lines(...numbered(30)), lines(...numbered(30, "+new ")), 12 * ROW_PX + 3)).toBe(12 * ROW_PX + 3);
  expect(keepPlace(lines(...numbered(30)), lines("+a", "+b"), 12 * ROW_PX)).toBe(ROW_PX);
});

test("gaps are never taken for one another", () => {
  const before = lines("a", "b", "~", "m", "n", "~", "y", "z");
  const after = lines("+0", "~", "a", "b", "~", "m", "n", "~", "y", "+Z");
  expect([2, 5].map((row) => keepPlace(before, after, row * ROW_PX) / ROW_PX)).toEqual([4, 7]);
  const rewritten = lines("+A", "+B", "+C", "~", "+D");
  expect(keepPlace(lines("a", "~", "b", "c", "d"), rewritten, ROW_PX)).toBe(ROW_PX);
});

test("a line that moved elsewhere doesn't drag the others along", () => {
  const before = lines("+0", "a", "b", "moved", "o1", "o2", "o3", "o4", "c", "d", "end");
  const after = lines("+1", "+2", "a", "b", "+n1", "+n2", "+n3", "+n4", "c", "d", "moved", "+END");
  expect(keepPlace(before, after, 4 * ROW_PX)).toBe(5 * ROW_PX);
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

/** Lines that tell apart only once the ones before them are paired: one more step of the search for each three. */
function chained(count: number, noise: string): string[] {
  const rows = ["t0", "unique", noise];
  for (let i = 1; rows.length < count; i++) rows.push(`t${i}`, `t${i - 1}`, noise);
  return rows;
}

test.each<[string, string[], string[]]>([
  ["all the same", ["first", ...Array(50_000).fill("}"), "last"], ["+FIRST", ...Array(50_010).fill("}"), "+LAST"]],
  ["rewritten whole", numbered(50_000), numbered(50_000, "+new ")],
  ["a line added before each", numbered(50_000), numbered(50_000).flatMap((row, i) => [`+new ${i}`, row]).concat("+end")],
  ["in reverse order", numbered(50_000), numbered(50_000).reverse()],
  ["paired one by one", chained(50_000, "n"), chained(50_000, "m")],
])("50,000 lines stay fast: %s", (_, old, now) => {
  const [before, after] = [lines(...old), lines(...now)];
  // The best of a few tries: another program can slow down one of them, a quadratic algorithm is slow in all.
  let best = Infinity;
  for (let i = 0; i < 3 && best >= 500; i++) {
    const started = performance.now();
    keepPlace(before, after, 25_000 * ROW_PX);
    const starts = changeStarts(after);
    nextChange(starts, 25_000);
    visibleRows(after.length, 25_000 * ROW_PX, 900);
    best = Math.min(best, performance.now() - started);
  }
  expect(best).toBeLessThan(500);
}, 60_000);

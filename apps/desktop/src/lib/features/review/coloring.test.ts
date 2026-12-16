import { afterEach, expect, test, vi } from "vitest";
import type { FileView, Line } from "../../platform/review";
import { COLOR_LIMIT, createColoring, type RowColors } from "./coloring";
import { FakeWorker } from "./fakeworker";
import { tokenize, type Token } from "./highlight";

const tick = () => new Promise((resolve) => setTimeout(resolve, 0));
afterEach(() => vi.restoreAllMocks());

/** `+` added, `-` removed, `~` a gap, anything else unchanged. */
function view(rows: string[], partial = false): FileView {
  let [before, now] = [0, 0];
  const lines = rows.map((row): Line => {
    const text = row.slice(1);
    if (row[0] === "+") return { kind: "add", old: null, new: ++now, text };
    if (row[0] === "-") return { kind: "del", old: ++before, new: null, text };
    if (row[0] === "~") return { kind: "gap", old: null, new: null, text: "" };
    return { kind: "same", old: ++before, new: ++now, text: row };
  });
  return { kind: "text", lines, partial };
}
const painted = (code: string, color: string) => code.split("\n").map((text): Token[] => [{ text, color }]);

/** Colors whose every answer the test gives. */
function harness() {
  const asked: { code: string; signal: AbortSignal; resolve: (t: Token[][] | null) => void; reject: (e: Error) => void }[] = [];
  let rows: RowColors = [];
  const coloring = createColoring(
    "a.ts",
    (next) => (rows = next),
    (code, _, signal) => new Promise((resolve, reject) => asked.push({ code, signal: signal!, resolve, reject })),
  );
  async function answer(index: number, color: string) {
    asked[index].resolve(painted(asked[index].code, color));
    await tick();
  }
  return { coloring, asked, answer, colors: () => Array.from(rows, (row) => row?.[0].color) };
}

test("the file on disk is what is colored, and removed lines have no color", async () => {
  const h = harness();
  h.coloring.show(view(["a", "-old", "+new", "b"]));
  expect(h.asked.map((a) => a.code)).toEqual(["a\nnew\nb"]);
  expect(h.colors()).toEqual([]);
  await h.answer(0, "red");
  expect(h.colors()).toEqual(["red", undefined, "red", "red"]);
});

test("a comment goes on across removed lines, and one that was removed does not color what follows", async () => {
  vi.stubGlobal("Worker", FakeWorker);
  let rows: RowColors = [];
  const coloring = createColoring("a.ts", (next) => (rows = next), tokenize);
  coloring.show(view(["/* a", "-*/ const no = 1;", "still a comment */", "-/* removed", "const yes = 1;"]));
  await vi.waitFor(() => expect(rows).toHaveLength(5));
  expect(rows[2]![0].color).toBe(rows[0]![0].color);
  expect(rows[4]![0]).toMatchObject({ text: "const" });
  expect(rows[4]![0].color).not.toBe(rows[0]![0].color);
});

test("a late answer never colors a newer version", async () => {
  const h = harness();
  h.coloring.show(view(["a", "b"]));
  h.coloring.show(view(["+x", "a", "b"]));
  expect(h.asked[0].signal.aborted).toBe(true);
  await h.answer(0, "old");
  expect(h.colors()).not.toContain("old");
  await h.answer(1, "new");
  await h.answer(0, "old");
  expect(h.colors()).toEqual(["new", "new", "new"]);
});

test("a new version keeps the colors of the lines it still has until its own arrive", async () => {
  const h = harness();
  h.coloring.show(view(["a", "b"]));
  await h.answer(0, "one");
  h.coloring.show(view(["+x", "a", "-b"]));
  expect(h.colors()).toEqual([undefined, "one", undefined]);
  await h.answer(1, "two");
  expect(h.colors()).toEqual(["two", "two", undefined]);
});

test("the same version is not colored twice", () => {
  const h = harness();
  const same = view(["a"]);
  h.coloring.show(same);
  h.coloring.show(same);
  expect(h.asked).toHaveLength(1);
});

test("nothing is colored in a removed file, a binary, a part of a file or one over the limit", async () => {
  const h = harness();
  const half = "x".repeat(COLOR_LIMIT / 2);
  for (const plain of [view(["-a"]), view([]), { kind: "binary" } as const, view(["a", "~", "b"], true), view([half, half])]) {
    h.coloring.show(plain);
  }
  expect(h.asked).toHaveLength(0);
  h.coloring.show(view([half, half.slice(1)]));
  expect(h.asked).toHaveLength(1);
});

test("a file that grows over the limit loses its colors", async () => {
  const h = harness();
  h.coloring.show(view(["a"]));
  await h.answer(0, "one");
  h.coloring.show(view(["a", "x".repeat(COLOR_LIMIT)]));
  expect(h.colors()).toEqual([]);
});

test("a language that is not known or can't be loaded leaves the file plain", async () => {
  const logged = vi.spyOn(console, "error").mockImplementation(() => {});
  const h = harness();
  h.coloring.show(view(["a"]));
  h.asked[0].resolve(null);
  await tick();
  expect([h.colors(), logged.mock.calls.length]).toEqual([[], 0]);
  h.coloring.show(view(["b"]));
  h.asked[1].reject(new Error("no such file"));
  await tick();
  expect([h.colors(), logged.mock.calls.length]).toEqual([[], 1]);
});

test("nothing arrives after it is stopped", async () => {
  const h = harness();
  h.coloring.show(view(["a"]));
  h.coloring.stop();
  expect(h.asked[0].signal.aborted).toBe(true);
  await h.answer(0, "late");
  expect(h.colors()).toEqual([]);
});

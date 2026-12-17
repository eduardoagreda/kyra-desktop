import { expect, test } from "vitest";
import type { EvidenceRun } from "../../platform/review";
import { capturesOf, label, onlyPlace, placeIn, summary } from "./evidence";

const item = (name: string) => ({ name, path: `/e/${name}`, test: null });
const run = (over: Partial<EvidenceRun> = {}): EvidenceRun => ({
  name: "qa", place: "overrides", latestMs: new Date(2026, 10, 26, 12).getTime(), videos: [item("v")],
  tests: [{ title: "A", captures: [item("1"), item("2")] }, { title: null, captures: [item("3")] }],
  ...over,
});

test("a run says its day, what it has, and its place only when there are several", () => {
  expect(summary(run(), false)).toBe("26 Nov · 3 captures · 1 video");
  expect(summary(run({ tests: [] }), true)).toBe("overrides · 26 Nov · 1 video");
  expect(onlyPlace({ sols: [], runs: [run(), run({ name: "b" })] })).toBe("overrides");
  expect(onlyPlace({ sols: [], runs: [run(), run({ place: "wt" })] })).toBeNull();
});

test("the captures of a run keep their order and their test", () => {
  expect(capturesOf(run()).map(({ item, title }) => [item.name, title])).toEqual([["1", "A"], ["2", "A"], ["3", null]]);
});

test("the list names the SOLs, and each checkout keeps its own place", () => {
  expect(label({ sols: ["1234", "5678"], runs: [] })).toBe("Evidence · SOL-1234, SOL-5678");
  placeIn("/a").open = true;
  expect([placeIn("/a").open, placeIn("/b").open]).toEqual([true, false]);
});

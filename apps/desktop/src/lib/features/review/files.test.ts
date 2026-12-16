import { expect, test } from "vitest";
import type { ChangedFile } from "../../platform/review";
import { groups, heading, nameParts, totals } from "./files";

function entry(path: string, over: Partial<ChangedFile> = {}): ChangedFile {
  return { path, oldPath: null, kind: "modified", uncommitted: true, added: 1, removed: 0, stamp: "1", ...over };
}

test("the heading says what the changes are compared with", () => {
  expect(heading({ commit: "c", label: "origin/main" })).toBe("Changes vs origin/main");
  expect(heading({ commit: "c", label: null })).toBe("Uncommitted changes");
});

test("uncommitted files go first and an empty group is not shown", () => {
  const [a, b, c] = [entry("a", { uncommitted: false }), entry("b"), entry("c", { uncommitted: false })];
  expect(groups([a, b, c])).toEqual([
    { title: "Uncommitted", files: [b] },
    { title: "Committed on this branch", files: [a, c] },
  ]);
  expect(groups([a]).map((group) => group.title)).toEqual(["Committed on this branch"]);
  expect(groups([])).toEqual([]);
});

test("files whose lines were not counted add nothing to the totals", () => {
  const files = [entry("a", { added: 3, removed: 2 }), entry("b.png", { added: null, removed: null }), entry("c")];
  expect(totals(files)).toEqual({ added: 4, removed: 2 });
});

test("a path is its folder and its name", () => {
  expect(nameParts("src/lib/a.ts")).toEqual({ folder: "src/lib/", name: "a.ts" });
  expect(nameParts("README.md")).toEqual({ folder: "", name: "README.md" });
});

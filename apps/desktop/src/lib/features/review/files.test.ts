import { afterEach, expect, test } from "vitest";
import { setLanguage } from "../../i18n/language.svelte";
import { en } from "../../i18n/messages/review";
import type { ChangedFile } from "../../platform/review";
import { drawnFiles, groups, LOOKING, NO_CHANGES, NOT_A_REPO, PENDING, RETRY, say, hasCode, hasReview, hasView, heading, inMainText, LIST_ROW_PX, nameParts, problemOf, scrollToShow, totals, wholeLabel } from "./files";

afterEach(() => setLanguage("en"));

function entry(path: string, over: Partial<ChangedFile> = {}): ChangedFile {
  return { path, oldPath: null, kind: "modified", uncommitted: true, added: 1, removed: 0, stamp: "1", ...over };
}

test("the heading says what the changes are compared with", () => {
  expect(heading({ commit: "c", label: "origin/main", unusual: false })).toBe("Changes vs origin/main");
  expect(heading({ commit: "c", label: null, unusual: false })).toBe("Uncommitted changes");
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

test("a checkout that could not be looked for is told over what was known of the folder before", () => {
  const retry = "Could not read the changes. Kyra will try again.";
  expect(problemOf({ root: null, problem: "Not a git repository" }, false)).toBe("Not a git repository");
  expect(problemOf({ root: null, problem: "Not a git repository" }, true)).toBe(retry);
  expect(problemOf({ root: "/r", problem: null }, true)).toBe(retry);
  expect(problemOf({ root: "/r", problem: "Other" }, true)).toBe("Other");
  expect(problemOf({ root: "/r", problem: null }, false)).toBeNull();
});

test("there is code to show while something changed", () => {
  const base = { commit: "c", label: null, unusual: false };
  expect(hasCode({ changes: { base, head: "h", documents: [], files: [entry("a")] } })).toBe(true);
  expect(hasCode({ changes: { base, head: "h", documents: [], files: [] } })).toBe(false);
  expect(hasCode({ changes: null })).toBe(false);
});

test("of a long group only the files on screen are drawn, and the one with the focus with its neighbours", () => {
  const drawn = drawnFiles(20_000, 1000 * LIST_ROW_PX, 10 * LIST_ROW_PX, 5);
  expect(drawn.slice(0, 4)).toEqual([4, 5, 6, 980]);
  expect([drawn.at(-1), drawn.length]).toEqual([1029, 53]);
  expect(drawnFiles(3, 0, 100, 2)).toEqual([0, 1, 2]);
  expect(drawnFiles(3, 0, 100, null)).toEqual([0, 1, 2]);
  // The focus is on the file just before this group, or just after it.
  expect(drawnFiles(20_000, 1000 * LIST_ROW_PX, 10 * LIST_ROW_PX, -1)[0]).toBe(0);
  expect(drawnFiles(20_000, 0, 10 * LIST_ROW_PX, 20_000).at(-1)).toBe(19_999);
});

test("the list scrolls no more than it takes to show a file", () => {
  const at = (row: number) => row * LIST_ROW_PX;
  expect(scrollToShow(at(5), at(3), at(4))).toBe(at(3));
  expect(scrollToShow(at(1), at(3), at(4))).toBe(at(1));
  expect(scrollToShow(at(9), at(3), at(4))).toBe(at(6));
});

test("with a base that is not the usual one the texts do not say 'vs' or 'this branch'", () => {
  const usual = { commit: "c", label: "main", unusual: false };
  expect(heading(usual)).toBe("Changes vs main");
  expect(heading({ ...usual, label: null })).toBe("Uncommitted changes");
  expect(heading({ ...usual, unusual: true })).toBe("Changes to review");
  expect(heading({ ...usual, label: null, unusual: true })).toBe("Changes to review");
  const files = [entry("a.ts"), entry("b.ts", { uncommitted: false })];
  expect(groups(files).map((group) => group.title)).toEqual(["Uncommitted", "Committed on this branch"]);
  expect(groups(files, true).map((group) => group.title)).toEqual(["Uncommitted", "Committed"]);
});

test("the review has something to show with changes, or with a document that matches the lane", () => {
  const changes = { base: { commit: "c", label: null, unusual: false }, head: "h", documents: [], files: [entry("a")] };
  const doc = (matches: boolean) => ({ path: "odd/a.md", oldPath: null, source: "worktree", matches, changed: false, recentMs: null, notInMain: false, stamp: "1" }) as const;
  expect(hasReview({ changes, docs: [] })).toBe(true);
  expect(hasReview({ changes: null, docs: [doc(false), doc(true)] })).toBe(true);
  expect(hasReview({ changes: { ...changes, files: [] }, docs: [doc(true)] })).toBe(true);
  expect(hasReview({ changes: { ...changes, files: [] }, docs: [doc(false)] })).toBe(false);
  // Changed by the branch, so it is not among the changes: without it here nobody would see it.
  expect(hasReview({ changes: { ...changes, files: [] }, docs: [{ ...doc(false), changed: true }] })).toBe(true);
  expect(hasReview({ changes: null, docs: [] })).toBe(false);
});

test("the switch says what it shows: without a main branch to compare with, only what has no commit", () => {
  const base = (label: string | null) => ({ commit: "c", label, unusual: false });
  expect(wholeLabel(base("origin/main"), false)).toBe("Show whole branch");
  expect(wholeLabel(base("origin/main"), true)).toBe("Back to what is left to review");
  expect(wholeLabel(base(null), false)).toBe("Show all uncommitted");
  expect(heading(base("origin/main"), true)).toBe("Whole branch vs origin/main");
  expect(heading(base(null), true)).toBe("All uncommitted changes");
});

test("the tag says how much of the branch is in main, and as of when", () => {
  const base = { commit: "c", label: "origin/main", unusual: false };
  const date = (ms: number) => `at ${ms}`;
  const text = (files: number, total: number, asOfMs: number | null = 5, label: string | null = "origin/main") =>
    inMainText({ ...base, label }, { files, total, asOfMs }, date);
  expect(text(27, 27)?.text).toBe("In main");
  expect(text(21, 32)?.text).toBe("21 of 32 in main");
  expect(text(0, 5)?.text).toBe("Not in main");
  expect(text(0, 5, 5, "origin/master")?.text).toBe("Not in master");
  expect(text(0, 5, null, "main")).toEqual({ text: "Not in main", title: "The whole branch compared with main" });
  expect(text(1, 1)?.title).toBe("The whole branch compared with origin/main, last fetched at 5");
  expect(inMainText(base, null, date)).toBeNull();
  expect(text(1, 1, 5, null)).toBeNull();
});

test("what the review says is in the language on screen; what is not its own stays as it came", () => {
  setLanguage("es");
  expect(heading({ commit: "c", label: "origin/main", unusual: false })).toBe("Cambios vs origin/main");
  expect(wholeLabel({ commit: "c", label: null, unusual: false }, false)).toBe("Mostrar todo lo que no tiene commit");
  expect(groups([entry("a")]).map((group) => group.title)).toEqual(["Sin commit"]);
  expect(inMainText({ commit: "c", label: "origin/main", unusual: false }, { files: 1, total: 3, asOfMs: null }, String)?.text).toBe("1 de 3 en main");
  expect(say(NOT_A_REPO)).toBe("No es un repositorio git");
  expect(say("fatal: something from git")).toBe("fatal: something from git");
  setLanguage("en");
  for (const text of [NOT_A_REPO, RETRY, PENDING, LOOKING, NO_CHANGES]) expect(say(text)).toBe(text);
  expect(Object.values(en)).toContain(NO_CHANGES);
});

test("a document opened by its path, or why it could not be, is something to show by itself", () => {
  const doc = { path: "/p/a.md", root: "/p", name: "a.md", repo: null, stamp: "1", text: "" };
  expect(hasView({ changes: null, docs: [], loose: { doc, scrollTop: 0 }, looseProblem: null })).toBe(true);
  expect(hasView({ changes: null, docs: [], loose: null, looseProblem: "no" })).toBe(true);
  expect(hasView({ changes: null, docs: [], loose: null, looseProblem: null })).toBe(false);
});

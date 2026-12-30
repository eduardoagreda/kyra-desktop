import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { LaneReview } from "./review";
import { createSpace, LOOKING, LOOKING_MS, NOTICE_MS, PENDING, SETTLE_MS, type Space } from "./space";

beforeEach(() => void vi.useFakeTimers());
afterEach(() => void vi.useRealTimers());

const entry = { path: "a", oldPath: null, kind: "modified", uncommitted: true, added: 1, removed: 0, stamp: "1" } as const;
const lane = (files: number | null, over: Partial<LaneReview> = {}): LaneReview => ({
  open: true, root: "/r", docRoot: "/r", file: null, unseen: [], problem: null, loading: false, answered: true,
  docs: [], doc: null, unseenDocs: [], docsProblem: null, docsAnswered: true, offered: null, whole: false, inMain: null, loose: null, looseProblem: null,
  changes: files === null ? null : { base: { commit: "c", label: null, unusual: false }, head: "h", documents: [], files: Array(files).fill(entry) },
  ...over,
});
const code = lane(1);
const none = lane(0);
const pending = lane(null, { loading: true, answered: false, docsAnswered: false });
const doc = (matches: boolean) => ({ path: "odd/a.md", oldPath: null, source: "worktree", matches, changed: false, recentMs: 1, notInMain: false, stamp: "1" }) as const;

function harness() {
  const seen: Space[] = [];
  const left: string[] = [];
  const space = createSpace((next) => seen.push(next), (id) => left.push(id));
  return {
    ...space, left,
    now: () => seen.at(-1) ?? { area: null, notice: null },
    /** How many times the area came or went: each one resizes the terminal. */
    resizes: () => seen.filter(({ area }, i) => (area === null) !== ((seen[i - 1]?.area ?? null) === null)).length,
  };
}

test("the area comes with the first change, not before, and goes at once when the review closes", () => {
  const h = harness();
  for (const review of [undefined, pending, none]) h.update("a", review, false);
  expect(h.resizes()).toBe(0);
  h.update("a", code, false);
  expect(h.now().area).toBe(code);
  h.update("a", { ...code, open: false }, false);
  expect([h.now().area, h.resizes()]).toEqual([null, 2]);
});

test("when the changes go, the area stays as it was for a moment, then goes, though a file is open", () => {
  const h = harness();
  h.update("a", code, false);
  h.update("a", lane(0, { file: { file: entry, view: { kind: "gone" }, stale: true, scrollTop: 0 } }), false);
  vi.advanceTimersByTime(SETTLE_MS - 1);
  expect(h.now().area).toBe(code);
  vi.advanceTimersByTime(1);
  expect(h.now().area).toBeNull();
});

test("changes made and undone quickly resize the terminal once", () => {
  const h = harness();
  for (let i = 0; i < 50; i++) {
    h.update("a", i % 2 ? none : code, false);
    vi.advanceTimersByTime(100);
  }
  expect(h.resizes()).toBe(1);
});

test("changes remembered from before show at once, and go at once if the first answer is that there are none", () => {
  const h = harness();
  const remembered = lane(1, { answered: false });
  h.update("a", remembered, false);
  expect(h.now().area).toBe(remembered);
  h.update("a", none, false);
  expect([h.now().area, h.left]).toEqual([null, ["a"]]);
});

test("asked for with changes remembered that are gone, the review says so once it is known", () => {
  const h = harness();
  h.update("a", lane(1, { answered: false }), false);
  h.announce();
  // The remembered changes are on screen: nothing to wait for.
  expect(h.now().notice).toBeNull();
  h.update("a", none, false);
  expect(h.now()).toEqual({ area: null, notice: "No changes" });
});

test("the area stays while a new checkout has not answered, even if it was about to go", () => {
  const h = harness();
  h.update("a", code, false);
  h.update("a", none, false);
  h.update("a", pending, false);
  vi.advanceTimersByTime(SETTLE_MS * 3);
  expect(h.now().area).toBe(code);
  h.update("a", { ...code }, false);
  expect(h.resizes()).toBe(1);
});

test("another lane gets its own layout at once", () => {
  const h = harness();
  h.update("a", code, false);
  h.update("b", none, false);
  expect([h.now().area, h.left]).toEqual([null, ["a"]]);
  h.update("a", code, false);
  expect(h.now().area).toBe(code);
  vi.advanceTimersByTime(SETTLE_MS);
  expect(h.now().area).toBe(code);
});

test.each([
  ["No changes", none, false],
  ["Not a git repository", lane(null, { root: null, problem: "Not a git repository" }), false],
  ["Could not read the changes. Kyra will try again.", pending, true],
])("turning the review on with nothing to show says '%s' for a moment, once it is known", (message, review, failed) => {
  const h = harness();
  h.update("a", { ...review, answered: false }, false);
  h.announce();
  // Not known yet: it says so, for as long as it takes.
  expect(h.now().notice).toBe(PENDING);
  vi.advanceTimersByTime(NOTICE_MS * 2);
  expect(h.now().notice).toBe(PENDING);
  h.update("a", review, failed);
  expect(h.now()).toEqual({ area: null, notice: message });
  vi.advanceTimersByTime(NOTICE_MS - 1);
  expect(h.now().notice).toBe(message);
  vi.advanceTimersByTime(1);
  expect(h.now().notice).toBeNull();
  h.update("a", { ...review }, failed);
  expect(h.now().notice).toBeNull();
});

test.each<[string, string, LaneReview]>([
  ["changes arrive", "a", code],
  ["the review closes", "a", { ...none, open: false }],
  ["another lane is shown", "b", none],
])("the notice goes when %s, and does not come back", (_, id, review) => {
  const h = harness();
  h.update("a", none, false);
  h.announce();
  expect(h.now().notice).toBe("No changes");
  h.update(id, review, false);
  expect(h.now().notice).toBeNull();
  h.update("a", none, false);
  vi.advanceTimersByTime(SETTLE_MS);
  expect(h.now()).toEqual({ area: null, notice: null });
});

test("turning it on again shows the notice for its whole time", () => {
  const h = harness();
  h.update("a", none, false);
  h.announce();
  vi.advanceTimersByTime(NOTICE_MS - 1);
  h.announce();
  vi.advanceTimersByTime(NOTICE_MS - 1);
  expect(h.now().notice).toBe("No changes");
});

test("a document that matches keeps the area with no changes, and after the changes are gone", () => {
  const h = harness();
  const docs = lane(0, { docs: [doc(true)] });
  h.update("a", docs, false);
  expect(h.now().area).toBe(docs);
  h.update("a", lane(1, { docs: [doc(true)] }), false);
  const marked = lane(0, { docs: [doc(true)] });
  h.update("a", marked, false);
  vi.advanceTimersByTime(SETTLE_MS * 3);
  expect(h.now().area).toBe(marked);
  expect(h.resizes()).toBe(1);
  // Until the review is hidden.
  h.update("a", { ...marked, open: false }, false);
  expect(h.now().area).toBeNull();
});

test("a document that does not match never brings the area, and does not keep it either", () => {
  const h = harness();
  h.update("a", lane(0, { docs: [doc(false)] }), false);
  expect(h.now().area).toBeNull();
  const withCode = lane(1, { docs: [doc(false)] });
  h.update("a", withCode, false);
  expect(h.now().area).toBe(withCode);
  h.update("a", lane(0, { docs: [doc(false)] }), false);
  vi.advanceTimersByTime(SETTLE_MS);
  expect(h.now().area).toBeNull();
});

test("a matching document that arrives after the first answer brings the area", () => {
  const h = harness();
  h.update("a", lane(0, { docsAnswered: false }), false);
  expect(h.now().area).toBeNull();
  const docs = lane(0, { docs: [doc(true)] });
  h.update("a", docs, false);
  expect(h.now().area).toBe(docs);
});

test("asked for while git has not answered yet, the review says it is looking, and does not stop saying it", () => {
  const h = harness();
  h.update("a", pending, false);
  expect(h.now().notice).toBeNull();
  h.announce();
  expect(h.now()).toEqual({ area: null, notice: PENDING });
  vi.advanceTimersByTime(NOTICE_MS * 5);
  expect(h.now().notice).toBe(PENDING);
  h.update("a", none, false);
  expect(h.now().notice).toBe("No changes");
  vi.advanceTimersByTime(NOTICE_MS);
  expect(h.now().notice).toBeNull();
});

test("the documents are waited for too before saying there is nothing, unless git has already said why not", () => {
  const h = harness();
  h.update("a", lane(0, { docsAnswered: false }), false);
  h.announce();
  expect(h.now().notice).toBe(PENDING);
  h.update("a", lane(0, { docsAnswered: false, answered: true, problem: "Could not read the changes. Kyra will try again when something changes." }), false);
  expect(h.now().notice).toBe("Could not read the changes. Kyra will try again when something changes.");
  h.update("a", none, false);
  expect(h.now().notice).toBe("No changes");
});

test("a lane that moves to another checkout says it is looking, if the old files stay a while", () => {
  const h = harness();
  h.update("a", code, false);
  h.update("a", code, false, true);
  vi.advanceTimersByTime(LOOKING_MS - 1);
  expect(h.now().notice).toBeNull();
  vi.advanceTimersByTime(1);
  expect(h.now()).toEqual({ area: code, notice: LOOKING });
  h.update("a", { ...code }, false, false);
  expect(h.now().notice).toBeNull();
});

test("a quick answer about the checkout says nothing, and neither does a lane with no area", () => {
  const h = harness();
  h.update("a", code, false);
  h.update("a", code, false, true);
  vi.advanceTimersByTime(LOOKING_MS - 1);
  h.update("a", code, false, false);
  vi.advanceTimersByTime(LOOKING_MS * 3);
  expect(h.now().notice).toBeNull();
  h.update("b", none, false, true);
  vi.advanceTimersByTime(LOOKING_MS * 3);
  expect(h.now().notice).toBeNull();
});

test("the notice about the checkout goes with the lane on screen", () => {
  const h = harness();
  h.update("a", code, false, true);
  vi.advanceTimersByTime(LOOKING_MS);
  expect(h.now().notice).toBe(LOOKING);
  h.update("b", none, false, false);
  expect(h.now()).toEqual({ area: null, notice: null });
});

test("documents that could not be listed are said, not taken for having nothing", () => {
  const h = harness();
  h.update("a", lane(0, { docsProblem: "Could not read the documents." }), false);
  h.announce();
  expect(h.now().notice).toBe("Could not read the documents.");
});

test("a document opened by its path brings the area at once, with nothing said about changes", () => {
  const h = harness();
  h.update("a", lane(null, { root: null, docRoot: null, problem: "Not a git repository" }), false);
  h.announce();
  const loose = { doc: { path: "/p/a.md", root: "/p", name: "a.md", repo: null, stamp: "1", text: "" }, scrollTop: 0 };
  const shown = lane(null, { root: null, docRoot: null, problem: "Not a git repository", loose });
  h.update("a", shown, false);
  expect(h.now()).toEqual({ area: shown, notice: null });
});

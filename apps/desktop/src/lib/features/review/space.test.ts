import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { LaneReview } from "./review";
import { createSpace, NOTICE_MS, SETTLE_MS, type Space } from "./space";

beforeEach(() => void vi.useFakeTimers());
afterEach(() => void vi.useRealTimers());

const entry = { path: "a", oldPath: null, kind: "modified", uncommitted: true, added: 1, removed: 0, stamp: "1" } as const;
const lane = (files: number | null, over: Partial<LaneReview> = {}): LaneReview => ({
  open: true, root: "/r", file: null, unseen: [], problem: null, loading: false, answered: true,
  changes: files === null ? null : { base: { commit: "c", label: null, unusual: false }, head: "h", files: Array(files).fill(entry) },
  ...over,
});
const code = lane(1);
const none = lane(0);
const pending = lane(null, { loading: true, answered: false });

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
  vi.advanceTimersByTime(NOTICE_MS * 2);
  expect(h.now().notice).toBeNull();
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

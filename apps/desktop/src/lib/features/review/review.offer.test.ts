import { expect, test } from "vitest";
import type { Changes, Checkout, FileView } from "../../platform/review";
import { createReview } from "./review";

const tick = () => new Promise((resolve) => setTimeout(resolve, 0));
const wt: Checkout = { root: "/r-wt", name: "wt", branch: "feature", detached: null, activityMs: 5 };
const changes: Changes = {
  base: { commit: "c", label: "main", unusual: false },
  head: "h", documents: [],
  files: [{ path: "a.ts", oldPath: null, kind: "modified", uncommitted: true, added: 1, removed: 0, stamp: "1" }],
};
const none: Changes = { ...changes, files: [] };
const view: FileView = { kind: "text", lines: [{ kind: "add", old: null, new: 1, text: "a" }], partial: false };

/** A review of lane `a` in `/r` whose backend answers at once with `answer`. */
async function reviewing(answer: Changes) {
  let current = answer;
  let notify = () => {};
  const accepted: [string, Checkout][] = [];
  const byAuthor: boolean[] = [];
  const review = createReview(
    {
      changes: async () => current,
      file: async () => view,
      inMain: async () => null,
      mark: async () => {},
      watch: async (_, onChange) => void (notify = onChange),
      unwatch: async () => {},
      docs: async () => [],
      doc: async () => ({ text: "", before: null, against: null }),
      forget: async () => {},
    },
    () => {},
    { setTimer: () => 0, clearTimer: () => {} },
    (laneId, checkout, author) => (accepted.push([laneId, checkout]), byAuthor.push(author)),
  );
  review.toggle("a");
  review.show("a", "/r");
  await tick();
  const changeTo = async (next: Changes) => {
    current = next;
    notify();
    await tick();
    await tick();
  };
  return { review, accepted, byAuthor, changeTo, lane: () => review.state().lanes.a };
}

test("a follow while the review is closed or empty switches at once", async () => {
  const empty = await reviewing(none);
  expect(empty.lane().file).toBeNull();
  expect(empty.review.offer("a", wt)).toBe(false);
  expect(empty.lane().offered).toBeNull();

  const closed = await reviewing(changes);
  closed.review.toggle("a");
  expect(closed.review.offer("a", wt)).toBe(false);
  expect(closed.lane().offered).toBeNull();
  // A lane that was never opened has nothing on screen either.
  expect(closed.review.offer("never", wt)).toBe(false);
});

test("a follow while something is on screen is offered, not applied", async () => {
  const { review, lane, accepted } = await reviewing(changes);
  expect(lane().file).not.toBeNull();
  expect(review.offer("a", wt)).toBe(true);
  expect(lane()).toMatchObject({ offered: wt, root: "/r" });
  expect(accepted).toEqual([]);
});

test("accepting the offer switches", async () => {
  const { review, lane, accepted, byAuthor } = await reviewing(changes);
  review.offer("a", wt);
  review.acceptOffer();
  expect(lane().offered).toBeNull();
  expect(accepted).toEqual([["a", wt]]);
  expect(byAuthor).toEqual([true]);
  // Nothing left to accept.
  review.acceptOffer();
  expect(accepted).toHaveLength(1);
});

test("an offer goes when the lane goes to another checkout, or is taken back", async () => {
  const { review, lane, accepted } = await reviewing(changes);
  review.offer("a", wt);
  review.show("a", "/elsewhere");
  expect(lane().offered).toBeNull();
  await tick();
  review.show("a", "/r");
  await tick();
  review.offer("a", wt);
  review.offer("a", null);
  expect(lane().offered).toBeNull();
  expect(accepted).toEqual([]);
});

test("an offer whose reader has nothing left on screen is taken at once", async () => {
  const { review, lane, accepted, byAuthor } = await reviewing(changes);
  review.offer("a", wt);
  // The review is closed: nobody is reading.
  review.toggle("a");
  await tick();
  expect(lane().offered).toBeNull();
  expect(accepted).toEqual([["a", wt]]);
  expect(byAuthor).toEqual([false]);
});

test("a file still open with nothing changed any more is not on screen: the lane switches", async () => {
  const { review, lane, changeTo } = await reviewing(changes);
  await changeTo(none);
  expect(lane()).toMatchObject({ changes: { files: [] }, file: { file: { path: "a.ts" } } });
  expect(review.offer("a", wt)).toBe(false);
  expect(lane().offered).toBeNull();
});

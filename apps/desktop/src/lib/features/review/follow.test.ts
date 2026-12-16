import { expect, test } from "vitest";
import type { Checkout, Repo } from "../../platform/review";
import {
  choose,
  forgetLane,
  planFollow,
  reviewedRoot,
  type FollowLane,
  type WorktreeMemory,
} from "./follow";

const checkout = (root: string, name: string | null = null, activityMs = 0): Checkout => ({
  root, name, branch: name ?? "main", detached: null, activityMs,
});
/** A repo as seen from `at`, its checkouts being the main one and the linked ones. */
const repoAt = (main: string, linked: string[], at = main): Repo => {
  const checkouts = [checkout(main), ...linked.map((root) => checkout(root, root.split("/").pop()!))];
  return { mainRoot: main, current: checkouts.find((c) => c.root === at)!, checkouts };
};
const lane = (id: string, repo: Repo, hasAgent = true): FollowLane => ({ id, repo, hasAgent });
const memory = (known: WorktreeMemory["known"] = {}, choices: WorktreeMemory["choices"] = {}): WorktreeMemory => ({
  known, choices,
});
const seen = { "/r": ["/r"] };

test("the first sight of a repo only takes note", () => {
  const plan = planFollow([lane("a", repoAt("/r", ["/r-wt"]))], memory());
  expect(plan).toMatchObject({ follow: [], ask: [], fresh: [], removed: [] });
  expect(plan.memory.known).toEqual({ "/r": ["/r", "/r-wt"] });
});

test("one new worktree and one agent lane: the lane follows it", () => {
  const plan = planFollow([lane("a", repoAt("/r", ["/r-wt"]))], memory(seen));
  expect(plan.follow).toEqual([{ laneId: "a", root: "/r-wt" }]);
  expect(plan.memory.choices).toEqual({ a: { "/r": { root: "/r-wt", by: "kyra" } } });
  expect(plan.memory.known["/r"]).toEqual(["/r", "/r-wt"]);
  expect([plan.ask, plan.fresh]).toEqual([[], []]);
});

test("two agent lanes: nobody moves, it asks", () => {
  const repo = repoAt("/r", ["/r-wt"]);
  const plan = planFollow([lane("a", repo), lane("b", repo)], memory(seen));
  expect(plan.follow).toEqual([]);
  expect(plan.memory.choices).toEqual({});
  expect(plan.ask).toEqual([{ mainRoot: "/r", roots: ["/r-wt"] }]);
  expect(plan.fresh).toEqual([{ mainRoot: "/r", roots: ["/r-wt"] }]);
});

test("two worktrees at once: it asks", () => {
  const plan = planFollow([lane("a", repoAt("/r", ["/r-x", "/r-y"]))], memory(seen));
  expect(plan.follow).toEqual([]);
  expect(plan.ask).toEqual([{ mainRoot: "/r", roots: ["/r-x", "/r-y"] }]);
});

test("no agent lane: nobody moves, and the worktree becomes known", () => {
  const plan = planFollow([lane("a", repoAt("/r", ["/r-wt"]), false)], memory(seen));
  expect(plan.follow).toEqual([]);
  expect(plan.ask).toEqual([]);
  // Marked in the picker, but nobody is told.
  expect(plan.fresh).toEqual([{ mainRoot: "/r", roots: ["/r-wt"] }]);
  expect(plan.memory.known["/r"]).toEqual(["/r", "/r-wt"]);
});

test("a lane already reviewing a linked worktree does not move", () => {
  const terminalThere = planFollow([lane("a", repoAt("/r", ["/r-a", "/r-b"], "/r-a"))], memory({ "/r": ["/r", "/r-a"] }));
  expect(terminalThere.follow).toEqual([]);
  const followed = memory({ "/r": ["/r", "/r-a"] }, { a: { "/r": { root: "/r-a", by: "kyra" } } });
  const chosen = planFollow([lane("a", repoAt("/r", ["/r-a", "/r-b"]))], followed);
  expect(chosen.follow).toEqual([]);
  expect(chosen.memory.choices).toEqual(followed.choices);
  expect(chosen.fresh).toEqual([{ mainRoot: "/r", roots: ["/r-b"] }]);
});

test("a lane whose author chose the main checkout does not move", () => {
  const chose = memory(seen, { a: { "/r": { root: "/r", by: "author" } } });
  const plan = planFollow([lane("a", repoAt("/r", ["/r-wt"], "/r"))], chose);
  expect(plan.follow).toEqual([]);
  expect(plan.memory.choices).toEqual(chose.choices);
  expect(plan.fresh).toEqual([{ mainRoot: "/r", roots: ["/r-wt"] }]);
});

test("a deleted worktree drops the choice and reports it", () => {
  const before = memory({ "/r": ["/r", "/r-wt"] }, { a: { "/r": { root: "/r-wt", by: "author" } }, b: {} });
  const plan = planFollow([lane("a", repoAt("/r", []))], before);
  expect(plan.removed).toEqual([{ laneId: "a", root: "/r-wt" }]);
  expect(plan.memory.choices.a ?? {}).toEqual({});
  expect(plan.memory.known).toEqual({ "/r": ["/r"] });
});

test("a repo that was not listed keeps what is known about it", () => {
  const before = memory({ "/r": ["/r", "/r-wt"], "/other": ["/other"] }, { a: { "/other": { root: "/other", by: "author" } } });
  const plan = planFollow([lane("a", repoAt("/r", ["/r-wt"]))], before);
  expect(plan.memory.known["/other"]).toEqual(["/other"]);
  expect(plan.memory.choices).toEqual(before.choices);
  expect(plan.removed).toEqual([]);
});

test("nothing new gives back the same memory", () => {
  const before = memory({ "/r": ["/r", "/r-wt"] });
  expect(planFollow([lane("a", repoAt("/r", ["/r-wt"]))], before).memory).toBe(before);
});

test("a choice applies only in its repo and comes back with it", () => {
  const chosen = choose(memory(), "a", "/r", "/r-wt");
  const here = lane("a", repoAt("/r", ["/r-wt"]));
  const elsewhere = lane("a", repoAt("/s", []));
  expect(reviewedRoot(here, chosen)).toBe("/r-wt");
  expect(reviewedRoot(elsewhere, chosen)).toBe("/s");
  expect(reviewedRoot(here, chosen)).toBe("/r-wt");
});

test("a choice of a checkout that is gone is not reviewed", () => {
  const chosen = choose(memory(), "a", "/r", "/r-gone");
  expect(reviewedRoot(lane("a", repoAt("/r", [], "/r")), chosen)).toBe("/r");
});

test("choosing null clears both the author's choice and the follow", () => {
  const both = memory({}, { a: { "/r": { root: "/r-x", by: "author" } }, b: { "/r": { root: "/r-y", by: "kyra" } } });
  expect(choose(both, "a", "/r", null).choices).toEqual({ b: both.choices.b });
  expect(choose(both, "b", "/r", null).choices).toEqual({ a: both.choices.a });
});

test("choosing is by the author", () => {
  expect(choose(memory(), "a", "/r", "/r-wt").choices).toEqual({ a: { "/r": { root: "/r-wt", by: "author" } } });
});

test("forgetting a lane drops its choices", () => {
  const both = memory({ "/r": ["/r"] }, { a: { "/r": { root: "/r", by: "author" } }, b: { "/r": { root: "/r", by: "kyra" } } });
  const after = forgetLane(both, "a");
  expect(after.choices).toEqual({ b: both.choices.b });
  expect(after.known).toEqual(both.known);
  expect(forgetLane(after, "a")).toBe(after);
});

test("a new worktree an agent is already in has its lane: nobody is asked about it", () => {
  const inside = lane("a", repoAt("/r", ["/r-wt"], "/r-wt"));
  const plan = planFollow([inside, lane("b", repoAt("/r", ["/r-wt"]))], memory(seen));
  expect(plan).toMatchObject({ follow: [], ask: [], fresh: [] });
  expect(plan.memory.known["/r"]).toEqual(["/r", "/r-wt"]);
});

test("a shell without an agent in the new worktree does not keep it from the agent that made it", () => {
  const shell = lane("s", repoAt("/r", ["/r-wt"], "/r-wt"), false);
  const plan = planFollow([shell, lane("a", repoAt("/r", ["/r-wt"]))], memory(seen));
  expect(plan.follow).toEqual([{ laneId: "a", root: "/r-wt" }]);
});

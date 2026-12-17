import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { Checkout, Neighbour, Repo, Work } from "../../platform/review";
import { createElsewhere, LOOK_MS, type ElsewhereLane } from "./elsewhere";

const settle = () => new Promise((resolve) => setTimeout(resolve, 0));
const checkout = (root: string, branch: string | null = "main", activityMs = 0): Checkout => ({
  root, name: null, branch, detached: null, activityMs,
});
const repo = (mainRoot: string, ...others: Checkout[]): Repo => {
  const main = checkout(mainRoot);
  return { mainRoot, current: main, checkouts: [main, ...others] };
};
const beside = (of: Repo, ...matches: string[]): Neighbour => ({ ...of, matches });
const work = (head = "c1", latestMs = 0, any = true): Work => ({ any, head, latestMs });
const lane = (over: Partial<ElsewhereLane> = {}): ElsewhereLane => ({
  id: "a", home: repo("/api"), reviewed: "/api-wt", away: null, hasAgent: true, ...over,
});

/** `repos` and `works` are what the disk has; `time` is the clock. */
function harness() {
  const h = {
    repos: [] as Neighbour[],
    works: {} as Record<string, Work | null>,
    time: 1_000,
    asked: [] as string[][],
    listed: [] as string[][],
    dismissed: {} as Record<string, string>,
    changed: vi.fn(),
  };
  const elsewhere = createElsewhere(
    {
      neighbours: async (roots) => (h.listed.push(roots), h.repos),
      work: async (roots) => (h.asked.push(roots), roots.map((root) => h.works[root] ?? null)),
    },
    { dismissedAt: (id, root) => h.dismissed[`${id} ${root}`], changed: h.changed },
    () => h.time,
  );
  const look = async (l: ElsewhereLane | null = lane(), sole: string | null = null) => {
    h.time += LOOK_MS;
    elsewhere.look(l, sole);
    await settle();
    return elsewhere.notice("a", "/api")?.checkout.root ?? null;
  };
  return Object.assign(h, { elsewhere, look });
}

beforeEach(() => void vi.spyOn(console, "error").mockImplementation(() => {}));
afterEach(() => vi.restoreAllMocks());

test("work in a checkout that matches the lane's is told, with its repo and its branch", async () => {
  const h = harness();
  h.repos = [beside(repo("/jobs", checkout("/jobs-wt", "sol-1234")), "/jobs-wt"), beside(repo("/web"))];
  h.works = { "/jobs-wt": work(), "/web": work() };
  expect(await h.look()).toBe("/jobs-wt");
  expect(h.listed).toEqual([["/api", "/api-wt"]]);
  // Git is not asked about the others.
  expect(h.asked).toEqual([["/jobs-wt"]]);
  const notice = h.elsewhere.notice("a", "/api")!;
  expect([notice.repo.mainRoot, notice.checkout.branch]).toEqual(["/jobs", "sol-1234"]);
  // Its terminal went to another repo: the notice was about the first one.
  expect(h.elsewhere.notice("a", "/other")).toBeNull();
});

test("a match without work is not told, unless it appears while Kyra looks", async () => {
  const h = harness();
  h.works = { "/jobs-old": work("c1", 0, false), "/jobs-new": work("c1", 0, false) };
  h.repos = [beside(repo("/jobs", checkout("/jobs-old", "old")), "/jobs-old")];
  expect(await h.look()).toBeNull();
  h.repos = [beside(repo("/jobs", checkout("/jobs-old", "old"), checkout("/jobs-new", "new")), "/jobs-old", "/jobs-new")];
  expect(await h.look()).toBe("/jobs-new");
});

test("without an agent in front nothing is told, and what was told stays when it leaves", async () => {
  const h = harness();
  h.repos = [beside(repo("/jobs"), "/jobs")];
  h.works = { "/jobs": work() };
  expect(await h.look(lane({ hasAgent: false }))).toBeNull();
  expect(await h.look()).toBe("/jobs");
  expect(await h.look(lane({ hasAgent: false }))).toBe("/jobs");
});

test("with several agents, work in a repo that does not match is not told", async () => {
  const h = harness();
  h.repos = [beside(repo("/jobs"))];
  await h.look();
  h.repos = [beside(repo("/jobs", checkout("/jobs-wt", "new", 9e9)))];
  h.works = { "/jobs-wt": work("c1", 9e9) };
  expect(await h.look()).toBeNull();
  expect(h.asked).toEqual([]);
});

test("the only agent is told about any repo that changes from then on, not about what was there", async () => {
  const h = harness();
  const jobs = (activityMs: number) => [beside({ ...repo("/jobs"), checkouts: [checkout("/jobs", "main", activityMs)] })];
  h.repos = jobs(500);
  h.works = { "/jobs": work("c1", 500) };
  expect(await h.look(lane(), "a")).toBeNull();
  expect(h.asked).toEqual([]);
  // Git was used there, but nothing was written.
  h.repos = jobs(h.time + 1);
  expect(await h.look(lane(), "a")).toBeNull();
  h.works = { "/jobs": work("c1", h.time + 1) };
  expect(await h.look(lane(), "a")).toBe("/jobs");
});

test("the only agent is told about a new branch, and not about going back to a known one", async () => {
  const h = harness();
  const on = (branch: string) => [beside({ ...repo("/jobs"), checkouts: [checkout("/jobs", branch)] })];
  h.works = { "/jobs": work("c1", 0, false) };
  h.repos = on("main");
  await h.look(lane(), "a");
  h.repos = on("new");
  expect(await h.look(lane(), "a")).toBe("/jobs");
  h.repos = on("main");
  expect(await h.look(lane(), "a")).toBeNull();
});

test("what another agent did before this one was alone is not told", async () => {
  const h = harness();
  h.repos = [beside(repo("/jobs"))];
  await h.look();
  h.repos = [beside(repo("/jobs", checkout("/jobs-wt", "new", h.time)))];
  h.works = { "/jobs-wt": work("c1", h.time) };
  await h.look();
  expect(await h.look(lane(), "a")).toBeNull();
});

test("a dismissed notice comes back with a commit or another branch, not with an edit", async () => {
  const h = harness();
  const on = (branch: string) => [beside(repo("/jobs", checkout("/jobs-wt", branch)), "/jobs-wt")];
  h.repos = on("x");
  h.works = { "/jobs-wt": work("c1", 10) };
  await h.look();
  h.dismissed["a /jobs-wt"] = h.elsewhere.notice("a", "/api")!.at;
  h.elsewhere.clear("a");
  h.works = { "/jobs-wt": work("c1", 20) };
  expect(await h.look()).toBeNull();
  h.works = { "/jobs-wt": work("c2", 20) };
  expect(await h.look()).toBe("/jobs-wt");
  h.works = { "/jobs-wt": work("c1", 20) };
  expect(await h.look()).toBeNull();
  h.repos = on("y");
  expect(await h.look()).toBe("/jobs-wt");
});

test("the notice on screen stays while it holds, though another repo has newer work", async () => {
  const h = harness();
  h.repos = [beside(repo("/jobs"), "/jobs"), beside(repo("/web"), "/web")];
  h.works = { "/jobs": work("c1", 10), "/web": work("c1", 5) };
  expect(await h.look()).toBe("/jobs");
  h.works["/web"] = work("c1", 50);
  expect(await h.look()).toBe("/jobs");
  h.works["/jobs"] = null;
  expect(await h.look()).toBe("/jobs");
  h.works["/jobs"] = work("c1", 10, false);
  expect(await h.look()).toBe("/web");
});

test("the checkout that is reviewed already is not told", async () => {
  const h = harness();
  h.repos = [beside(repo("/jobs"), "/jobs")];
  h.works = { "/jobs": work() };
  expect(await h.look(lane({ away: "/jobs" }))).toBeNull();
});

test("it looks again only after a while, at once for another lane, and says nothing new when nothing changed", async () => {
  const h = harness();
  h.repos = [beside(repo("/jobs"), "/jobs")];
  h.works = { "/jobs": work() };
  await h.look();
  h.elsewhere.look(lane(), null);
  await settle();
  expect(h.listed).toHaveLength(1);
  h.elsewhere.look(lane({ id: "b" }), null);
  await settle();
  expect(h.listed).toHaveLength(2);
  h.changed.mockClear();
  await h.look();
  expect(h.changed).not.toHaveBeenCalled();
});

test("an answer about a lane that is not on screen any more is dropped", async () => {
  const h = harness();
  h.repos = [beside(repo("/jobs"), "/jobs")];
  h.works = { "/jobs": work() };
  h.elsewhere.look(lane(), null);
  h.elsewhere.look(null, null);
  await settle();
  expect(h.elsewhere.notice("a", "/api")).toBeNull();
});

test("a listing that comes late does not make a new branch an old one", async () => {
  const lists: ((found: Neighbour[]) => void)[] = [];
  const answers: ((works: Work[]) => void)[] = [];
  let time = 1_000;
  const elsewhere = createElsewhere(
    { neighbours: () => new Promise((resolve) => lists.push(resolve)), work: () => new Promise((resolve) => answers.push(resolve)) },
    { dismissedAt: () => undefined, changed() {} },
    () => time,
  );
  const on = (branch: string) => [beside({ ...repo("/jobs"), checkouts: [checkout("/jobs", branch)] })];
  elsewhere.look(lane({ id: "b" }), "b");
  lists[0](on("x"));
  await settle();
  elsewhere.look(lane(), "b");
  time += LOOK_MS;
  elsewhere.look(lane({ id: "b" }), "b");
  lists[2](on("y"));
  await settle();
  lists[1](on("x"));
  await settle();
  answers[0]([work("c1", 0, false)]);
  await settle();
  time += LOOK_MS;
  elsewhere.look(lane({ id: "b" }), "b");
  lists[3](on("y"));
  await settle();
  answers[1]?.([work("c1", 0, false)]);
  await settle();
  expect(elsewhere.notice("b", "/api")?.checkout.branch).toBe("y");
});

test("what the only agent was told about stays when another agent starts", async () => {
  const h = harness();
  const jobs = (activityMs: number) => [beside({ ...repo("/jobs"), checkouts: [checkout("/jobs", "main", activityMs)] })];
  h.repos = jobs(0);
  await h.look(lane(), "a");
  h.repos = jobs(h.time + 1);
  h.works = { "/jobs": work("c1", h.time + 1) };
  expect(await h.look(lane(), "a")).toBe("/jobs");
  expect(await h.look(lane(), null)).toBe("/jobs");
  h.works = { "/jobs": work("c1", 0, false) };
  expect(await h.look(lane(), null)).toBeNull();
});

test("many matches hide neither the notice on screen nor the repo where the only agent works", async () => {
  const h = harness();
  const matches = Array.from({ length: 8 }, (_, i) => beside({ ...repo(`/m${i}`), checkouts: [checkout(`/m${i}`, "x", i)] }, `/m${i}`));
  h.repos = matches;
  h.works = { "/m7": work() };
  expect(await h.look(lane(), "a")).toBe("/m7");
  h.repos = matches.map((m) => (m.mainRoot === "/m7" ? m : { ...m, checkouts: [{ ...m.checkouts[0], activityMs: 100 }] }));
  expect(await h.look(lane(), "a")).toBe("/m7");
  h.repos = [...matches, beside({ ...repo("/jobs"), checkouts: [checkout("/jobs", "main", h.time + 1)] })];
  h.works = { "/m7": work("c1", 0, false), "/jobs": work("c1", h.time + 1) };
  expect(await h.look(lane(), "a")).toBe("/jobs");
});

test("an answer on its way does not bring back a notice that was just answered", async () => {
  const h = harness();
  h.repos = [beside(repo("/jobs"), "/jobs")];
  h.works = { "/jobs": work() };
  await h.look();
  h.time += LOOK_MS;
  h.elsewhere.look(lane(), null);
  h.elsewhere.clear("a");
  await settle();
  expect(h.elsewhere.notice("a", "/api")).toBeNull();
});

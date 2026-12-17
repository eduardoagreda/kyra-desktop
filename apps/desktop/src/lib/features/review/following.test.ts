import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { Changes, Checkout, FileView, Repo } from "../../platform/review";
import type { WorktreeMemory } from "./follow";
import { createFollowing, type FollowSnapshot } from "./following";
import { createOnScreen } from "./onscreen";
import { createReview } from "./review";

const tick = () => new Promise((resolve) => setTimeout(resolve, 0));
const checkout = (root: string, name: string | null = null): Checkout => ({
  root, name, branch: name ?? "main", detached: null, activityMs: 0,
});
const repoOf = (...linked: string[]): Repo => {
  const checkouts = [checkout("/r"), ...linked.map((root) => checkout(root, root.slice(3)))];
  return { mainRoot: "/r", current: checkouts[0], checkouts };
};
const empty: WorktreeMemory = { known: {}, choices: {} };
const known: WorktreeMemory = { known: { "/r": ["/r"] }, choices: {} };
const snap = (lanes: Record<string, string | null>, listed = true): FollowSnapshot => ({
  lanes: Object.entries(lanes).map(([id, foreground]) => ({ id, folder: "/r", running: true, foreground })),
  listed,
});

/** Every answer is the test's to give. */
function harness(options: { load?: WorktreeMemory | Error; offers?: boolean } = {}) {
  const loads: { resolve: (m: WorktreeMemory) => void; reject: (e: Error) => void }[] = [];
  const asked: { folders: string[]; resolve: (r: (Repo | null)[]) => void; reject: (e: Error) => void }[] = [];
  const saves: WorktreeMemory[] = [];
  const disk = { fails: false };
  const toasts: string[] = [];
  const removed: [string, string][] = [];
  const offers: [string, Checkout | null][] = [];
  const hooks = {
    offer: (id: string, c: Checkout | null) => (offers.push([id, c]), options.offers ?? false),
    seen: vi.fn(),
    refresh: vi.fn(),
    toast: (m: string) => toasts.push(m),
    removed: (id: string, m: string) => removed.push([id, m]),
    changed: vi.fn(),
  };
  const following = createFollowing(
    {
      repos: (folders) => new Promise((resolve, reject) => asked.push({ folders, resolve, reject })),
      load: () => new Promise((resolve, reject) => loads.push({ resolve, reject })),
      save: async (m) => {
        if (disk.fails) throw new Error("disk full");
        saves.push(m);
      },
    },
    hooks,
  );
  return { following, hooks, loads, asked, saves, disk, toasts, removed, offers };
}
const answer = async (h: ReturnType<typeof harness>, repos: (Repo | null)[], index = h.asked.length - 1) => {
  h.asked[index].resolve(repos);
  await tick();
};
async function ready(memory: WorktreeMemory = known, over: Parameters<typeof harness>[0] = {}) {
  const h = harness(over);
  const started = h.following.start();
  h.loads[0].resolve(memory);
  await started;
  await tick();
  return h;
}

beforeEach(() => void vi.spyOn(console, "error").mockImplementation(() => {}));
afterEach(() => vi.restoreAllMocks());

test("nothing is planned or saved until the memory has loaded", async () => {
  const h = harness();
  const started = h.following.start();
  h.following.update(snap({ a: "claude" }));
  expect(h.asked).toHaveLength(0);
  h.loads[0].resolve(known);
  await started;
  await tick();
  expect(h.asked).toHaveLength(1);
  await answer(h, [repoOf("/r-wt")]);
  expect(h.saves).toHaveLength(1);
});

test("if the memory cannot be read it works in memory and never saves", async () => {
  const h = harness();
  const started = h.following.start();
  h.loads[0].reject(new Error("damaged"));
  await started;
  h.following.update(snap({ a: "claude" }));
  await answer(h, [repoOf("/r-wt")]);
  // The first sight of the repo: noted, nobody moves.
  expect(h.following.memory().known).toEqual({ "/r": ["/r", "/r-wt"] });
  h.following.pick("a", "/r-wt");
  await tick();
  expect(h.saves).toEqual([]);
  expect(h.following.rootOf("a", repoOf("/r-wt"))).toBe("/r-wt");
});

test("one call asks for the folders of all running lanes, and nothing is asked while nobody looks", async () => {
  const h = await ready();
  h.following.visible(false);
  h.following.update({
    lanes: [
      { id: "a", folder: "/r", running: true, foreground: null },
      { id: "b", folder: "/s", running: true, foreground: null },
      { id: "c", folder: "/t", running: false, foreground: null },
    ],
    listed: true,
  });
  expect(h.asked).toHaveLength(0);
  h.following.visible(true);
  expect(h.asked.map(({ folders }) => folders)).toEqual([["/r", "/s"]]);
});

test("a follow is saved, and a listing with nothing new saves nothing more", async () => {
  const h = await ready();
  h.following.update(snap({ a: "claude" }));
  await answer(h, [repoOf("/r-wt")]);
  expect(h.saves).toEqual([{ known: { "/r": ["/r", "/r-wt"] }, choices: { a: { "/r": { root: "/r-wt", by: "kyra" } } } }]);
  h.following.update(snap({ a: "claude" }));
  await answer(h, [repoOf("/r-wt")]);
  expect(h.saves).toHaveLength(1);
  expect(h.following.reviewing()).toEqual({ a: "wt" });
});

test("a listing that failed drops nothing", async () => {
  const chosen: WorktreeMemory = { known: { "/r": ["/r", "/r-wt"] }, choices: { a: { "/r": { root: "/r-wt", by: "author" } } } };
  const h = await ready(chosen);
  h.following.update(snap({ a: "claude" }));
  h.asked[0].reject(new Error("git"));
  await tick();
  expect(h.following.memory()).toBe(chosen);
  expect(h.removed).toEqual([]);
  // A repo that could not be read is null, not a repo without worktrees.
  h.following.update(snap({ a: "claude" }));
  await answer(h, [null]);
  expect([h.following.memory(), h.saves]).toEqual([chosen, []]);
});

test("choices of a lane go when a listing no longer has it, never before one came", async () => {
  const chosen: WorktreeMemory = { known: {}, choices: { a: { "/r": { root: "/r", by: "author" } } } };
  const h = await ready(chosen);
  h.following.update({ lanes: [], listed: false });
  expect(h.following.memory()).toBe(chosen);
  h.following.update({ lanes: [{ id: "b", folder: "/r", running: false, foreground: null }], listed: true });
  expect(h.following.memory().choices).toEqual({});
  expect(h.saves).toEqual([{ known: {}, choices: {} }]);
});

test("two agent lanes get the toast, and the worktree is marked", async () => {
  const h = await ready();
  h.following.update(snap({ a: "claude", b: "codex" }));
  await answer(h, [repoOf("/r-wt"), repoOf("/r-wt")]);
  expect(h.toasts).toEqual(["New worktrees in r. Choose which one each lane reviews."]);
  expect(h.following.picker("a")).toMatchObject({ fresh: ["/r-wt"], reviewed: "/r" });
  h.following.pick("a", "/r-wt");
  expect(h.following.picker("a")).toMatchObject({ fresh: [], reviewed: "/r-wt", chosen: true });
});

test("a deleted worktree is reported with where the lane reviews now", async () => {
  const chosen: WorktreeMemory = { known: { "/r": ["/r", "/r-wt"] }, choices: { a: { "/r": { root: "/r-wt", by: "author" } } } };
  const h = await ready(chosen);
  h.following.update(snap({ a: null }));
  await answer(h, [repoOf()]);
  expect(h.removed).toEqual([["a", "Worktree r-wt was removed. Reviewing main checkout."]]);
  expect(h.following.memory().choices).toEqual({});
});

test("an offered follow waits for the author; accepting it switches the lane that is reading", async () => {
  const changes: Changes = {
    base: { commit: "c", label: "main", unusual: false }, head: "h", documents: [],
    files: [{ path: "a.ts", oldPath: null, kind: "modified", uncommitted: true, added: 1, removed: 0, stamp: "1" }],
  };
  const view: FileView = { kind: "text", lines: [{ kind: "add", old: null, new: 1, text: "a" }], partial: false };
  const asked: ((r: (Repo | null)[]) => void)[] = [];
  const saves: WorktreeMemory[] = [];
  let toAccept: (laneId: string, c: Checkout) => void = () => {};
  const review = createReview(
    {
      changes: async () => changes, file: async () => view, inMain: async () => null, mark: async () => {}, watch: async () => {},
      unwatch: async () => {}, docs: async () => [], doc: async () => ({ text: "", before: null, against: null }),
      forget: async () => {},
    },
    () => {},
    { setTimer: () => 0, clearTimer: () => {} },
    (id, c) => toAccept(id, c),
  );
  let following: ReturnType<typeof createFollowing>;
  const onScreen = createOnScreen(async ([folder]) => [folder === "/r" ? repoOf() : null], review, () => {}, () => {}, (id, repo) =>
    following.rootOf(id, repo),
  );
  following = createFollowing(
    {
      repos: () => new Promise((resolve) => asked.push(resolve)),
      load: async () => known,
      save: async (m) => void saves.push(m),
    },
    {
      offer: (id, c) => review.offer(id, c),
      seen: (found) => onScreen.seen(found),
      refresh: () => onScreen.refresh(),
      toast: () => {}, removed: () => {}, changed: () => {},
    },
  );
  toAccept = (id, c) => following.accept(id, c);
  await following.start();
  const lanes = snap({ a: "claude" });
  onScreen.update([{ id: "a", folder: "/r" }], "a");
  await tick();
  expect(review.state().lanes.a).toMatchObject({ root: "/r" });
  await following.update(lanes);
  asked[0]([repoOf("/r-wt")]);
  await tick();
  // Something is on screen: offered, not applied, and nothing saved for it but the known worktree.
  expect(review.state().lanes.a).toMatchObject({ root: "/r", offered: { root: "/r-wt" } });
  expect(saves.at(-1)!.choices).toEqual({});
  review.acceptOffer();
  await tick();
  expect(review.state().lanes.a).toMatchObject({ root: "/r-wt", offered: null });
  expect(saves.at(-1)!.choices).toEqual({ a: { "/r": { root: "/r-wt", by: "kyra" } } });
});

test("an offer goes with its worktree", async () => {
  const h = await ready(known, { offers: true });
  h.following.update(snap({ a: "claude" }));
  await answer(h, [repoOf("/r-wt")]);
  expect(h.offers).toEqual([["a", expect.objectContaining({ root: "/r-wt" })]]);
  h.following.update(snap({ a: "claude" }));
  await answer(h, [repoOf("/r-wt")]);
  expect(h.offers).toHaveLength(1);
  h.following.update(snap({ a: "claude" }));
  await answer(h, [repoOf()]);
  expect(h.offers.at(-1)).toEqual(["a", null]);
});

test("what was said of a removed worktree is taken back once the lane reviews another one", async () => {
  const h = await ready({ known: { "/r": ["/r", "/r-old"] }, choices: { a: { "/r": { root: "/r-old", by: "kyra" } } } });
  h.following.update(snap({ a: "claude" }));
  await answer(h, [repoOf()]);
  expect(h.removed).toEqual([["a", "Worktree r-old was removed. Reviewing main checkout."]]);
  h.following.update(snap({ a: "claude" }));
  await answer(h, [repoOf("/r-new")]);
  expect(h.following.rootOf("a", repoOf("/r-new"))).toBe("/r-new");
  expect(h.removed.at(-1)).toEqual(["a", null]);
});

test("a save that failed is tried again at the next listing", async () => {
  const h = await ready();
  h.following.update(snap({ a: null }));
  await answer(h, [repoOf("/r-wt")]);
  h.disk.fails = true;
  h.following.pick("a", "/r-wt");
  await tick();
  const before = h.saves.length;
  h.disk.fails = false;
  h.following.update(snap({ a: null }));
  await answer(h, [repoOf("/r-wt")]);
  expect(h.saves).toHaveLength(before + 1);
  expect(h.saves.at(-1)!.choices).toEqual({ a: { "/r": { root: "/r-wt", by: "author" } } });
});

test("one call at a time: an answer slower than the listings still counts, and then it asks once more", async () => {
  const h = await ready();
  for (let i = 0; i < 3; i++) h.following.update(snap({ a: "claude" }));
  expect(h.asked).toHaveLength(1);
  await answer(h, [repoOf("/r-wt")]);
  expect(h.following.rootOf("a", repoOf("/r-wt"))).toBe("/r-wt");
  expect(h.asked).toHaveLength(2);
  h.asked[1].reject(new Error("io"));
  await tick();
  expect(h.asked).toHaveLength(2);
});

test("an offer nobody answered is made again after a restart, and an answered one is not", async () => {
  const h = await ready(known, { offers: true });
  h.following.update(snap({ a: "claude" }));
  await answer(h, [repoOf("/r-wt")]);
  expect(h.offers).toHaveLength(1);
  expect((h.saves.at(-1) ?? known).known["/r"]).toEqual(["/r"]);
  h.following.pick("a", null);
  await tick();
  expect(h.saves.at(-1)!.known["/r"]).toEqual(["/r", "/r-wt"]);
});

test("an offer does not bring back the choice of a worktree removed at the same time", async () => {
  const before: WorktreeMemory = { known: { "/r": ["/r", "/r-old"] }, choices: { a: { "/r": { root: "/r-old", by: "kyra" } } } };
  const h = await ready(before, { offers: true });
  h.following.update(snap({ a: "claude" }));
  await answer(h, [repoOf("/r-new")]);
  expect(h.offers).toHaveLength(1);
  expect(h.following.memory().choices).toEqual({});
});

test("a lane that left the repo has no picker of it, and one whose repo could not be read keeps it", async () => {
  const h = await ready();
  h.following.update(snap({ a: null }));
  await answer(h, [repoOf("/r-wt")]);
  h.following.update(snap({ a: null }));
  await answer(h, [null]);
  expect(h.following.picker("a")).not.toBeNull();
  h.following.update({ lanes: [{ id: "a", folder: "/elsewhere", running: true, foreground: null }], listed: true });
  await answer(h, [null]);
  expect(h.following.picker("a")).toBeNull();
});

test("an offer goes when its lane leaves the repo", async () => {
  const h = await ready(known, { offers: true });
  h.following.update(snap({ a: "claude" }));
  await answer(h, [repoOf("/r-wt")]);
  h.following.update({ lanes: [{ id: "a", folder: "/elsewhere", running: true, foreground: "claude" }], listed: true });
  await answer(h, [null]);
  expect(h.offers.at(-1)).toEqual(["a", null]);
});

test("a call that never answers is given up, and its answer does not count if it comes after all", async () => {
  const h = await ready();
  const now = vi.spyOn(Date, "now").mockReturnValue(1_000);
  h.following.update(snap({ a: "claude" }));
  now.mockReturnValue(20_000);
  h.following.update(snap({ a: "claude" }));
  expect(h.asked).toHaveLength(1);
  now.mockReturnValue(32_000);
  h.following.update(snap({ a: "claude" }));
  expect(h.asked).toHaveLength(2);
  await answer(h, [repoOf("/r-wt")], 1);
  await answer(h, [repoOf("/r-wt", "/r-late")], 0);
  expect(h.following.memory().known["/r"]).toEqual(["/r", "/r-wt"]);
});

/** The notice about `/s-wt`, a worktree of the repo `/s`. */
const other = (...linked: string[]): Repo => {
  const checkouts = [checkout("/s"), ...linked.map((root) => checkout(root, root.slice(1)))];
  return { mainRoot: "/s", current: checkouts[0], checkouts };
};
const notice = { home: "/r", repo: other("/s-wt"), checkout: checkout("/s-wt", "s-wt"), at: "s-wt c1" };
async function inOther() {
  const h = await ready();
  h.following.update(snap({ a: "claude" }));
  await answer(h, [repoOf()]);
  h.following.answer("a", notice, true);
  await tick();
  return h;
}

test("a lane reviews a checkout of another repo until the author goes back, and it is saved", async () => {
  const h = await inOther();
  expect(h.following.rootOf("a", repoOf())).toBe("/s-wt");
  expect(h.following.picker("a")).toMatchObject({ repoName: "s", reviewed: "/s-wt", home: "r", chosen: true });
  expect(h.following.reviewing()).toEqual({ a: "s · s-wt" });
  expect(h.saves.at(-1)!.away).toEqual({ a: { home: "/r", mainRoot: "/s", root: "/s-wt" } });
  expect(h.following.dismissedAt("a", "/s-wt")).toBe("s-wt c1");

  h.following.pick("a", "/s");
  expect(h.following.rootOf("a", repoOf())).toBe("/s");
  h.following.pick("a", null);
  await tick();
  expect(h.following.rootOf("a", repoOf())).toBe("/r");
  expect(h.following.picker("a")).toBeNull();
  expect(h.saves.at(-1)!.away).toEqual({});
});

test("dismissing a notice moves nothing", async () => {
  const h = await ready();
  h.following.update(snap({ a: "claude" }));
  await answer(h, [repoOf()]);
  h.following.answer("a", notice, false);
  await tick();
  expect(h.following.rootOf("a", repoOf())).toBe("/r");
  expect(h.saves.at(-1)!.dismissed).toEqual({ a: { "/s-wt": "s-wt c1" } });
});

test("the other repo only counts while the terminal is in the one it left", async () => {
  const h = await inOther();
  const third: Repo = { ...other(), mainRoot: "/t", current: checkout("/t"), checkouts: [checkout("/t")] };
  expect(h.following.rootOf("a", third)).toBe("/t");
});

test("when the checkout of the other repo is removed the lane goes back and says so; an unread repo says nothing", async () => {
  const h = await inOther();
  h.following.update(snap({ a: "claude" }));
  expect(h.asked.at(-1)!.folders).toEqual(["/r", "/s"]);
  await answer(h, [repoOf(), null]);
  expect(h.following.rootOf("a", repoOf())).toBe("/s-wt");
  h.following.update(snap({ a: "claude" }));
  await answer(h, [repoOf(), other()]);
  expect(h.following.rootOf("a", repoOf())).toBe("/r");
  expect(h.removed.at(-1)).toEqual(["a", "Worktree s-wt was removed. Reviewing r."]);
});

test("accepting a new worktree of its own repo brings the lane back from the other one", async () => {
  const h = await inOther();
  h.following.accept("a", checkout("/r-wt", "wt"));
  expect(h.following.rootOf("a", repoOf("/r-wt"))).toBe("/r-wt");
});

test("what is remembered about a lane that is gone goes with it", async () => {
  const h = await inOther();
  h.following.update(snap({ b: "claude" }));
  await tick();
  expect(h.following.memory()).toMatchObject({ away: {}, dismissed: {}, choices: {} });
});

test("only one running lane with an agent is the only one", async () => {
  const h = await ready();
  h.following.update(snap({ a: "claude", b: "zsh" }));
  await answer(h, [repoOf(), repoOf()]);
  expect(h.following.place("a")).toMatchObject({ soleAgent: "a", lane: { id: "a", reviewed: "/r", away: null, hasAgent: true } });
  expect(h.following.place("b").lane).toMatchObject({ hasAgent: false });
  h.following.update(snap({ a: "claude", b: "codex" }));
  expect(h.following.place("a").soleAgent).toBeNull();
});

test("an offer that Kyra takes by itself does not bring the lane back from the other repo", async () => {
  const h = await inOther();
  h.following.accept("a", checkout("/r-wt", "wt"), false);
  expect(h.following.rootOf("a", repoOf("/r-wt"))).toBe("/s-wt");
  h.following.pick("a", null);
  expect(h.following.rootOf("a", repoOf("/r-wt"))).toBe("/r-wt");
});

test("an answer asked before the lane moved does not take the other repo's new worktree for a removed one", async () => {
  const h = await inOther();
  h.following.update(snap({ a: "claude" }));
  h.following.answer("a", { ...notice, repo: other("/s-wt", "/s-new"), checkout: checkout("/s-new", "s-new") }, true);
  await answer(h, [repoOf(), other("/s-wt")]);
  expect(h.following.rootOf("a", repoOf())).toBe("/s-new");
  expect(h.removed).toEqual([]);
});

test("sent back from a removed checkout, the note names the one the lane reviews now", async () => {
  const h = await inOther();
  h.following.accept("a", checkout("/r-wt", "wt"), false);
  h.following.update(snap({ a: "claude" }));
  await answer(h, [repoOf("/r-wt"), other()]);
  expect(h.removed.at(-1)).toEqual(["a", "Worktree s-wt was removed. Reviewing r · " + repoOf("/r-wt").checkouts[1].name + "."]);
});

test("going to the code of a SOL reviews it in its own repo or in another, and following the terminal comes back", async () => {
  const h = await ready();
  h.following.update(snap({ a: "claude" }));
  await answer(h, [repoOf("/r-wt")]);
  h.following.go("a", other("/s-wt"), "/s-wt");
  expect(h.following.rootOf("a", repoOf("/r-wt"))).toBe("/s-wt");
  h.following.go("a", repoOf("/r-wt"), "/r-wt");
  expect(h.following.rootOf("a", repoOf("/r-wt"))).toBe("/r-wt");
  expect(h.following.memory().away).toEqual({});
  expect(h.hooks.refresh).toHaveBeenCalled();
  h.following.go("a", other("/s-wt"), "/s-wt");
  h.following.pick("a", null);
  h.following.pick("a", null);
  expect(h.following.rootOf("a", repoOf("/r-wt"))).toBe("/r");
});

test("following the terminal from another repo comes back to the terminal's own checkout at once", async () => {
  const h = await ready();
  h.following.update(snap({ a: "claude" }));
  await answer(h, [repoOf("/r-wt")]);
  h.following.go("a", repoOf("/r-wt"), "/r-wt");
  h.following.go("a", other("/s-wt"), "/s-wt");
  h.following.followTerminal("a");
  expect(h.following.rootOf("a", repoOf("/r-wt"))).toBe("/r");
  expect(h.following.memory().away).toEqual({});
  h.following.followTerminal("a");
  expect(h.following.rootOf("a", repoOf("/r-wt"))).toBe("/r");
});

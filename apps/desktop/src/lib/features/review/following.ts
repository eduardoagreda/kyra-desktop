// Keeps the memory of worktrees and applies `planFollow` after each listing of lanes. The backend and every effect are
// injected, so every order of answers is testable.

import type { Checkout, Repo } from "../../platform/review";
import { forgetLane, emptyMemory, planFollow, reviewedRoot, setChoice, choose, type FollowLane, type WorktreeMemory } from "./follow";

export type FollowBackend = {
  /** The repo around each folder, in order; null where there is none. */
  repos(folders: string[]): Promise<(Repo | null)[]>;
  load(): Promise<WorktreeMemory>;
  save(memory: WorktreeMemory): Promise<void>;
};

export type FollowHooks = {
  /** `review.offer`: true when the lane keeps the new worktree as an offer instead of switching to it. */
  offer(laneId: string, checkout: Checkout | null): boolean;
  /** `onScreen.seen`: repos learned by asking for all the lanes. */
  seen(found: { id: string; folder: string; repo: Repo }[]): void;
  /** `onScreen.refresh`: what decides the checkout of a lane changed. */
  refresh(): void;
  toast(message: string): void;
  /** The checkout a lane reviewed is gone; null once the lane was given another one. */
  removed(laneId: string, message: string | null): void;
  /** What the picker or the lane list shows changed. */
  changed(): void;
};

/** Every lane there is, and whether a listing of them has ever come. Only a running lane follows. */
export type FollowSnapshot = {
  lanes: { id: string; folder: string; running: boolean; foreground: string | null }[];
  listed: boolean;
};

export type Picker = {
  repoName: string;
  /** The most recently active first, the main checkout among them. */
  checkouts: Checkout[];
  reviewed: string;
  /** The terminal's own checkout. */
  terminal: string;
  /** New worktrees nobody was moved to. */
  fresh: string[];
  /** The author or Kyra chose: otherwise the lane just follows its terminal. */
  chosen: boolean;
};

const AGENTS = ["claude", "codex"];
/** A folder on a disk that does not answer must not stop the follow of every lane. */
const GIVE_UP_MS = 30_000;
const baseName = (path: string) => path.slice(path.lastIndexOf("/") + 1);
const nameOf = (checkout: Checkout | undefined) => checkout?.name ?? "main checkout";

export function createFollowing(backend: FollowBackend, hooks: FollowHooks) {
  let memory = emptyMemory();
  /** What is on disk may not be what should be: after a change, or a save that failed. */
  let dirty = false;
  /** `loading`: nothing is planned or saved, an empty memory would make every repo new. `unsaved`: it could not be read, so what is written would erase it. */
  let status: "loading" | "ready" | "unsaved" = "loading";
  let snapshot: FollowSnapshot | null = null;
  let isVisible = true;
  /** One call at a time, or with a slow disk each would be out of date before it answers; `again`: one more after it. */
  let asking: { since: number } | null = null;
  let again = false;
  let saving: Promise<void> | null = null;
  const seenRepos = new Map<string, { folder: string; repo: Repo }>();
  const fresh = new Map<string, Set<string>>();
  /** The worktree each lane was offered and has not answered about. */
  const offered = new Map<string, string>();
  /** Lanes told that their checkout is gone. */
  const told = new Set<string>();

  /** `laneId` was given a checkout: what was waiting or said about the one before is over. */
  function settle(laneId: string) {
    if (offered.delete(laneId)) dirty = true;
    if (told.delete(laneId)) hooks.removed(laneId, null);
  }

  /** The offer `laneId` has, if any, makes no sense any more. */
  function withdraw(laneId: string) {
    if (!offered.delete(laneId)) return;
    dirty = true;
    hooks.offer(laneId, null);
  }

  const laneOf = (id: string): FollowLane | null => {
    const known = seenRepos.get(id);
    return known ? { id, repo: known.repo, hasAgent: false } : null;
  };

  /** As it is saved: a worktree still offered is not known yet, so that it is offered again after a restart. */
  function toSave(): WorktreeMemory {
    if (offered.size === 0) return memory;
    const waiting = new Set(offered.values());
    const known = Object.entries(memory.known).map(([main, roots]) => [main, roots.filter((root) => !waiting.has(root))]);
    return { ...memory, known: Object.fromEntries(known) };
  }

  function persist() {
    if (status !== "ready" || !dirty || saving) return;
    dirty = false;
    let failed = false;
    saving = backend
      .save(toSave())
      .catch((error) => {
        // The next listing tries again.
        console.error("worktree_memory_save failed", error);
        failed = true;
      })
      .finally(() => {
        saving = null;
        if (failed) dirty = true;
        else persist();
      });
  }

  function set(next: WorktreeMemory) {
    if (next === memory) return;
    memory = next;
    dirty = true;
    persist();
  }

  /** The choices of lanes that are not there any more, once the lanes were listed. */
  function dropGone() {
    if (!snapshot?.listed || status === "loading") return;
    const ids = new Set(snapshot.lanes.map(({ id }) => id));
    let next = memory;
    for (const id of Object.keys(memory.choices)) if (!ids.has(id)) next = forgetLane(next, id);
    for (const id of seenRepos.keys()) if (!ids.has(id)) seenRepos.delete(id);
    for (const id of offered.keys()) if (!ids.has(id) && offered.delete(id)) dirty = true;
    set(next);
  }

  async function run() {
    if (status === "loading" || !snapshot) return;
    dropGone();
    persist();
    if (!isVisible) return;
    if (asking && Date.now() - asking.since < GIVE_UP_MS) {
      again = true;
      return;
    }
    if (asking) console.error("review_repos does not answer, asking again");
    const asked = snapshot.lanes.filter((lane) => lane.running);
    if (asked.length === 0) return;
    const question = (asking = { since: Date.now() });
    again = false;
    let found: (Repo | null)[] | null = null;
    try {
      found = await backend.repos(asked.map(({ folder }) => folder));
    } catch (error) {
      // Nothing is concluded from a listing that failed: its repos are not repos whose worktrees are gone.
      console.error("review_repos failed", error);
    }
    if (asking !== question) return;
    asking = null;
    if (found) apply(asked, found);
    if (again) void run();
  }

  function apply(asked: FollowSnapshot["lanes"], found: (Repo | null)[]) {
    if (!snapshot) return;
    const now = new Map(snapshot.lanes.map((lane) => [lane.id, lane]));
    const lanes: (FollowLane & { folder: string })[] = [];
    asked.forEach(({ id, folder, foreground }, index) => {
      const repo = found[index];
      // A lane that went away or moved meanwhile is about something else now.
      if (now.get(id)?.folder !== folder) return;
      if (!repo) {
        // In the same folder as before it is a repo that could not be read; in another one, the lane left it.
        if (seenRepos.get(id)?.folder === folder) return;
        seenRepos.delete(id);
        withdraw(id);
        return;
      }
      lanes.push({ id, folder, repo, hasAgent: foreground !== null && AGENTS.includes(foreground) });
    });
    for (const { id, folder, repo } of lanes) seenRepos.set(id, { folder, repo });

    const plan = planFollow(lanes, memory);
    let next = plan.memory;
    for (const { laneId, root } of plan.follow) {
      const { repo } = lanes.find(({ id }) => id === laneId)!;
      const checkout = repo.checkouts.find((c) => c.root === root);
      // Something is on screen: it is offered, and the choice waits for the author.
      if (checkout && hooks.offer(laneId, checkout)) {
        const before = memory.choices[laneId]?.[repo.mainRoot];
        const stays = before && repo.checkouts.some((c) => c.root === before.root);
        next = setChoice(next, laneId, repo.mainRoot, stays ? before : null);
        offered.set(laneId, root);
      } else settle(laneId);
    }
    for (const { id, repo } of lanes) {
      const root = offered.get(id);
      if (root === undefined || repo.checkouts.some((c) => c.root === root)) continue;
      withdraw(id);
    }
    for (const { mainRoot, roots } of plan.fresh) fresh.set(mainRoot, new Set([...(fresh.get(mainRoot) ?? []), ...roots]));
    for (const { repo } of lanes) {
      const marked = fresh.get(repo.mainRoot);
      if (marked) for (const root of marked) if (!repo.checkouts.some((c) => c.root === root)) marked.delete(root);
    }

    set(next);
    hooks.seen(lanes.map(({ id, folder, repo }) => ({ id, folder, repo })));
    for (const { mainRoot } of plan.ask) hooks.toast(`New worktrees in ${baseName(mainRoot)}. Choose which one each lane reviews.`);
    for (const { laneId, root } of plan.removed) {
      const { repo } = lanes.find(({ id }) => id === laneId)!;
      const now = repo.checkouts.find((c) => c.root === reviewedRoot({ id: laneId, repo, hasAgent: false }, next));
      told.add(laneId);
      hooks.removed(laneId, `Worktree ${baseName(root)} was removed. Reviewing ${nameOf(now)}.`);
    }
    hooks.refresh();
    hooks.changed();
  }

  return {
    /** Reads the memory; nothing is planned before it is there. */
    async start() {
      try {
        memory = await backend.load();
        status = "ready";
      } catch (error) {
        // Working in memory only: what is written now would erase what could not be read.
        console.error("worktree_memory_load failed", error);
        status = "unsaved";
      }
      void run();
    },

    memory: () => memory,

    /** After each listing of lanes. */
    update(next: FollowSnapshot) {
      snapshot = next;
      void run();
    },

    visible(value: boolean) {
      isVisible = value;
      void run();
    },

    /** The checkout `laneId` reviews in the repo it is in. */
    rootOf: (laneId: string, repo: Repo) => reviewedRoot({ id: laneId, repo, hasAgent: false }, memory),

    /** The author picked `root` in the picker, or null for "Follow terminal". */
    pick(laneId: string, root: string | null) {
      const lane = laneOf(laneId);
      if (!lane) return;
      fresh.delete(lane.repo.mainRoot);
      settle(laneId);
      set(choose(memory, laneId, lane.repo.mainRoot, root));
      persist();
      hooks.offer(laneId, null);
      hooks.refresh();
      hooks.changed();
    },

    /** The author took the offer of `checkout` for `laneId`. */
    accept(laneId: string, checkout: Checkout) {
      const lane = laneOf(laneId);
      if (!lane) return;
      fresh.get(lane.repo.mainRoot)?.delete(checkout.root);
      settle(laneId);
      set(setChoice(memory, laneId, lane.repo.mainRoot, { root: checkout.root, by: "kyra" }));
      hooks.refresh();
      hooks.changed();
    },

    picker(laneId: string): Picker | null {
      const lane = laneOf(laneId);
      if (!lane) return null;
      const { repo } = lane;
      const chosen = memory.choices[laneId]?.[repo.mainRoot] !== undefined;
      if (repo.checkouts.length < 2 && !chosen) return null;
      return {
        repoName: baseName(repo.mainRoot),
        checkouts: [...repo.checkouts].sort((a, b) => b.activityMs - a.activityMs),
        reviewed: reviewedRoot(lane, memory),
        terminal: repo.current.root,
        fresh: [...(fresh.get(repo.mainRoot) ?? [])],
        chosen,
      };
    },

    /** For every lane that reviews a checkout other than its terminal's, that checkout's name. */
    reviewing(): Record<string, string> {
      const names: Record<string, string> = {};
      for (const [id, { repo }] of seenRepos) {
        const root = reviewedRoot({ id, repo, hasAgent: false }, memory);
        if (root !== repo.current.root) names[id] = nameOf(repo.checkouts.find((c) => c.root === root));
      }
      return names;
    },
  };
}

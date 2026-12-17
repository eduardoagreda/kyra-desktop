// Which checkout each lane reviews, and when Kyra moves a lane to the worktree its agent just made. Pure: the memory
// goes in and a new one comes out, so every order of events is testable.

import type { Away, Choice, Repo, WorktreeMemory } from "../../platform/review";

export type { Choice, WorktreeMemory };

/** `hasAgent`: `claude` or `codex` is in front of the lane's shell. `repo` is the one around its folder. */
export type FollowLane = { id: string; repo: Repo; hasAgent: boolean };

export type FollowPlan = {
  /** `known` as just seen and `choices` with the follows applied and the deleted worktrees dropped. */
  memory: WorktreeMemory;
  follow: { laneId: string; root: string }[];
  /** New worktrees nobody can be moved to: the author is told to choose. */
  ask: { mainRoot: string; roots: string[] }[];
  /** New worktrees that stay unplaced, to be marked in the picker; `ask` is the part the author is told about. */
  fresh: { mainRoot: string; roots: string[] }[];
  /** Lanes whose reviewed worktree is gone. */
  removed: { laneId: string; root: string }[];
};

export const emptyMemory = (): WorktreeMemory => ({ known: {}, choices: {} });

/** `choice` as the one `laneId` has in the repo of `mainRoot`; null removes it. */
export function setChoice(memory: WorktreeMemory, laneId: string, mainRoot: string, choice: Choice | null): WorktreeMemory {
  const { [laneId]: mine = {}, ...others } = memory.choices;
  const { [mainRoot]: before, ...rest } = mine;
  if (choice === null && before === undefined) return memory;
  const next = choice === null ? rest : { ...rest, [mainRoot]: choice };
  return { ...memory, choices: Object.keys(next).length === 0 ? others : { ...others, [laneId]: next } };
}

/** The author picked `root` for the lane in this repo, or null to go back to the terminal's checkout. */
export const choose = (memory: WorktreeMemory, laneId: string, mainRoot: string, root: string | null) =>
  setChoice(memory, laneId, mainRoot, root === null ? null : { root, by: "author" });

/** `laneId` reviews a checkout of another repo, or with null the one its terminal is in again. */
export function setAway(memory: WorktreeMemory, laneId: string, away: Away | null): WorktreeMemory {
  const { [laneId]: before, ...others } = memory.away ?? {};
  if (away === null && before === undefined) return memory;
  return { ...memory, away: away === null ? others : { ...others, [laneId]: away } };
}

/** The checkout of another repo that the lane reviews. It only counts while its terminal is in the repo it left. */
export function awayOf(memory: WorktreeMemory, laneId: string, home: string): Away | null {
  const away = memory.away?.[laneId];
  return away?.home === home ? away : null;
}

/** The author answered the notice about the checkout `root` when it was `at`. */
export const setDismissed = (memory: WorktreeMemory, laneId: string, root: string, at: string): WorktreeMemory => ({
  ...memory,
  dismissed: { ...memory.dismissed, [laneId]: { ...memory.dismissed?.[laneId], [root]: at } },
});

/** Every lane something is remembered about. */
export const lanesOf = ({ choices, away = {}, dismissed = {} }: WorktreeMemory) => [
  ...new Set([choices, away, dismissed].flatMap((part) => Object.keys(part))),
];

/** The lane was removed: what is remembered about it goes. */
export function forgetLane(memory: WorktreeMemory, laneId: string): WorktreeMemory {
  if (!lanesOf(memory).includes(laneId)) return memory;
  const without = <T>({ [laneId]: _, ...others }: Record<string, T>) => others;
  const next: WorktreeMemory = { ...memory, choices: without(memory.choices) };
  if (memory.away) next.away = without(memory.away);
  if (memory.dismissed) next.dismissed = without(memory.dismissed);
  return next;
}

/** The author's choice, else the one Kyra followed, else where the terminal is. A checkout that is gone does not count. */
export function reviewedRoot({ id, repo }: FollowLane, memory: WorktreeMemory): string {
  const choice = memory.choices[id]?.[repo.mainRoot];
  return choice && repo.checkouts.some(({ root }) => root === choice.root) ? choice.root : repo.current.root;
}

const sameList = (a: string[] | undefined, b: string[]) => a !== undefined && a.length === b.length && a.every((x, i) => x === b[i]);

/**
 * Compares the checkouts of the repos around `lanes` with the ones remembered. Only those repos: one that could not
 * be read is not one whose worktrees were all deleted.
 */
export function planFollow(lanes: FollowLane[], memory: WorktreeMemory): FollowPlan {
  let next = memory;
  const plan: Omit<FollowPlan, "memory"> = { follow: [], ask: [], fresh: [], removed: [] };
  const repos = new Map<string, FollowLane[]>();
  for (const lane of lanes) repos.set(lane.repo.mainRoot, [...(repos.get(lane.repo.mainRoot) ?? []), lane]);

  for (const [mainRoot, group] of repos) {
    const roots = group[0].repo.checkouts.map(({ root }) => root).sort();
    if (roots.length === 0) continue;
    const before = memory.known[mainRoot];
    if (!sameList(before, roots)) next = { ...next, known: { ...next.known, [mainRoot]: roots } };

    for (const { id } of group) {
      const choice = next.choices[id]?.[mainRoot];
      if (!choice || roots.includes(choice.root)) continue;
      plan.removed.push({ laneId: id, root: choice.root });
      next = setChoice(next, id, mainRoot, null);
    }
    if (before === undefined) continue;

    const agents = group.filter((lane) => lane.hasAgent);
    // One an agent is in already has its lane.
    const placed = new Set(agents.map((lane) => reviewedRoot(lane, next)));
    const added = roots.filter((root) => !before.includes(root) && !placed.has(root));
    if (added.length === 0) continue;
    if (added.length > 1 || agents.length > 1) plan.ask.push({ mainRoot, roots: added });
    if (added.length === 1 && agents.length === 1) {
      const [mine] = agents;
      const chosenByAuthor = next.choices[mine.id]?.[mainRoot]?.by === "author";
      // Reviewing a linked worktree already, by any of the three ways: the new one only gets marked.
      if (!chosenByAuthor && reviewedRoot(mine, next) === mainRoot) {
        plan.follow.push({ laneId: mine.id, root: added[0] });
        next = setChoice(next, mine.id, mainRoot, { root: added[0], by: "kyra" });
        continue;
      }
    }
    plan.fresh.push({ mainRoot, roots: added });
  }
  return { memory: next, ...plan };
}

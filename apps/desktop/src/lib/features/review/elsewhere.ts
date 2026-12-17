// Tells when the work of the lane on screen is in another repo, beside the one its terminal is in. It only looks at the
// lane on screen, and asks git only about the checkouts that may matter: there can be a hundred. The backend and the
// clock are injected, so every order of answers is testable.

import type { Checkout, Neighbour, Repo, Work } from "../../platform/review";

export type ElsewhereBackend = {
  neighbours(roots: string[]): Promise<Neighbour[]>;
  /** In the order of `roots`; null where it could not be read. */
  work(roots: string[]): Promise<(Work | null)[]>;
};

export type ElsewhereLane = {
  id: string;
  /** The repo its terminal is in. */
  home: Repo;
  /** The checkout it reviews there. */
  reviewed: string;
  /** The checkout of another repo it reviews now. */
  away: string | null;
  hasAgent: boolean;
};

export type Notice = {
  home: string;
  repo: Repo;
  checkout: Checkout;
  /** The branch and the commit it is at: a dismissed notice comes back when they change, not with every edit. */
  at: string;
};

export type ElsewhereHooks = {
  /** Where the checkout `root` was when its notice was dismissed in `laneId`. */
  dismissedAt(laneId: string, root: string): string | undefined;
  changed(): void;
};

export const LOOK_MS = 15_000;
/** Git has its own limits, so a slow disk answers before this: asking again sooner would only add to its work. */
const GIVE_UP_MS = 120_000;
/** The most checkouts git is asked about at once: of those that match, and of the others. */
const MATCHES_LIMIT = 6;
const OTHERS_LIMIT = 3;

export function createElsewhere(backend: ElsewhereBackend, hooks: ElsewhereHooks, now: () => number = Date.now) {
  let shown: ElsewhereLane | null = null;
  /** The only lane with an agent, and since when: what changes in any repo from then on is taken for its work. */
  let sole: { id: string; since: number } | null = null;
  let last: { about: string; at: number } | null = null;
  let asking: { about: string; since: number } | null = null;
  const notices = new Map<string, Notice>();
  /** By repo: the checkouts and branches it had. What appears later is new. */
  const known = new Map<string, Set<string>>();
  /** New checkouts, and those that went to a new branch: the branch, and when it was noticed. */
  const fresh = new Map<string, { branch: string | null; at: number }>();

  function note({ mainRoot, checkouts }: Repo) {
    const before = known.get(mainRoot);
    const names = checkouts.flatMap(({ root, branch }) => (branch === null ? [root] : [root, `branch ${branch}`]));
    known.set(mainRoot, new Set([...(before ?? []), ...names]));
    for (const { root, branch } of checkouts) {
      if (fresh.has(root) && fresh.get(root)!.branch !== branch) fresh.delete(root);
      const isNew = before && (!before.has(root) || (branch !== null && !before.has(`branch ${branch}`)));
      if (isNew) fresh.set(root, { branch, at: now() });
    }
  }

  function tell(laneId: string, notice: Notice | null) {
    const before = notices.get(laneId);
    if (notice) notices.set(laneId, notice);
    else notices.delete(laneId);
    if (before?.checkout.root !== notice?.checkout.root || before?.at !== notice?.at) hooks.changed();
  }

  async function ask(lane: ElsewhereLane, isLate: () => boolean) {
    const found = await backend.neighbours([lane.home.current.root, lane.reviewed]);
    // An older listing would take a new branch for one that is gone.
    if (isLate()) return;
    found.forEach(note);
    const since = sole?.id === lane.id ? sole.since : Infinity;
    const isFresh = (root: string, from: number) => (fresh.get(root)?.at ?? -1) >= from;
    const told = () => notices.get(lane.id)?.checkout.root;
    const relevant = found
      .flatMap((repo) => repo.checkouts.map((checkout) => ({ repo, checkout, matches: repo.matches.includes(checkout.root) })))
      .filter(({ checkout: { root, activityMs }, matches }) => root !== lane.away && (matches || root === told() || activityMs > since || isFresh(root, since)))
      .sort((a, b) => Number(b.checkout.root === told()) - Number(a.checkout.root === told()) || b.checkout.activityMs - a.checkout.activityMs);
    const candidates = [
      ...relevant.filter(({ matches }) => matches).slice(0, MATCHES_LIMIT),
      ...relevant.filter(({ matches }) => !matches).slice(0, OTHERS_LIMIT),
    ];
    const works = candidates.length === 0 ? [] : await backend.work(candidates.map(({ checkout }) => checkout.root));
    if (isLate()) return;

    const before = notices.get(lane.id);
    const wanted = candidates.flatMap(({ repo, checkout, matches }, index) => {
      const work = works[index];
      const { root } = checkout;
      const isTold = before?.checkout.root === root;
      // One that could not be read this time is not one whose work is gone.
      if (!work) return isTold ? [{ notice: before, latest: 0 }] : [];
      const at = `${checkout.branch ?? ""} ${work.head ?? ""}`;
      if (hooks.dismissedAt(lane.id, root) === at) return [];
      const counts = matches || isTold ? work.any || isFresh(root, 0) : isFresh(root, since) || (work.any && work.latestMs > since);
      if (!counts || !(lane.hasAgent || isTold)) return [];
      return [{ notice: { home: lane.home.mainRoot, repo, checkout, at }, latest: work.latestMs }];
    });
    // The one on screen stays while it holds: its button must not become another's under the pointer.
    const stays = wanted.find(({ notice }) => notice.checkout.root === before?.checkout.root);
    const newest = wanted.reduce<(typeof wanted)[number] | null>((a, b) => (a && a.latest >= b.latest ? a : b), null);
    tell(lane.id, (stays ?? newest)?.notice ?? null);
  }

  return {
    /** The lane on screen as it is now, and the only lane with an agent if there is one. Called as often as they are listed. */
    look(lane: ElsewhereLane | null, soleAgent: string | null) {
      if (soleAgent !== (sole?.id ?? null)) sole = soleAgent === null ? null : { id: soleAgent, since: now() };
      shown = lane;
      if (!lane) return;
      const about = [lane.id, lane.home.current.root, lane.reviewed, lane.away].join("\0");
      if (asking?.about === about && now() - asking.since < GIVE_UP_MS) return;
      if (last?.about === about && now() - last.at < LOOK_MS) return;
      const question = (asking = { about, since: now() });
      last = { about, at: now() };
      void ask(lane, () => asking !== question || shown?.id !== lane.id)
        // The next look tries again; what was said stays.
        .catch((error) => console.error("looking at the other repos failed", error))
        .finally(() => {
          if (asking === question) asking = null;
        });
    },

    /** Only while the terminal of `laneId` is in the repo `home`. */
    notice(laneId: string, home: string): Notice | null {
      const notice = notices.get(laneId);
      return notice?.home === home ? notice : null;
    },

    /** The notice of `laneId` was answered, or the lane is gone. */
    clear(laneId: string) {
      // What is on its way was asked before the answer.
      asking = null;
      tell(laneId, null);
    },
  };
}

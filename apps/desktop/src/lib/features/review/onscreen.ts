// Which lane's review is on screen and which checkout it reviews: the one `rootOf` says of the repo around the lane's
// folder, asked again when the lane moves. The backend is injected, so every order of answers is testable.

import type { Repo } from "../../platform/review";
import type { createReview, DocPlace } from "./review";

export type LanePlace = { id: string; folder: string };

/**
 * `onFailure` gets the lane whose checkout could not be looked for, and null once one could. `onLooking` gets the lane
 * whose checkout is being looked for while the files of the one it had are still on screen, and null when none is.
 */
export function createOnScreen(
  repos: (folders: string[]) => Promise<(Repo | null)[]>,
  review: ReturnType<typeof createReview>,
  onFailure: (laneId: string | null) => void,
  onLooking: (laneId: string | null) => void,
  /** The checkout of `repo` that `laneId` reviews; by default the one its terminal is in. */
  rootOf: (laneId: string, repo: Repo) => string = (_, repo) => repo.current.root,
  /** The checkout the documents of `laneId` are read from when its code is `root`; by default that same one. */
  docRootOf: (laneId: string, root: string) => string = (_, root) => root,
) {
  let lane: LanePlace | null = null;
  let isVisible = true;
  /** The last answer about each lane: the folder it was about and the repo there. */
  const answers = new Map<string, { folder: string | null; repo: Repo | null }>();
  const rootOfAnswer = (id: string) => {
    const repo = answers.get(id)?.repo;
    return repo ? rootOf(id, repo) : null;
  };
  let asking: LanePlace | null = null;
  let looking: string | null = null;

  function setLooking(laneId: string | null) {
    if (laneId === looking) return;
    looking = laneId;
    onLooking(laneId);
  }

  async function ask({ id, folder }: LanePlace) {
    if (asking?.id === id && asking.folder === folder) return;
    const question = (asking = { id, folder });
    // With no earlier answer nothing is on screen yet, so there is nothing that could be taken for this checkout's.
    setLooking(rootOfAnswer(id) ? id : null);
    try {
      const [repo] = await repos([folder]);
      if (asking !== question) return;
      asking = null;
      setLooking(null);
      answers.set(id, { folder, repo });
      onFailure(null);
      review.show(id, rootOfAnswer(id));
    } catch (error) {
      if (asking !== question) return;
      asking = null;
      setLooking(null);
      // The next update asks again.
      console.error("review_repos failed", error);
      onFailure(id);
    }
  }

  function sync() {
    if (!lane || !review.state().lanes[lane.id]?.open) {
      asking = null;
      setLooking(null);
      return review.show(null, null);
    }
    const last = answers.get(lane.id);
    const root = rootOfAnswer(lane.id);
    // While there is no checkout to show, no lane is on screen: without a root the review would say there is no repo.
    review.show(root === null ? null : lane.id, root, root === null ? undefined : docRootOf(lane.id, root));
    if (root === null || last?.folder !== lane.folder) return void (isVisible && ask(lane));
    asking = null;
    setLooking(null);
    // A lookup may have failed in another folder, before the lane came back.
    onFailure(null);
  }

  return {
    /** Every lane there is and the one shown, as often as they are listed. */
    update(lanes: LanePlace[], shownId: string | null) {
      lane = lanes.find(({ id }) => id === shownId) ?? null;
      const ids = new Set(lanes.map(({ id }) => id));
      for (const id of Object.keys(review.state().lanes)) {
        if (ids.has(id)) continue;
        answers.delete(id);
        review.forget(id);
      }
      // The review of every lane is on until the user hides it.
      if (lane && !review.state().lanes[lane.id]) review.toggle(lane.id);
      sync();
    },

    /** The repos around the folders of lanes, learned some other way: they stand for asking, and for what changed since. */
    seen(found: { id: string; folder: string; repo: Repo }[]) {
      for (const { id, folder, repo } of found) answers.set(id, { folder, repo });
      sync();
    },

    /** What decides the checkout of a lane changed. */
    refresh: sync,

    /** Nothing is asked or watched while nobody can see the window. */
    visible(value: boolean) {
      isVisible = value;
      review.visible(value);
      sync();
    },

    /**
     * The user asked for the review of the lane on screen, or to hide it if it `hasArea` there. One that is on with
     * nothing to show stays on. Returns whether the user has to be told when there is nothing to show.
     */
    toggle(hasArea: boolean): boolean {
      if (!lane) return false;
      // What is around the folder may have changed while nobody looked.
      const last = answers.get(lane.id);
      if (last) answers.set(lane.id, { ...last, folder: null });
      if (hasArea || !review.state().lanes[lane.id]?.open) review.toggle(lane.id);
      sync();
      return !hasArea;
    },

    /** The user scrolled `path` in the pane of `laneId`. */
    scrolled(laneId: string, path: string, scrollTop: number) {
      if (lane?.id === laneId && review.state().lanes[laneId]?.file?.file.path === path) review.scrolled(scrollTop);
    },

    /** The user scrolled the document `path` in the pane of `laneId`. */
    docScrolled(laneId: string, path: string, scrollTop: number, place: DocPlace | null = null) {
      if (lane?.id === laneId && review.state().lanes[laneId]?.doc?.entry.path === path) review.docScrolled(scrollTop, place);
    },
  };
}

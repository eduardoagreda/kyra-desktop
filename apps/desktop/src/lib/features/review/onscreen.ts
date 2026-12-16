// Which lane's review is on screen and which checkout it reviews: the one around the lane's folder, asked again when
// the lane moves. The backend is injected, so every order of answers is testable.

import type { Repo } from "../../platform/review";
import type { createReview } from "./review";

export type LanePlace = { id: string; folder: string };

/** `onFailure` gets the lane whose checkout could not be looked for, and null once one could. */
export function createOnScreen(
  repos: (folders: string[]) => Promise<(Repo | null)[]>,
  review: ReturnType<typeof createReview>,
  onFailure: (laneId: string | null) => void,
) {
  let lane: LanePlace | null = null;
  /** The last answer about each lane: the folder it was about and the checkout there. */
  const answers = new Map<string, { folder: string | null; root: string | null }>();
  let asking: LanePlace | null = null;

  async function ask({ id, folder }: LanePlace) {
    if (asking?.id === id && asking.folder === folder) return;
    const question = (asking = { id, folder });
    try {
      const [repo] = await repos([folder]);
      if (asking !== question) return;
      asking = null;
      const root = repo?.current.root ?? null;
      answers.set(id, { folder, root });
      onFailure(null);
      review.show(id, root);
    } catch (error) {
      if (asking !== question) return;
      asking = null;
      // The next update asks again.
      console.error("review_repos failed", error);
      onFailure(id);
    }
  }

  function sync() {
    if (!lane || !review.state().lanes[lane.id]?.open) {
      asking = null;
      return review.show(null, null);
    }
    const last = answers.get(lane.id);
    const root = last?.root ?? null;
    // While there is no checkout to show, no lane is on screen: without a root the review would say there is no repo.
    review.show(root === null ? null : lane.id, root);
    if (root === null || last?.folder !== lane.folder) return void ask(lane);
    asking = null;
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
      sync();
    },

    /** Opens or closes the review of the lane on screen. */
    toggle() {
      if (!lane) return;
      // What is around the folder may have changed while nobody looked.
      const last = answers.get(lane.id);
      if (last) answers.set(lane.id, { ...last, folder: null });
      review.toggle(lane.id);
      sync();
    },

    /** The user scrolled `path` in the pane of `laneId`. */
    scrolled(laneId: string, path: string, scrollTop: number) {
      if (lane?.id === laneId && review.state().lanes[laneId]?.file?.file.path === path) review.scrolled(scrollTop);
    },
  };
}

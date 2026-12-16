// Whether the open review has an area beside the terminal, and what is said for a moment when it has nothing to
// show. Every time the area comes or goes the terminal is resized, and its program redraws.

import { hasCode, problemOf } from "./files";
import { realTimers, type LaneReview, type ReviewTimers } from "./review";

/** How long the changes have to be gone before the area goes: an agent may be undoing one to make another. */
export const SETTLE_MS = 1000;
export const NOTICE_MS = 2000;

/** `area`: the review to draw, or null for a terminal at full size. */
export type Space = { area: LaneReview | null; notice: string | null };

/** `onLeft` gets the lane whose review was on screen and is not any more. */
export function createSpace(
  onChange: (space: Space) => void,
  onLeft: (laneId: string) => void,
  timers: ReviewTimers = realTimers,
) {
  let space: Space = { area: null, notice: null };
  let laneId: string | null = null;
  let review: LaneReview | null = null;
  let failed = false;
  let answered = false;
  /** The user asked for the review and has not been told yet, or not for long enough. */
  let announcing = false;
  let settling: unknown;
  let telling: unknown;

  function stop(timer: unknown): undefined {
    if (timer !== undefined) timers.clearTimer(timer);
  }

  function set(next: Space) {
    if (next.area === space.area && next.notice === space.notice) return;
    const left = space.area !== null && next.area === null;
    space = next;
    if (left) onLeft(laneId!);
    onChange(space);
  }

  function sync() {
    const code = review && hasCode(review) ? review : null;
    const isFirstAnswer = !answered && review?.answered;
    answered = review?.answered ?? false;
    let { area } = space;
    if (code || !review || isFirstAnswer) {
      settling = stop(settling);
      area = code;
    } else if (!answered) {
      // Another checkout, not read yet: it may have changes too.
      settling = stop(settling);
    } else if (area && settling === undefined) {
      settling = timers.setTimer(() => {
        settling = undefined;
        set({ ...space, area: null });
      }, SETTLE_MS);
    }

    if ((code && answered) || !review) announcing = false;
    const isKnown = announcing && !code && (answered || failed);
    const notice = isKnown && review ? (problemOf(review, failed) ?? "No changes") : null;
    if (notice === null) telling = stop(telling);
    else telling ??= timers.setTimer(() => {
      announcing = false;
      sync();
    }, NOTICE_MS);
    set({ area, notice });
  }

  return {
    /** The lane on screen with its review, and whether its checkout could not be looked for. */
    update(id: string | null, next: LaneReview | undefined, hasFailed: boolean) {
      if (id !== laneId) {
        review = null;
        sync();
      }
      laneId = id;
      review = next?.open ? next : null;
      failed = hasFailed;
      sync();
    },

    /** The user asked for the review: if there is nothing to show, it says so as soon as it is known. */
    announce() {
      announcing = true;
      telling = stop(telling);
      sync();
    },
  };
}

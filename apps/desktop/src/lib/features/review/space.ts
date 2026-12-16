// Whether the open review has an area beside the terminal (changes, or a document that belongs to the lane), and what
// is said when it has nothing to show or is still looking. Every time the area comes or goes the terminal is resized, and its program redraws.

import { hasView, problemOf } from "./files";
import { realTimers, type LaneReview, type ReviewTimers } from "./review";

/** How long the changes have to be gone before the area goes: an agent may be undoing one to make another. */
export const SETTLE_MS = 1000;
export const NOTICE_MS = 2000;
/** What is said, for as long as it takes, when the review was asked for and git has not answered yet. */
export const PENDING = "Looking for changes…";
/** What is said when the lane went to another checkout and the files of the old one are still on screen. */
export const LOOKING = "Looking for this terminal's checkout…";
/** An answer about the checkout is usually there within this time; the notice would only blink. */
export const LOOKING_MS = 400;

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
  /** The checkout of the lane is being looked for. */
  let looking = false;
  /** ...and it is taking long enough to say so. */
  let lookingLong = false;
  let waiting: unknown;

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
    const code = review && hasView(review) ? review : null;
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
    // Known once git has answered and so have the documents, or git said why it cannot.
    const problem = review && (problemOf(review, failed) ?? review.docsProblem);
    const isKnown = (answered || failed) && (review?.docsAnswered === true || !!problem);
    let notice: string | null = null;
    if (announcing && !code && review) notice = isKnown ? (problem ?? "No changes") : PENDING;
    // Only a notice that says what the review found goes away by itself; waiting lasts as long as the wait.
    if (notice === null || notice === PENDING) telling = stop(telling);
    else telling ??= timers.setTimer(() => {
      announcing = false;
      sync();
    }, NOTICE_MS);
    if (lookingLong && area) notice = LOOKING;
    set({ area, notice });
  }

  return {
    /**
     * The lane on screen with its review, whether its checkout could not be looked for, and whether it is being looked
     * for now: until then, the review shown is that of the checkout the lane had.
     */
    update(id: string | null, next: LaneReview | undefined, hasFailed: boolean, isLooking = false) {
      if (id !== laneId) {
        review = null;
        looking = lookingLong = false;
        waiting = stop(waiting);
        sync();
      }
      laneId = id;
      review = next?.open ? next : null;
      failed = hasFailed;
      if (!isLooking) {
        looking = lookingLong = false;
        waiting = stop(waiting);
      } else if (!looking) {
        looking = true;
        waiting = timers.setTimer(() => {
          waiting = undefined;
          lookingLong = true;
          sync();
        }, LOOKING_MS);
      }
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

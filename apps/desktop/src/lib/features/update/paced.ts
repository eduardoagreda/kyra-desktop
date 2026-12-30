// The steps of an update go faster than anyone can read: each one stays on screen for a moment before the next.

import type { ReviewTimers } from "../review/review";
import { rows, type Progress } from "./progress";

/** How long each change of a step is on screen, at least. */
export const STEP_SEEN_MS = 900;

const look = (p: Progress) =>
  rows(p)
    .map((r) => r.state)
    .join();

export function createPaced(show: (progress: Progress | null) => void, timers: ReviewTimers) {
  let last: Progress | null = null;
  /** What waits its turn, oldest first. */
  let queue: Progress[] = [];
  let timer: unknown = null;
  let waiting: (() => void)[] = [];

  function put(p: Progress | null) {
    last = p;
    show(p);
  }
  function free() {
    const told = waiting;
    waiting = [];
    for (const resolve of told) resolve();
  }
  function hold() {
    timer = timers.setTimer(() => {
      timer = null;
      const next = queue.shift();
      if (next === undefined) return free();
      put(next);
      hold();
    }, STEP_SEEN_MS);
  }

  return {
    show(p: Progress | null) {
      // Nobody is looking at the steps, or there is something to read at once: nothing waits its turn.
      if (p === null || p.failure !== null || p.hidden) {
        if (timer !== null) timers.clearTimer(timer);
        timer = null;
        queue = [];
        put(p);
        return free();
      }
      const before = queue.at(-1) ?? last;
      const same = before !== null && !before.hidden && look(before) === look(p);
      if (same && queue.length > 0) queue[queue.length - 1] = p;
      else if (same) put(p);
      else if (timer === null) {
        put(p);
        hold();
      } else queue.push(p);
    },
    /** Resolves once the last step was on screen for its moment. */
    seen: () => (timer === null ? Promise.resolve() : new Promise<void>((resolve) => waiting.push(resolve))),
  };
}

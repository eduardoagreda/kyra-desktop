// Re-lists the sessions every few seconds while Kyra is visible, so a lane follows `cd` and the program in
// front without a reload. Timers and page visibility are injected, so it is testable with fake timers.

export const REFRESH_MS = 5_000;

export type Visibility = {
  isVisible: () => boolean;
  /** Registers `handler` for visibility changes; returns the function that unregisters it. */
  onChange: (handler: () => void) => () => void;
};

export type Timers = {
  every: (fn: () => void, ms: number) => unknown;
  stop: (handle: unknown) => void;
};

/** Calls `refresh` every `ms` while visible and never while hidden, one call at a time; returns stop. */
export function startAutoRefresh(
  refresh: () => Promise<void>,
  visibility: Visibility,
  timers: Timers,
  ms = REFRESH_MS,
): () => void {
  let handle: unknown = null;
  let inFlight = false;

  const tick = async () => {
    if (inFlight) return;
    inFlight = true;
    try {
      await refresh();
    } finally {
      inFlight = false;
    }
  };
  const sync = () => {
    if (visibility.isVisible() && handle === null) handle = timers.every(tick, ms);
    if (!visibility.isVisible() && handle !== null) {
      timers.stop(handle);
      handle = null;
    }
  };

  sync();
  const unlisten = visibility.onChange(sync);
  return () => {
    unlisten();
    if (handle !== null) timers.stop(handle);
    handle = null;
  };
}

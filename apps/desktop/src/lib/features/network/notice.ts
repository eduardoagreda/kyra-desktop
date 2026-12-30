// Tells that there is no internet, and that it came back.

import { t } from "../../i18n/language.svelte";
import type { ReviewTimers } from "../review/review";
import type { ToastOptions } from "../toasts/toasts";

/** A shorter cut is not told: changing from one Wi-Fi to another is one. */
export const GONE_AFTER_MS = 3000;

export type NetworkNoticeDeps = {
  push: (message: string, options?: ToastOptions) => number;
  dismiss: (id: number) => void;
  timers: ReviewTimers;
};

export function createNetworkNotice(deps: NetworkNoticeDeps) {
  /** The cut that is not told yet. */
  let waiting: unknown = null;
  /** The notice of the cut; the person may have closed it. */
  let notice: number | null = null;

  function stop() {
    if (waiting !== null) deps.timers.clearTimer(waiting);
    waiting = null;
  }

  return {
    gone() {
      if (waiting !== null || notice !== null) return;
      waiting = deps.timers.setTimer(() => {
        waiting = null;
        notice = deps.push(t("network.gone"), { sticky: true });
      }, GONE_AFTER_MS);
    },
    back() {
      stop();
      if (notice === null) return;
      deps.dismiss(notice);
      notice = null;
      deps.push(t("network.back"), { good: true });
    },
    stop,
  };
}

export type NetworkSource = {
  /** Calls `handler` each time the network goes or comes back; resolves to the function that stops listening. */
  listen: (handler: (up: boolean) => void) => Promise<() => void>;
  /** Whether there is no network now. */
  gone: () => Promise<boolean>;
};

/** Tells `told` what the system says, and first whether Kyra opened without a network; returns what stops it. */
export function followNetwork(source: NetworkSource, told: (up: boolean) => void): () => void {
  /** The answer is old once there is newer news, or nobody to tell. */
  let answered = false;
  const listening = source.listen((up) => {
    answered = true;
    told(up);
  });
  // Without news of the return, a notice that there is no network would stay: then it is not asked.
  listening
    .then(source.gone)
    .then((gone) => {
      if (gone && !answered) told(false);
    })
    .catch((cause) => console.error("the network is not followed", cause));
  return () => {
    answered = true;
    listening.then(
      (stop) => stop(),
      () => {},
    );
  };
}

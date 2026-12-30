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

// "Update" to the installed version: the download, then the look at the agents, then the install. One at a time.

import type { UpdateProgressEvent } from "../../platform/tauri";
import type { ToastOptions } from "../toasts/toasts";
import type { Preparation } from "./preparing";
import { createProgress, type Progress } from "./progress";

export type InstallingDeps = {
  download: (version: string) => Promise<void>;
  /** Kyra ends when it succeeds. */
  install: (version: string) => Promise<void>;
  /** The steps with the agents: `start` begins them or brings their dialog back. */
  preparing: { start: () => Promise<void>; close: () => void };
  show: (progress: Progress | null) => void;
  toast: (message: string, options: ToastOptions) => number;
  dismiss: (id: number) => void;
};

/** The dialog of the progress and the one of the agents are both modal: the agents' goes first, and a failure is told
 * whatever else there is. */
export const progressOnScreen = (progress: Progress | null, preparation: Preparation | null): boolean =>
  progress !== null && !progress.hidden && (preparation === null || progress.failure !== null);

export function createInstalling(deps: InstallingDeps) {
  let phase: "idle" | "downloading" | "preparing" | "installing" = "idle";
  let version = "";
  const progress = createProgress({
    show: deps.show,
    toast: deps.toast,
    dismiss: deps.dismiss,
    // While the agents are looked at, what the person wants to see is their dialog.
    shown: () => {
      if (phase === "preparing") void deps.preparing.start();
    },
  });

  async function download() {
    phase = "downloading";
    progress.start(version);
    try {
      await deps.download(version);
    } catch (cause) {
      phase = "idle";
      progress.fail(cause);
      return;
    }
    progress.downloaded();
    phase = "preparing";
    await deps.preparing.start();
  }

  async function install() {
    phase = "installing";
    // The look that said "ready" is still being told.
    await Promise.resolve();
    deps.preparing.close();
    try {
      await deps.install(version);
      progress.installed();
    } catch (cause) {
      phase = "idle";
      progress.fail(cause);
    }
  }

  return {
    /** "Update": starts, or shows the one under way. */
    async update(wanted: string): Promise<void> {
      if (phase !== "idle") return progress.show();
      version = wanted;
      await download();
    },
    /** What the steps with the agents say; once they are done, the install. */
    prepared(preparation: Preparation | null) {
      if (phase === "preparing" && preparation?.step.at === "ready") void install();
    },
    report: progress.report,
    hide: progress.hide,
    /** Closing what a failure said. */
    close: progress.close,
  };
}

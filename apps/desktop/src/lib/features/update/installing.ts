// "Update" to the installed version: the download, then the look at the agents, then the install. One at a time.

import type { ToastOptions } from "../toasts/toasts";
import type { Preparation } from "./preparing";
import { createProgress, type Progress } from "./progress";

export type InstallingDeps = {
  download: (version: string) => Promise<void>;
  /** Kyra ends when it succeeds. */
  install: (version: string) => Promise<void>;
  /** The steps with the agents: `start` begins them or brings their dialog back, and rejects when they cannot begin. */
  preparing: { start: () => Promise<void>; close: () => void };
  show: (progress: Progress | null) => void;
  toast: (message: string, options: ToastOptions) => number;
  dismiss: (id: number) => void;
};

/** The progress and the agents take the same place on screen: the agents go first, and a failure is told whatever else
 * there is. */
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
      if (phase === "preparing") void lookAtAgents();
    },
  });

  /** A look that fails ends the update with its failure, so that "Update" starts it over. */
  async function lookAtAgents() {
    try {
      await deps.preparing.start();
    } catch (cause) {
      console.error("the steps with the agents could not start", cause);
      if (phase !== "preparing") return;
      phase = "idle";
      progress.fail(cause);
    }
  }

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
    await lookAtAgents();
  }

  async function install() {
    phase = "installing";
    // Hidden while the agents saved, it comes back: Kyra is about to end and open again.
    progress.saved();
    progress.show();
    try {
      // `prepared` is told from inside the preparation's `show`, in the middle of the step that said "ready"
      // (`apply` in preparing.ts): closing waits for that step to be through, or it would go on with nothing.
      await Promise.resolve();
      deps.preparing.close();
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
      if (phase !== "preparing" || preparation === null) return;
      if (preparation.step.at === "ready") void install();
      else if (preparation.step.at === "saving" && preparation.shown) progress.reveal();
    },
    report: progress.report,
    hide: progress.hide,
    /** Closing what a failure said. */
    close: progress.close,
  };
}

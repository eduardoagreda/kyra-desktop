// "Update" to the installed version: the download, the look at the agents, the new version made ready, the pause and
// the restart. One at a time.

import type { ToastOptions } from "../toasts/toasts";
import type { Preparation } from "./preparing";
import { createProgress, type Progress } from "./progress";

export type InstallingDeps = {
  download: (version: string) => Promise<void>;
  /** Signs the new version and leaves it ready beside the installed one. */
  prepare: (version: string) => Promise<void>;
  /** Puts the ready version in place; Kyra ends when it succeeds. */
  install: () => Promise<void>;
  /** The last step was on screen for its moment. */
  seen: () => Promise<void>;
  pause: { open: (version: string) => Promise<void>; back: () => Promise<void>; later: () => void };
  /** The version that waits for a restart, or null. */
  ready: (version: string | null) => void;
  /** Whether an update is under way: from "Update" until its pause is on screen, and from the end of the pause on. */
  underWay: (yes: boolean) => void;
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
  let phase: "idle" | "downloading" | "preparing" | "signing" | "paused" | "installing" = "idle";
  function go(next: typeof phase) {
    phase = next;
    // The pause says it by itself, once it is on screen.
    if (next !== "paused") deps.underWay(next !== "idle");
  }
  let version = "";
  /** The version signed and on disk. */
  let ready: string | null = null;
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
      go("idle");
      progress.fail(cause);
    }
  }

  async function download() {
    go("downloading");
    progress.start(version);
    try {
      await deps.download(version);
    } catch (cause) {
      go("idle");
      progress.fail(cause);
      return;
    }
    progress.downloaded();
    go("preparing");
    await lookAtAgents();
  }

  const setReady = (next: string | null) => {
    ready = next;
    deps.ready(next);
  };

  async function makeReady() {
    go("signing");
    // Hidden while the agents saved, it comes back: Kyra is about to ask for its restart.
    progress.saved();
    progress.show();
    try {
      // `prepared` is told from inside the preparation's `show`, in the middle of the step that said "ready"
      // (`apply` in preparing.ts): closing waits for that step to be through, or it would go on with nothing.
      await Promise.resolve();
      deps.preparing.close();
      if (ready !== version) {
        setReady(null);
        await deps.prepare(version);
      }
    } catch (cause) {
      go("idle");
      progress.fail(cause);
      return;
    }
    progress.installed();
    await deps.seen();
    setReady(version);
    go("paused");
    progress.close();
    await deps.pause.open(version);
    if (phase === "paused") deps.underWay(false);
  }

  return {
    /** "Update": starts, or shows the one under way. */
    async update(wanted: string): Promise<void> {
      if ((phase === "paused" || phase === "idle") && wanted === ready) {
        // Also after a failure since: what is ready stays so.
        progress.close();
        version = wanted;
        go("paused");
        return deps.pause.back();
      }
      if (phase !== "idle" && phase !== "paused") return progress.show();
      // The pause of another version may wait behind a dialog: its restart is no longer to come.
      deps.pause.later();
      version = wanted;
      await download();
    },
    /** The pause ended: Kyra restarts in the ready version. */
    async restart(): Promise<void> {
      if (phase !== "paused") return;
      go("installing");
      try {
        await deps.install();
      } catch (cause) {
        // Nothing is ready after a failure: "Update" starts over.
        go("idle");
        setReady(null);
        progress.resume(version);
        progress.saved();
        progress.fail(cause);
      }
    },
    /** Some agent worked since it saved: they are asked again, and the pause comes back. */
    async saveAgain(): Promise<void> {
      if (phase !== "paused") return;
      go("preparing");
      progress.resume(version);
      await lookAtAgents();
    },
    /** What the steps with the agents say; once they are done, the new version is made ready. */
    prepared(preparation: Preparation | null) {
      if (phase !== "preparing" || preparation === null) return;
      if (preparation.step.at === "ready") void makeReady();
      else if (preparation.step.at === "saving" && preparation.shown) progress.reveal();
    },
    report: progress.report,
    hide: progress.hide,
    /** Closing what a failure said. */
    close: progress.close,
  };
}

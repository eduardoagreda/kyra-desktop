// Git Bash missing on Windows: whether it is, what is on screen about it, and the one install. Pure.

import type { GitBashStep, Preferences } from "../../platform/protocol";

export type GitBash = {
  /** This computer has no Git Bash, as last asked. */
  missing: boolean;
  /** The message that asks what to do is wanted on screen. */
  asking: boolean;
  /** How the install the person asked for goes, or how it ended; null when there is none to tell. */
  step: GitBashStep | null;
};

export type GitBashDeps = {
  found(): Promise<{ gitBash: boolean; gitInstalling: boolean }>;
  install(onStep: (step: GitBashStep) => void): Promise<void>;
  choose(patch: Partial<Preferences>): void;
  changed(state: GitBash): void;
};

export const NO_GIT_BASH_NEWS: GitBash = { missing: false, asking: false, step: null };

export function createGitBash(deps: GitBashDeps) {
  let state = NO_GIT_BASH_NEWS;
  const set = (patch: Partial<GitBash>) => {
    state = { ...state, ...patch };
    deps.changed(state);
  };
  const running = () => state.step !== null && state.step.state !== "ready" && state.step.state !== "failed";

  /** Whether an installer of Git still runs, from an install that is not this one. */
  async function look(): Promise<boolean> {
    try {
      const { gitBash, gitInstalling } = await deps.found();
      set({ missing: !gitBash });
      return gitInstalling;
    } catch (cause) {
      console.error("shell_found failed", cause);
      return false;
    }
  }

  return {
    look,
    /** At start: says it is missing, unless the person went without it. */
    async start(preferences: Pick<Preferences, "shell" | "gitBashSkipped">) {
      const installing = await look();
      if (state.missing && !installing && !preferences.gitBashSkipped && preferences.shell !== "powershell") set({ asking: true });
    },
    /** The person asks for the install, from Settings. One under way is on screen already. */
    ask() {
      if (!running()) set({ asking: true, step: null });
    },
    /** The only thing that downloads anything. */
    install() {
      if (running()) return;
      set({ asking: false, step: { state: "looking" } });
      const tell = (step: GitBashStep) => {
        set(step.state === "ready" ? { step, missing: false } : { step });
        if (step.state === "ready") deps.choose({ shell: "git-bash", gitBashSkipped: false });
      };
      deps.install(tell).catch((cause) => {
        console.error("git_bash_install failed", cause);
        tell({ state: "failed", reason: "installer" });
      });
    },
    usePowerShell() {
      set({ asking: false, step: null });
      deps.choose({ shell: "powershell", gitBashSkipped: true });
    },
    /** Decides nothing: it is said again at the next start. */
    close() {
      if (!running()) set({ asking: false, step: null });
    },
  };
}

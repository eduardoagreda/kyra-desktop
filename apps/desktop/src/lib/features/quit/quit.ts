// Cmd+Q: ask (unless told not to), stop the agents when chosen, then exit. Tauri is injected, so every
// path is testable; the dialog component only renders `QuitDialogState` and forwards the choice.

import type { AgentInfo, Preferences } from "../../platform/protocol";

export const DEFAULT_PREFERENCES: Preferences = { confirmQuit: true, stopAgents: true };

export type QuitDialogState = { agents: AgentInfo[] };
export type QuitChoice = { stopAgents: boolean; dontAsk: boolean };

export type QuitDeps = {
  agents: () => Promise<AgentInfo[]>;
  stop: (sessionId: string) => Promise<void>;
  exit: () => Promise<void>;
  load: () => Promise<Preferences>;
  save: (preferences: Preferences) => Promise<void>;
  /** Opens the dialog, or closes it with `null`. */
  show: (dialog: QuitDialogState | null) => void;
  notify: (message: string) => void;
};

const describe = (cause: unknown) => (cause instanceof Error ? cause.message : String(cause));

const KIB_PER_MB = 1024;
const KIB_PER_GB = 1024 * 1024;

/** `512 MB` below a GiB, `1.5 GB` from there. */
export function formatFootprint(kib: number): string {
  if (kib >= KIB_PER_GB) return `${(kib / KIB_PER_GB).toFixed(1)} GB`;
  return `${Math.floor(kib / KIB_PER_MB)} MB`;
}

export const stopLabel = (agents: AgentInfo[]) =>
  `Stop agents (${agents.length} running, ~${formatFootprint(agents.reduce((sum, a) => sum + a.footprint_kib, 0))})`;

export const agentLine = (agent: AgentInfo, laneTitle: string) =>
  `${laneTitle} · ${agent.name} · ${formatFootprint(agent.footprint_kib)}`;

export function createQuitFlow(deps: QuitDeps) {
  let phase: "idle" | "asking" | "quitting" = "idle";
  let agents: AgentInfo[] = [];

  /** Stops (all at once, all awaited) when asked; a failed stop is reported once and never blocks the exit. */
  async function finish(stopAgents: boolean) {
    phase = "quitting";
    if (stopAgents && agents.length > 0) {
      const results = await Promise.allSettled(agents.map((agent) => deps.stop(agent.session_id)));
      const failed = results.filter((r): r is PromiseRejectedResult => r.status === "rejected");
      if (failed.length > 0) {
        deps.notify(`Could not stop ${failed.length} agent(s): ${describe(failed[0].reason)}`);
      }
    }
    try {
      await deps.exit();
    } catch (cause) {
      phase = "idle";
      deps.notify(`quitting Kyra: ${describe(cause)}`);
    }
  }

  return {
    /** Cmd+Q or the menu's Quit; ignored while a dialog is open or a quit is under way. */
    async requested() {
      if (phase !== "idle") return;
      phase = "asking";
      const preferences = await deps.load().catch(() => DEFAULT_PREFERENCES);
      agents = await deps.agents().catch((cause) => {
        deps.notify(`listing the agents: ${describe(cause)}`);
        return [];
      });
      if (!preferences.confirmQuit) return finish(preferences.stopAgents);
      deps.show({ agents });
    },

    /** Quit: "Don't ask again" saves this choice first; a failed save is reported and the quit goes on. */
    async confirm(choice: QuitChoice) {
      if (phase !== "asking") return;
      deps.show(null);
      if (choice.dontAsk) {
        await deps
          .save({ confirmQuit: false, stopAgents: choice.stopAgents })
          .catch((cause) => deps.notify(`saving the quit preference: ${describe(cause)}`));
      }
      await finish(choice.stopAgents);
    },

    /** Closes the dialog; nothing is sent or saved. */
    cancel() {
      if (phase !== "asking") return;
      phase = "idle";
      deps.show(null);
    },
  };
}

export type QuitFlow = ReturnType<typeof createQuitFlow>;

/** What a key does in the quit dialog: Esc cancels; Enter quits unless a button has focus, which then acts. */
export function dialogKey(key: string, focusedTag: string): "confirm" | "cancel" | "pass" {
  if (key === "Escape") return "cancel";
  if (key === "Enter" && focusedTag !== "BUTTON") return "confirm";
  return "pass";
}

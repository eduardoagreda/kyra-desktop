// Cmd+Q: ask (unless told not to), stop the agents when chosen, then exit. Tauri is injected, so every
// path is testable; the dialog component only renders `QuitDialogState` and forwards the choice.

import { DEFAULT_PREFERENCES, type PreferencesStore } from "../../platform/preferences";
import type { AgentInfo } from "../../platform/protocol";
import { t } from "../../i18n/language.svelte";

/** `stopAgents` is how the box for the agents starts, when it is not ticked by default. */
export type QuitDialogState = { agents: AgentInfo[]; stopAgents?: boolean };
export type QuitChoice = { stopAgents: boolean; dontAsk: boolean };

export type QuitDeps = {
  agents: () => Promise<AgentInfo[]>;
  stop: (sessionId: string) => Promise<void>;
  exit: () => Promise<void>;
  /** Shared with the settings dialog: saving the quit choice must not drop the other preferences. */
  preferences: Pick<PreferencesStore, "get" | "update">;
  /** Opens the dialog, or closes it with `null`. */
  show: (dialog: QuitDialogState | null) => void;
  notify: (message: string) => void;
  /** Git is being downloaded or installed: the person is told before Kyra goes, asked for it or not. */
  installingGit?: () => boolean;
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
  t("quit.stopAgents", { count: agents.length, footprint: formatFootprint(agents.reduce((sum, a) => sum + a.footprint_kib, 0)) });

/** One agent in the quit dialog, after the name of its lane. */
export const agentLine = (agent: AgentInfo, lane: string) =>
  `${lane} · ${agent.name} · ${formatFootprint(agent.footprint_kib)}`;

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
        deps.notify(t("quit.error.stop", { count: failed.length, error: describe(failed[0].reason) }));
      }
    }
    try {
      await deps.exit();
    } catch (cause) {
      phase = "idle";
      deps.notify(t("quit.error.exit", { error: describe(cause) }));
    }
  }

  return {
    /** Cmd+Q or the menu's Quit; ignored while a dialog is open or a quit is under way. */
    async requested() {
      if (phase !== "idle") return;
      phase = "asking";
      const preferences = await deps.preferences.get().catch(() => DEFAULT_PREFERENCES);
      agents = await deps.agents().catch((cause) => {
        deps.notify(t("quit.error.agents", { error: describe(cause) }));
        return [];
      });
      if (preferences.confirmQuit) return deps.show({ agents });
      if (!deps.installingGit?.()) return finish(preferences.stopAgents);
      // Not asked about the agents: what was chosen for them stays unless it is changed here.
      deps.show({ agents, stopAgents: preferences.stopAgents });
    },

    /** Quit: "Don't ask again" saves this choice first; a failed save is reported and the quit goes on. */
    async confirm(choice: QuitChoice) {
      if (phase !== "asking") return;
      deps.show(null);
      if (choice.dontAsk) {
        await deps.preferences
          .update({ confirmQuit: false, stopAgents: choice.stopAgents })
          .catch((cause) => deps.notify(t("quit.error.save", { error: describe(cause) })));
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

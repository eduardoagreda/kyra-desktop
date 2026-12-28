// The session service outlives the app, so it can be of another version than the one this build
// carries. Said once per app start; restarting it closes every terminal, so it is asked first.

import { t } from "../../i18n/language.svelte";
import type { ToastOptions } from "../toasts/toasts";

/** `running` is 0 for a service too old to know its version. */
export function serviceNotice(v: { running: number; expected: number }): "none" | "differs" {
  return v.running === v.expected ? "none" : "differs";
}

export type ServiceMismatchDeps = {
  version: () => Promise<{ running: number; expected: number }>;
  restart: () => Promise<void>;
  toast: (message: string, options?: ToastOptions) => number;
  dismiss: (id: number) => void;
  /** Shows the action of the notice as running. */
  busy: (id: number, on: boolean) => void;
  /** Whether the question before a restart is on screen. */
  asking: (open: boolean) => void;
};

export function createServiceMismatch(deps: ServiceMismatchDeps) {
  let checked = false;
  let asked = false;
  let restarting = false;
  let notice: number | null = null;
  /** Counts service restarts: an answer asked for before one is about a service that is gone. */
  let generation = 0;

  function ask(open: boolean) {
    if (asked === open) return;
    asked = open;
    deps.asking(open);
  }

  /** How the running service compares; null when it cannot be read. */
  async function read(): Promise<ReturnType<typeof serviceNotice> | null> {
    try {
      return serviceNotice(await deps.version());
    } catch (cause) {
      console.error("service_version failed", cause);
      return null;
    }
  }

  /** The service was replaced: the notice and its question go if the new one is this build's. */
  async function recheck() {
    const asOf = ++generation;
    if (notice === null) return;
    if ((await read()) !== "none" || asOf !== generation || notice === null) return;
    ask(false);
    deps.dismiss(notice);
    notice = null;
  }

  return {
    recheck,

    async check() {
      if (checked) return;
      checked = true;
      let asOf: number;
      let found: Awaited<ReturnType<typeof read>>;
      do {
        asOf = generation;
        found = await read();
      } while (asOf !== generation);
      if (found !== "differs") return;
      notice = deps.toast(t("service.differs"), {
        sticky: true,
        action: {
          label: t("service.restart"),
          run: () => {
            if (!restarting) ask(true);
          },
        },
      });
    },

    cancel: () => ask(false),

    /** The yes to the question; without one open it does nothing. */
    async confirm() {
      if (!asked || restarting) return;
      ask(false);
      restarting = true;
      const offered = notice;
      if (offered !== null) deps.busy(offered, true);
      try {
        await deps.restart();
        await recheck();
      } catch (cause) {
        deps.toast(t("workspace.error.serviceRestart", { error: cause instanceof Error ? cause.message : String(cause) }));
      } finally {
        restarting = false;
        if (offered !== null) deps.busy(offered, false);
      }
    },
  };
}

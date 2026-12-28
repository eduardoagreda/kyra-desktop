// The session service outlives the app, so it can be of another version than the one this build
// carries. Said once per app start; restarting it closes every terminal, so it is asked first.

import { t } from "../../i18n/language.svelte";
import type { ToastOptions } from "../toasts/toasts";

/** `running` is 0 for a service too old to know its version. */
export function serviceNotice(v: { running: number; expected: number }): "none" | "differs" {
  return v.running === v.expected ? "none" : "differs";
}

/** The waits before reading the version again when it could not be read. */
const RETRY_MS = [1000, 5000, 30_000];

export type ServiceMismatchDeps = {
  version: () => Promise<{ running: number; expected: number }>;
  restart: () => Promise<void>;
  toast: (message: string, options?: ToastOptions) => number;
  dismiss: (id: number) => void;
  /** Shows the action of the notice as running. */
  busy: (id: number, on: boolean) => void;
  /** Whether the question before a restart is on screen. */
  asking: (open: boolean) => void;
  /** Whether another dialog is on screen: the question does not open over it. */
  blocked: () => boolean;
};

export function createServiceMismatch(deps: ServiceMismatchDeps) {
  let started = false;
  /** A version was read: there is nothing left to find out at start. */
  let checked = false;
  let reading = false;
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

  /** Reads the version until one read is not overtaken by a restart, and says it if it differs. */
  async function firstRead() {
    if (checked || reading) return;
    reading = true;
    let asOf: number;
    let found: Awaited<ReturnType<typeof read>>;
    do {
      asOf = generation;
      found = await read();
    } while (asOf !== generation);
    reading = false;
    if (found === null) return;
    checked = true;
    if (found !== "differs") return;
    notice = deps.toast(t("service.differs"), {
      sticky: true,
      action: {
        label: t("service.restart"),
        run: () => {
          if (!restarting && !deps.blocked()) ask(true);
        },
      },
    });
  }

  /** The service was replaced: the notice and its question go if the new one is this build's.
   * If no version was read yet, this is another try. */
  async function recheck() {
    const asOf = ++generation;
    if (started && !checked) return firstRead();
    if (notice === null) return;
    if ((await read()) !== "none" || asOf !== generation || notice === null) return;
    ask(false);
    deps.dismiss(notice);
    notice = null;
  }

  return {
    recheck,

    async check() {
      if (started) return;
      started = true;
      await firstRead();
      for (const ms of RETRY_MS) {
        if (checked) return;
        await new Promise((resolve) => setTimeout(resolve, ms));
        await firstRead();
      }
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

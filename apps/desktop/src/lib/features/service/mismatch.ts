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
  /** Whether the question before a restart is on screen. */
  asking: (open: boolean) => void;
};

export function createServiceMismatch(deps: ServiceMismatchDeps) {
  let checked = false;
  let asked = false;
  let restarting = false;
  let notice: number | null = null;

  function ask(open: boolean) {
    if (asked === open) return;
    asked = open;
    deps.asking(open);
  }

  return {
    async check() {
      if (checked) return;
      checked = true;
      try {
        if (serviceNotice(await deps.version()) === "none") return;
      } catch (cause) {
        console.error("service_version failed", cause);
        return;
      }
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
      try {
        await deps.restart();
        if (notice !== null) deps.dismiss(notice);
      } catch (cause) {
        deps.toast(t("workspace.error.serviceRestart", { error: cause instanceof Error ? cause.message : String(cause) }));
      } finally {
        restarting = false;
      }
    },
  };
}

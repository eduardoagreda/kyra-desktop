// Reattach scheduling with injected effects, so "never after dispose" is testable without a DOM.

import { MAX_REATTACH_ATTEMPTS, backoffMs } from "./stream";

export type ReattachNote =
  | { kind: "reconnecting"; reason: string }
  | { kind: "gone" }
  | { kind: "gave-up"; reason: string }
  | { kind: "list-failed"; error: unknown };

export type ReattachDeps = {
  sessionExists: () => Promise<boolean>;
  attach: () => void;
  setTimer: (fn: () => void, ms: number) => unknown;
  clearTimer: (handle: unknown) => void;
  notify: (note: ReattachNote) => void;
};

export function createReattacher(deps: ReattachDeps) {
  let failures = 0;
  let disposed = false;
  let timer: unknown;

  async function schedule(reason: string): Promise<void> {
    if (disposed) return;
    if (failures >= MAX_REATTACH_ATTEMPTS) return deps.notify({ kind: "gave-up", reason });
    let exists = true;
    try {
      exists = await deps.sessionExists();
    } catch (error) {
      if (disposed) return;
      deps.notify({ kind: "list-failed", error });
    }
    // The await may outlive the view: nothing below may touch the backend once disposed.
    if (disposed) return;
    if (!exists) return deps.notify({ kind: "gone" });
    deps.notify({ kind: "reconnecting", reason });
    timer = deps.setTimer(() => {
      if (!disposed) deps.attach();
    }, backoffMs(failures++));
  }

  return {
    schedule,
    attached: () => {
      failures = 0;
    },
    dispose: () => {
      disposed = true;
      if (timer !== undefined) deps.clearTimer(timer);
    },
  };
}

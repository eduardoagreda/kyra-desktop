// The toast queue: push, dismiss, expire after TOAST_MS (paused while hovered), at most MAX_TOASTS.
// Timers are injected, so the behaviour is testable with fake timers and no DOM.

export const TOAST_MS = 6000;
export const MAX_TOASTS = 3;

export type Toast = { id: number; message: string };

export type ToastsDeps = {
  setTimer: (fn: () => void, ms: number) => unknown;
  clearTimer: (handle: unknown) => void;
  onChange: (toasts: Toast[]) => void;
};

export function createToasts(deps: ToastsDeps) {
  let toasts: Toast[] = [];
  const timers = new Map<number, unknown>();
  let nextId = 1;

  function stopTimer(id: number) {
    if (timers.has(id)) deps.clearTimer(timers.get(id));
    timers.delete(id);
  }

  function startTimer(id: number) {
    stopTimer(id);
    timers.set(id, deps.setTimer(() => dismiss(id), TOAST_MS));
  }

  function dismiss(id: number) {
    if (!toasts.some((t) => t.id === id)) return;
    stopTimer(id);
    toasts = toasts.filter((t) => t.id !== id);
    deps.onChange(toasts);
  }

  return {
    list: () => toasts,

    /** Shows `message`; the oldest toast leaves when this one would make more than MAX_TOASTS. */
    push(message: string): number {
      const toast = { id: nextId++, message };
      const kept = [...toasts, toast];
      for (const dropped of kept.slice(0, Math.max(0, kept.length - MAX_TOASTS))) stopTimer(dropped.id);
      toasts = kept.slice(-MAX_TOASTS);
      startTimer(toast.id);
      deps.onChange(toasts);
      return toast.id;
    },

    dismiss,

    /** While hovered a toast stays; leaving restarts its full TOAST_MS. */
    hover(id: number, on: boolean) {
      if (!toasts.some((t) => t.id === id)) return;
      if (on) stopTimer(id);
      else startTimer(id);
    },
  };
}

export type Toasts = ReturnType<typeof createToasts>;

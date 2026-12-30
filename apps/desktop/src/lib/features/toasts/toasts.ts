// The toast queue: push, dismiss, expire after TOAST_MS (paused while hovered), at most MAX_TOASTS.
// Timers are injected, so the behaviour is testable with fake timers and no DOM.

export const TOAST_MS = 6000;
export const MAX_TOASTS = 3;

export type ToastAction = { label: string; run: () => void; disabled?: boolean };
export type Toast = { id: number; message: string; action?: ToastAction; good?: boolean };
/** `good`: news that something went well, not a problem. */
export type ToastOptions = { sticky?: boolean; action?: ToastAction; good?: boolean };

export type ToastsDeps = {
  setTimer: (fn: () => void, ms: number) => unknown;
  clearTimer: (handle: unknown) => void;
  onChange: (toasts: Toast[]) => void;
};

export function createToasts(deps: ToastsDeps) {
  let toasts: Toast[] = [];
  const timers = new Map<number, unknown>();
  // Toasts that never expire on their own; only `dismiss` removes them.
  const sticky = new Set<number>();
  let nextId = 1;

  function stopTimer(id: number) {
    if (timers.has(id)) deps.clearTimer(timers.get(id));
    timers.delete(id);
  }

  function startTimer(id: number) {
    stopTimer(id);
    if (sticky.has(id)) return;
    timers.set(id, deps.setTimer(() => dismiss(id), TOAST_MS));
  }

  function dismiss(id: number) {
    if (!toasts.some((t) => t.id === id)) return;
    stopTimer(id);
    sticky.delete(id);
    toasts = toasts.filter((t) => t.id !== id);
    deps.onChange(toasts);
  }

  return {
    list: () => toasts,

    /** Shows `message`. When this one would make more than MAX_TOASTS, the oldest without an action
     * leaves, a sticky one only if there is no other; if all have an action, the oldest does, so the new message is always shown.
     * A `sticky` one does not expire: it stays until dismissed. */
    push(message: string, options?: ToastOptions): number {
      const toast: Toast = { id: nextId++, message };
      if (options?.action) toast.action = options.action;
      if (options?.good) toast.good = true;
      if (options?.sticky) sticky.add(toast.id);
      if (toasts.length >= MAX_TOASTS) {
        const plain = toasts.filter((t) => !t.action);
        const dropped = plain.find((t) => !sticky.has(t.id)) ?? plain[0] ?? toasts[0];
        stopTimer(dropped.id);
        sticky.delete(dropped.id);
        toasts = toasts.filter((t) => t !== dropped);
      }
      toasts = [...toasts, toast];
      startTimer(toast.id);
      deps.onChange(toasts);
      return toast.id;
    },

    dismiss,

    /** Shows the action of a toast as running (not clickable), or free again. */
    busy(id: number, on: boolean) {
      if (!toasts.some((t) => t.id === id && t.action)) return;
      toasts = toasts.map((t) => (t.id === id && t.action ? { ...t, action: { ...t.action, disabled: on } } : t));
      deps.onChange(toasts);
    },

    /** While hovered a toast stays; leaving restarts its full TOAST_MS. */
    hover(id: number, on: boolean) {
      if (!toasts.some((t) => t.id === id)) return;
      if (on) stopTimer(id);
      else startTimer(id);
    },
  };
}

export type Toasts = ReturnType<typeof createToasts>;

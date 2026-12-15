// The folder field's dropdown: debounced queries, stale answers dropped, keyboard selection.
// Timers and the backend are injected, so it is testable with fake timers and no DOM.

export const DEBOUNCE_MS = 120;

/** `active` is the highlighted index, -1 for none; `open` means focused with something to show. */
export type SuggestView = { items: string[]; active: number; open: boolean };

/** What the field does with a key: take `text`, submit the form, swallow the key, or let it through. */
export type KeyOutcome = { kind: "accept"; text: string } | { kind: "create" } | { kind: "handled" } | { kind: "pass" };

export type SuggestDeps = {
  fetch: (input: string) => Promise<string[]>;
  setTimer: (fn: () => void, ms: number) => unknown;
  clearTimer: (handle: unknown) => void;
  onChange: (view: SuggestView) => void;
};

export function createSuggest(deps: SuggestDeps) {
  let items: string[] = [];
  let active = -1;
  let focused = false;
  let latest = 0;
  let timer: unknown = undefined;

  const view = (): SuggestView => ({ items, active, open: focused && items.length > 0 });
  const emit = () => deps.onChange(view());

  function cancelTimer() {
    if (timer !== undefined) deps.clearTimer(timer);
    timer = undefined;
  }

  /** Only the answer to the newest request is shown; anything older is dropped. */
  function query(input: string) {
    const request = ++latest;
    const show = (list: string[]) => {
      if (request !== latest) return;
      items = list;
      active = -1;
      emit();
    };
    deps.fetch(input).then(show, () => show([]));
  }

  function schedule(input: string) {
    cancelTimer();
    timer = deps.setTimer(() => {
      timer = undefined;
      query(input);
    }, DEBOUNCE_MS);
  }

  /** Empties the list and invalidates any request still in flight. */
  function close() {
    cancelTimer();
    latest++;
    items = [];
    active = -1;
    emit();
  }

  function accept(index: number): { kind: "accept"; text: string } {
    const text = items[index];
    close();
    query(text);
    return { kind: "accept", text };
  }

  /** Moves the highlight one step, wrapping around the ends. */
  function move(step: 1 | -1): KeyOutcome {
    if (step === 1) active = active + 1 >= items.length ? 0 : active + 1;
    else active = active <= 0 ? items.length - 1 : active - 1;
    emit();
    return { kind: "handled" };
  }

  return {
    view,

    /** Only marks the field focused: queries come from typing and accepting, never from focus. */
    focus() {
      focused = true;
    },

    blur() {
      focused = false;
      close();
    },

    /** Drops the shown list at once, so no key can accept a suggestion made for older text. */
    input(input: string) {
      items = [];
      active = -1;
      schedule(input);
      emit();
    },

    /** Mouse choice of the suggestion at `index`. */
    pick: (index: number) => accept(index),

    /** `current` is the field's text: ↓ on a closed list asks again for it, as typed or as set. */
    key(key: string, current = ""): KeyOutcome {
      const open = view().open;
      if (!open) {
        if (key === "Enter") return { kind: "create" };
        if (key !== "ArrowDown" || !focused) return { kind: "pass" };
        query(current);
        return { kind: "handled" };
      }
      switch (key) {
        case "ArrowDown":
          return move(1);
        case "ArrowUp":
          return move(-1);
        case "Enter":
          if (active >= 0) return accept(active);
          close();
          return { kind: "create" };
        case "Tab":
          if (active >= 0) return accept(active);
          if (items.length === 1) return accept(0);
          // Several and none chosen: keep the list and the focus where they are.
          return { kind: "handled" };
        case "Escape":
          close();
          return { kind: "handled" };
        default:
          return { kind: "pass" };
      }
    },
  };
}

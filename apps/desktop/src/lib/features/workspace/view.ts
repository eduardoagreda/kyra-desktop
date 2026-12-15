// What the single pane shows: one session id or nothing. Pure, so it is testable without Svelte or Tauri.

export type ViewState = { shown: string | null };

export type ViewEvent =
  | { kind: "restored"; runningIds: string[] }
  | { kind: "show"; sessionId: string }
  | { kind: "close" }
  | { kind: "forgotten"; sessionId: string };

export const initialView: ViewState = { shown: null };

/** Sessions whose Terminal is mounted (and so attached): only the shown one. */
export const mountedSessions = (state: ViewState): string[] => (state.shown === null ? [] : [state.shown]);

export function viewReducer(state: ViewState, ev: ViewEvent): ViewState {
  switch (ev.kind) {
    case "restored":
      // The daemon lists oldest first: the newest running lane is shown.
      return { shown: ev.runningIds.at(-1) ?? null };
    case "show":
      return state.shown === ev.sessionId ? state : { shown: ev.sessionId };
    case "close":
      return state.shown === null ? state : { shown: null };
    case "forgotten":
      return state.shown === ev.sessionId ? { shown: null } : state;
  }
}

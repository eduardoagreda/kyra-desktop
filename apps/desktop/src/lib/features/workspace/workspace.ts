// The workspace's behaviour: lanes, what the pane shows and the last error. Tauri is injected, so
// every action is testable; the Svelte component only renders `state()` and forwards clicks.

import type { SessionInfo, SpawnSpec } from "../../platform/protocol";
import { initialLanes, lanesReducer, type LaneEvent, type LanesState } from "../lanes/lanes";
import { initialView, viewReducer, type ViewEvent, type ViewState } from "./view";

export type WorkspaceBackend = {
  restore: () => Promise<SessionInfo[]>;
  list: () => Promise<SessionInfo[]>;
  create: (spec: SpawnSpec) => Promise<SessionInfo>;
  forget: (id: string) => Promise<void>;
};

export type WorkspaceState = { lanes: LanesState; view: ViewState; error: string | null };

const describe = (cause: unknown) => (cause instanceof Error ? cause.message : String(cause));

export function createWorkspace(backend: WorkspaceBackend, onChange: (state: WorkspaceState) => void) {
  let state: WorkspaceState = { lanes: initialLanes, view: initialView, error: null };

  function set(next: WorkspaceState) {
    if (next.lanes === state.lanes && next.view === state.view && next.error === state.error) return;
    state = next;
    onChange(state);
  }
  const lanes = (ev: LaneEvent) => set({ ...state, lanes: lanesReducer(state.lanes, ev) });
  const view = (ev: ViewEvent) => set({ ...state, view: viewReducer(state.view, ev) });
  const fail = (what: string) => (cause: unknown) => set({ ...state, error: `${what}: ${describe(cause)}` });

  return {
    state: () => state,

    /** Every lane comes back; only the newest running one is shown, so only it mounts a Terminal. */
    async restore() {
      try {
        const sessions = await backend.restore();
        lanes({ kind: "listed", sessions });
        const running = sessions.filter((info) => info.status === "Running").map((info) => info.id);
        view({ kind: "restored", runningIds: running });
      } catch (cause) {
        fail("restoring sessions")(cause);
      }
    },

    async refresh() {
      try {
        lanes({ kind: "listed", sessions: await backend.list() });
      } catch (cause) {
        fail("listing sessions")(cause);
      }
    },

    async newTerminal(shell: string, cwd: string) {
      try {
        const info = await backend.create({
          command: [shell, "-l"],
          cwd,
          env: { TERM: "xterm-256color", COLORTERM: "truecolor" },
          cols: 80,
          rows: 24,
        });
        lanes({ kind: "created", info });
        set({ ...state, view: viewReducer(state.view, { kind: "show", sessionId: info.id }), error: null });
      } catch (cause) {
        fail("creating the terminal")(cause);
      }
    },

    select: (sessionId: string) => view({ kind: "show", sessionId }),

    /** Cmd+W: unmounting the Terminal detaches it; the session keeps running and its lane stays. */
    closeView: () => view({ kind: "close" }),

    /** The × of an exited lane: the daemon forgets it first, so a refusal leaves the lane and the view alone. */
    async forget(sessionId: string) {
      try {
        await backend.forget(sessionId);
        set({
          lanes: lanesReducer(state.lanes, { kind: "forgotten", id: sessionId }),
          view: viewReducer(state.view, { kind: "forgotten", sessionId }),
          error: null,
        });
      } catch (cause) {
        fail("removing the session")(cause);
      }
    },

    exited: (id: string, code: number | null) => lanes({ kind: "exited", id, code }),
  };
}

export type Workspace = ReturnType<typeof createWorkspace>;

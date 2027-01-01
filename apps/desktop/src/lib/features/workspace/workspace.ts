// The workspace's behaviour: lanes and what the pane shows; failures go to `notify` (the toasts). Tauri is
// injected, so every action is testable; the Svelte component only renders `state()` and forwards clicks.

import { CommandRefused } from "../../platform/errors";
import { t } from "../../i18n/language.svelte";
import { shortcutName } from "../../platform/shortcuts";
import type { AgentInfo, Defaults, SessionInfo, SpawnSpec } from "../../platform/protocol";
import type { Reopened } from "../../platform/tauri";
import { initialLanes, lanesReducer, type LaneEvent, type LanesState } from "../lanes/lanes";
import { initialView, viewReducer, type ViewEvent, type ViewState } from "./view";
import { system } from "../../platform/theme";

export type WorkspaceBackend = {
  restore: () => Promise<SessionInfo[]>;
  list: () => Promise<SessionInfo[]>;
  create: (spec: SpawnSpec) => Promise<SessionInfo>;
  forget: (id: string) => Promise<void>;
  kill: (id: string) => Promise<void>;
  /** Sessions a stopped session service had running, kept by the app until dismissed; read, never attached. */
  lost: () => Promise<SessionInfo[]>;
  /** Removes a lost session for good. */
  dismiss: (id: string) => Promise<void>;
  /** The user saw the status numbered `change` of what runs in a session. */
  seen: (id: string, change: number) => Promise<void>;
  /** Agents in front of running sessions, as the daemon detects them. */
  agents: () => Promise<AgentInfo[]>;
  defaults: () => Promise<Defaults>;
};

/** What a lane's × did: closed it, or needs a confirmation first (`agent` is null when it could not be told). */
export type CloseOutcome = { kind: "closed" } | { kind: "confirm"; agent: string | null };

export type WorkspaceState = { lanes: LanesState; view: ViewState };

/** Registers the Cmd+W handler; resolves to the function that unregisters it. */
export type CloseListener = (handler: () => void) => Promise<() => void>;

type ErrorKey = `workspace.error.${"lost" | "remove" | "close" | "create" | "restore" | "list" | "defaults" | "cmdW"}`;
const describe = (cause: unknown) => (cause instanceof Error ? cause.message : String(cause));

export function createWorkspace(
  backend: WorkspaceBackend,
  onChange: (state: WorkspaceState) => void,
  notify: (message: string, options?: { sticky?: boolean }) => void,
) {
  let state: WorkspaceState = { lanes: initialLanes, view: initialView };
  let pollFailed = false;
  // Listings are numbered when issued; one that resolves after a newer one was applied is dropped.
  let issued = 0;
  let applied = 0;
  // Lanes killed from their ×: forgotten as soon as a listing or an exit shows them ended.
  const closing = new Set<string>();
  /** The user is looking at Kyra: what ends on the lane on screen is seen as it ends. */
  let attending = false;

  /** `next` with the end of the shown lane's work seen, and the daemon told of it. */
  function withSeen(next: WorkspaceState): WorkspaceState {
    const agent = next.lanes.lanes.find((l) => l.id === next.view.shown)?.agent;
    const id = next.view.shown;
    if (!attending || id === null || agent?.state !== "done" || agent.seen) return next;
    const change = agent.change;
    // If the daemon is not told, this window still knows; only a reopened Kyra would show it as unseen again.
    backend.seen(id, change).catch((error) => console.error("session_seen failed", error));
    return { ...next, lanes: lanesReducer(next.lanes, { kind: "seen", id, change }) };
  }

  function set(next: WorkspaceState) {
    if (next.lanes === state.lanes && next.view === state.view) return;
    state = withSeen(next);
    onChange(state);
    for (const lane of state.lanes.lanes) {
      if (lane.status === "exited" && closing.delete(lane.id)) void forget(lane.id);
    }
  }
  const lanes = (ev: LaneEvent) => set({ ...state, lanes: lanesReducer(state.lanes, ev) });
  /** Issues a listing and applies it only if no newer one was applied meanwhile. */
  async function listed(fetch: () => Promise<SessionInfo[]>): Promise<SessionInfo[]> {
    const seq = ++issued;
    const sessions = await fetch();
    if (seq > applied) {
      applied = seq;
      lanes({ kind: "listed", sessions });
    }
    return sessions;
  }
  const view = (ev: ViewEvent) => set({ ...state, view: viewReducer(state.view, ev) });
  // A refusal is already worded for the user; anything else says what was being done.
  const fail = (key: ErrorKey) => (cause: unknown) =>
    // `key` is for the one that names a shortcut.
    notify(cause instanceof CommandRefused ? cause.message : t(key, { key: shortcutName("W"), error: describe(cause) }));

  /** The lost ones the app keeps come back as lanes that only show what was; said once if they cannot be read. */
  async function bringBackLost() {
    try {
      lanes({ kind: "lostListed", sessions: await backend.lost() });
    } catch (cause) {
      fail("workspace.error.lost")(cause);
    }
  }

  /** The daemon forgets it first, so a refusal leaves the lane and the view alone. A lost lane has nothing in
   * the daemon: it is dismissed in the app's own list. */
  async function forget(sessionId: string) {
    const lost = state.lanes.lanes.find((l) => l.id === sessionId)?.status === "lost";
    try {
      await (lost ? backend.dismiss(sessionId) : backend.forget(sessionId));
      set({
        lanes: lanesReducer(state.lanes, { kind: "forgotten", id: sessionId }),
        view: viewReducer(state.view, { kind: "forgotten", sessionId }),
      });
    } catch (cause) {
      fail("workspace.error.remove")(cause);
    }
  }

  /** A refused kill of a shell that already ended still closes its lane, silently. */
  async function kill(sessionId: string) {
    closing.add(sessionId);
    try {
      await backend.kill(sessionId);
    } catch (cause) {
      let ended = false;
      try {
        const sessions = await listed(backend.list);
        ended = sessions.find((info) => info.id === sessionId)?.status !== "Running";
      } catch {
        // Unknown: report the refused kill below.
      }
      // The listing already ended the lane, and `set` forgets it while it is closing.
      if (ended) return;
      closing.delete(sessionId);
      fail("workspace.error.close")(cause);
    }
  }

  async function newTerminal(shell: string, cwd: string) {
    try {
      const info = await backend.create({
        // The shells of Windows are not asked to be login ones: `powershell.exe -l` would run `-l` and end. There the
        // app starts the shell chosen in Settings for a shell asked for by its name alone.
        command: system() === "windows" ? [shell] : [shell, "-l"],
        cwd,
        env: { TERM: "xterm-256color", COLORTERM: "truecolor" },
        cols: 80,
        rows: 24,
      });
      lanes({ kind: "created", info });
      view({ kind: "show", sessionId: info.id });
    } catch (cause) {
      fail("workspace.error.create")(cause);
    }
  }

  return {
    state: () => state,

    /** Every lane comes back; only the newest running one is shown, so only it mounts a Terminal. */
    async restore() {
      try {
        const sessions = await listed(backend.restore);
        const running = sessions.filter((info) => info.status === "Running").map((info) => info.id);
        view({ kind: "restored", runningIds: running });
      } catch (cause) {
        fail("workspace.error.restore")(cause);
        return;
      }
      await bringBackLost();
    },

    async refresh() {
      try {
        await listed(backend.list);
      } catch (cause) {
        fail("workspace.error.list")(cause);
      }
    },

    /** The periodic `refresh`: a failure is reported once, then again only after a listing succeeded. */
    async poll() {
      try {
        await listed(backend.list);
        pollFailed = false;
      } catch (cause) {
        if (!pollFailed) fail("workspace.error.list")(cause);
        pollFailed = true;
      }
    },

    newTerminal,

    /** Cmd+T: a new terminal in the folder the shown one is in now (else where it started), or in
     * `fallback` when none is shown. A failed listing keeps the last one's folder. */
    async newTerminalHere(shell: string, fallback: string) {
      try {
        await listed(backend.list);
      } catch {
        // The last listing's folder still serves.
      }
      const lane = state.lanes.lanes.find((l) => l.id === state.view.shown);
      await newTerminal(shell, lane ? (lane.liveCwd ?? lane.cwd) : fallback);
    },

    /** Whether the user is looking at Kyra's window. */
    attend(on: boolean) {
      attending = on;
      set(withSeen(state));
    },

    select: (sessionId: string) => view({ kind: "show", sessionId }),

    forget,

    /** A lane's ×: an exited or lost lane is forgotten, a running shell is killed and forgotten once it ends,
     * and one with an agent in front (or whose agents cannot be read) asks first. */
    async close(sessionId: string): Promise<CloseOutcome> {
      const lane = state.lanes.lanes.find((l) => l.id === sessionId);
      if (!lane || lane.status !== "running") {
        await forget(sessionId);
        return { kind: "closed" };
      }
      // Already being closed: a repeated Cmd+W or × must not kill again.
      if (closing.has(sessionId)) return { kind: "closed" };
      let agents: AgentInfo[];
      try {
        agents = await backend.agents();
      } catch {
        return { kind: "confirm", agent: null };
      }
      const agent = agents.find((a) => a.session_id === sessionId);
      if (agent) return { kind: "confirm", agent: agent.name };
      await kill(sessionId);
      return { kind: "closed" };
    },

    /** The session service was restarted: running lanes the new one does not list are lost, said once. */
    async daemonRestarted() {
      // Only lanes from before the restart: one opened while listing lives on the new service.
      const before = state.lanes.lanes.filter((l) => l.status === "running").map((l) => l.id);
      let sessions: SessionInfo[];
      try {
        sessions = await listed(backend.list);
      } catch (cause) {
        fail("workspace.error.list")(cause);
        return;
      }
      const live = new Set(sessions.map((info) => info.id));
      const running = new Set(state.lanes.lanes.filter((l) => l.status === "running").map((l) => l.id));
      const ids = before.filter((id) => running.has(id) && !live.has(id));
      // What this restart replaced in the service's previous list must reach the app's own before another one does.
      if (ids.length === 0) return bringBackLost();
      lanes({ kind: "lost", ids });
      await bringBackLost();
      notify(ids.length === 1 ? t("workspace.lostOne") : t("workspace.lostMany", { count: ids.length }), { sticky: true });
    },

    /** An update closed these lanes and opened them again: each new one takes the place of its old one. */
    reopened(pairs: Reopened[]) {
      for (const { was, now } of pairs) {
        lanes({ kind: "created", info: now });
        if (state.view.shown === was) view({ kind: "show", sessionId: now.id });
        set({ lanes: lanesReducer(state.lanes, { kind: "forgotten", id: was }), view: state.view });
      }
    },

    /** The confirmed close of a running lane. */
    confirmClose: (sessionId: string) => kill(sessionId),

    exited: (id: string, code: number | null) => lanes({ kind: "exited", id, code }),

    /** The login shell and home folder for "New terminal"; null (and a toast) when they cannot be read. */
    async defaults(): Promise<Defaults | null> {
      try {
        return await backend.defaults();
      } catch (cause) {
        fail("workspace.error.defaults")(cause);
        return null;
      }
    },

    /** Wires Cmd+W to `onClose` with the shown lane, as its × would; a failed registration is reported. */
    async listenForClose(listen: CloseListener, onClose: (sessionId: string) => void): Promise<() => void> {
      try {
        return await listen(() => {
          if (state.view.shown !== null) onClose(state.view.shown);
        });
      } catch (cause) {
        fail("workspace.error.cmdW")(cause);
        return () => {};
      }
    },
  };
}

export type Workspace = ReturnType<typeof createWorkspace>;

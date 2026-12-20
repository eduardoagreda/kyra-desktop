// Lane state: one lane per daemon session, a pure reducer so it is testable without Svelte or Tauri.

import type { AgentStatus, GitPlace, SessionInfo } from "../../platform/protocol";

export type Lane = {
  id: string;
  command: string[];
  cwd: string;
  /** RFC 3339, UTC, from the daemon. */
  createdAt: string;
  /** `lost`: its session died with a session service that was restarted; it only shows what was. */
  status: "running" | "exited" | "lost";
  exitCode: number | null;
  /** The folder the terminal is in now, from the latest listing; null until one says. */
  liveCwd: string | null;
  /** Plain name of the program in front of the shell, e.g. `claude`. */
  foreground: string | null;
  git: GitPlace | null;
  /** What that program says it is doing; null when it says nothing. */
  agent: AgentStatus | null;
  /** The name the program that asked for the lane gave it; null for lanes Kyra opened itself. */
  title: string | null;
};

export type LaneEvent =
  | { kind: "listed"; sessions: SessionInfo[] }
  | { kind: "created"; info: SessionInfo }
  | { kind: "exited"; id: string; code: number | null }
  | { kind: "lost"; ids: string[] }
  /** Sessions a stopped session service had running; each comes back once, as a lost lane. */
  | { kind: "lostListed"; sessions: SessionInfo[] }
  /** The user saw the status numbered `change`. */
  | { kind: "seen"; id: string; change: number }
  | { kind: "forgotten"; id: string };

function toLane(info: SessionInfo): Lane {
  const exited = info.status !== "Running";
  return {
    id: info.id,
    command: info.command,
    cwd: info.cwd,
    createdAt: info.created_at,
    status: exited ? "exited" : "running",
    exitCode: info.status === "Running" ? null : info.status.Exited.code,
    liveCwd: info.live_cwd ?? null,
    foreground: info.foreground ?? null,
    git: info.git ?? null,
    agent: info.agent ?? null,
    title: info.title ?? null,
  };
}

/** An exited session is listed without a place: it keeps where it last was, minus the program that ended. */
function withLastPlace(fresh: Lane, kept: Lane | undefined): Lane {
  if (!kept || fresh.status !== "exited" || fresh.liveCwd !== null) return fresh;
  return { ...fresh, liveCwd: kept.liveCwd, git: kept.git, foreground: null };
}

/** A listing asked for before the user saw a status must not bring it back as unseen. */
function withSeen(fresh: Lane, kept: Lane | undefined): Lane {
  if (!fresh.agent || !kept?.agent?.seen || kept.agent.change !== fresh.agent.change) return fresh;
  return { ...fresh, agent: { ...fresh.agent, seen: true } };
}

export type LanesState = {
  lanes: Lane[];
  /** Ids the daemon forgot; a list that was in flight when the × was clicked must not revive them. */
  forgotten: string[];
  /** A listing has come: until then, no lane being missing says anything. */
  listed: boolean;
};

export const initialLanes: LanesState = { lanes: [], forgotten: [], listed: false };

export function lanesReducer(state: LanesState, ev: LaneEvent): LanesState {
  if (ev.kind === "forgotten") {
    const forgotten = state.forgotten.includes(ev.id) ? state.forgotten : [...state.forgotten, ev.id];
    return { ...state, lanes: lanesOf(state.lanes, ev), forgotten };
  }
  if (ev.kind === "lostListed") {
    const sessions = ev.sessions.filter((info) => !state.forgotten.includes(info.id));
    return { ...state, lanes: lanesOf(state.lanes, { ...ev, sessions }) };
  }
  if (ev.kind === "listed") {
    const sessions = ev.sessions.filter((info) => !state.forgotten.includes(info.id));
    return { ...state, lanes: lanesOf(state.lanes, { ...ev, sessions }), listed: true };
  }
  return { ...state, lanes: lanesOf(state.lanes, ev) };
}

function lanesOf(state: Lane[], ev: LaneEvent): Lane[] {
  switch (ev.kind) {
    case "listed": {
      // Merge by id: a lane created or exited after the request began must not be undone by it.
      const known = new Map(state.map((lane) => [lane.id, lane]));
      const byId = new Map<string, Lane>();
      for (const info of ev.sessions) {
        if (byId.has(info.id)) continue;
        const fresh = toLane(info);
        const kept = known.get(info.id);
        byId.set(info.id, kept?.status === "exited" && fresh.status === "running" ? kept : withSeen(withLastPlace(fresh, kept), kept));
      }
      for (const lane of state) if (!byId.has(lane.id)) byId.set(lane.id, lane);
      return [...byId.values()];
    }
    case "created":
      return state.some((lane) => lane.id === ev.info.id) ? state : [...state, toLane(ev.info)];
    case "exited":
      return state.map((lane) =>
        lane.id === ev.id ? { ...lane, status: "exited", exitCode: ev.code } : lane,
      );
    case "seen":
      return state.map((lane) =>
        lane.id === ev.id && lane.agent?.change === ev.change ? { ...lane, agent: { ...lane.agent, seen: true } } : lane,
      );
    case "lost":
      return state.map((lane) => (ev.ids.includes(lane.id) ? { ...lane, status: "lost", foreground: null, agent: null } : lane));
    case "lostListed": {
      // A lane that is already there stays as it is, whatever it is: it was lost before, or it lives.
      const seen = new Set(state.map((lane) => lane.id));
      const added: Lane[] = [];
      for (const info of ev.sessions) {
        if (seen.has(info.id)) continue;
        seen.add(info.id);
        added.push({ ...toLane(info), status: "lost", exitCode: null, liveCwd: null, foreground: null, agent: null });
      }
      return added.length === 0 ? state : [...state, ...added];
    }
    case "forgotten":
      return state.filter((lane) => lane.id !== ev.id);
  }
}

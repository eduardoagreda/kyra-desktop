// Lane state: one lane per daemon session, a pure reducer so it is testable without Svelte or Tauri.

import type { SessionInfo } from "../../platform/protocol";

export type Lane = {
  id: string;
  command: string[];
  cwd: string;
  status: "running" | "exited";
  exitCode: number | null;
};

export type LaneEvent =
  | { kind: "listed"; sessions: SessionInfo[] }
  | { kind: "created"; info: SessionInfo }
  | { kind: "exited"; id: string; code: number | null };

function toLane(info: SessionInfo): Lane {
  const exited = info.status !== "Running";
  return {
    id: info.id,
    command: info.command,
    cwd: info.cwd,
    status: exited ? "exited" : "running",
    exitCode: info.status === "Running" ? null : info.status.Exited.code,
  };
}

export function lanesReducer(state: Lane[], ev: LaneEvent): Lane[] {
  switch (ev.kind) {
    case "listed": {
      const byId = new Map<string, Lane>();
      for (const info of ev.sessions) if (!byId.has(info.id)) byId.set(info.id, toLane(info));
      return [...byId.values()];
    }
    case "created":
      return state.some((lane) => lane.id === ev.info.id) ? state : [...state, toLane(ev.info)];
    case "exited":
      return state.map((lane) =>
        lane.id === ev.id ? { ...lane, status: "exited", exitCode: ev.code } : lane,
      );
  }
}

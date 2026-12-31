// Which lanes have an agent in front and what it is doing, for the steps before installing an update. Agents the shell
// runs in the background cannot be seen from here. Pure.

import type { SessionInfo } from "../../platform/protocol";

/** The programs that count as agents, as the session service names them (`AGENTS` in its `sessions/agent.rs`). */
export const AGENT_NAMES = ["claude", "codex"];

// The bytes meant to interrupt each agent's turn. NOT proven yet: a hand check for each agent must confirm them
// before the wiring ships. This table is the one place to change.
export const INTERRUPT: Record<string, Uint8Array> = { claude: Uint8Array.of(0x1b), codex: Uint8Array.of(0x1b) };

/** `unknown`: an agent that says nothing of itself, maybe waiting for an answer. `other`: not an agent, never written
 * to. */
export type LaneAgent = { id: string; lane: string; name: string; kind: "busy" | "free" | "unknown" | "other" };

function kindOf(session: SessionInfo, name: string): LaneAgent["kind"] {
  if (!AGENT_NAMES.includes(name)) return "other";
  const state = session.agent?.state;
  if (!state) return "unknown";
  return state === "working" || state === "blocked" ? "busy" : "free";
}

/** What a lane opened to run a command runs, when nothing else is in front: a shell that was given work is not one
 * that waits for the person. */
function ownCommand({ command }: SessionInfo): string | null {
  // Git Bash on Windows starts with a file of Kyra's.
  const args = command.slice(command[1] === "--rcfile" ? 3 : 1);
  const waits = args.every((arg) => ["-l", "-i", "--login"].includes(arg));
  return waits ? null : command[0].split("/").at(-1)!;
}

/** The running sessions with a program in front of their shell; `foreground` is empty while the shell is. */
export function laneAgents(sessions: SessionInfo[], laneName: (s: SessionInfo) => string): LaneAgent[] {
  return sessions.flatMap((session) => {
    const name = session.foreground || ownCommand(session);
    if (session.status !== "Running" || !name) return [];
    return [{ id: session.id, lane: laneName(session), name, kind: kindOf(session, name) }];
  });
}

export const anyBusy = (agents: LaneAgent[]) => agents.some((a) => a.kind === "busy");

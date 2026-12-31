import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { expect, test } from "vitest";
import type { AgentStatus, SessionInfo } from "../../platform/protocol";
import { AGENT_NAMES, anyBusy, INTERRUPT, laneAgents } from "./agents";

const session = (id: string, over: Partial<SessionInfo> = {}): SessionInfo => ({
  id,
  command: ["/bin/zsh"],
  cwd: "/tmp",
  created_at: "2026-01-01T00:00:00Z",
  status: "Running",
  foreground: "claude",
  ...over,
});

const status = (state: AgentStatus["state"]): AgentStatus => ({ state, change: 1, seen: false });
const list = (...sessions: SessionInfo[]) => laneAgents(sessions, (s) => `lane ${s.id}`);

test.each([
  ["working", "busy"],
  ["blocked", "busy"],
  ["idle", "free"],
  ["done", "free"],
  ["error", "free"],
] as const)("an agent that says %s is %s", (state, kind) => {
  expect(list(session("a", { agent: status(state) }))).toEqual([{ id: "a", lane: "lane a", name: "claude", kind }]);
});

test("an agent that says nothing of itself is unknown", () => {
  expect(list(session("a", { foreground: "codex", agent: null }), session("b"))).toEqual([
    { id: "a", lane: "lane a", name: "codex", kind: "unknown" },
    { id: "b", lane: "lane b", name: "claude", kind: "unknown" },
  ]);
});

test("another program in front is listed as other, whatever it says of itself", () => {
  expect(list(session("a", { foreground: "vim" }), session("b", { foreground: "make", agent: status("working") }))).toEqual([
    { id: "a", lane: "lane a", name: "vim", kind: "other" },
    { id: "b", lane: "lane b", name: "make", kind: "other" },
  ]);
});

test("an exited session is not listed", () => {
  expect(list(session("a", { status: { Exited: { code: 0 } }, agent: status("working") }))).toEqual([]);
});

test("a lane with its shell in front is not listed, even with a state left over", () => {
  // The service leaves `foreground` empty while the lane's own shell is in front.
  expect(list(session("a", { foreground: null }), session("b", { foreground: undefined, agent: status("done") }))).toEqual([]);
});

test("a shell that waits is not at work, however it was started, and one given a script is", () => {
  const idle = [["/bin/zsh", "-l"], ["bash.exe", "--rcfile", "C:\\Users\\José Pérez\\git-bash.bashrc", "-i"]];
  for (const command of idle) expect(list(session("a", { command, foreground: null }))).toEqual([]);
  const given = list(session("a", { command: ["/bin/bash", "--rcfile", "rc", "script.sh"], foreground: null }));
  expect(given.map((agent) => agent.name)).toEqual(["bash"]);
});

test("only a busy agent makes any busy", () => {
  expect(anyBusy(list(session("a", { agent: status("idle") }), session("b", { foreground: "vim" })))).toBe(false);
  expect(anyBusy(list(session("a", { agent: status("blocked") })))).toBe(true);
});

test("the agent names are the ones the session service recognizes", () => {
  const path = fileURLToPath(new URL("../../../../../../crates/kyra-sessiond/src/sessions/agent.rs", import.meta.url));
  const declared = /pub const AGENTS: \[&str; \d+\] = \[([^\]]*)\];/.exec(readFileSync(path, "utf8"))?.[1];
  expect([...(declared ?? "").matchAll(/"([^"]*)"/g)].map((m) => m[1])).toEqual(AGENT_NAMES);
});

test("an interruption is written only for recognized agents", () => {
  expect(INTERRUPT).toEqual({ claude: Uint8Array.of(0x1b), codex: Uint8Array.of(0x1b) });
});

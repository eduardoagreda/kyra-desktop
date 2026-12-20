import { expect, test } from "vitest";
import type { SessionInfo } from "../../platform/protocol";
import { initialLanes, lanesReducer } from "./lanes";

function info(id: string, status: SessionInfo["status"] = "Running"): SessionInfo {
  return { id, command: ["/bin/zsh", "-l"], cwd: "/tmp", created_at: "2026-12-14T00:00:00Z", status };
}

test("an exited session stays as a lane with its code", () => {
  let s = lanesReducer(initialLanes, { kind: "created", info: info("a") });
  s = lanesReducer(s, { kind: "exited", id: "a", code: 3 });
  expect(s.lanes).toHaveLength(1);
  expect(s.lanes[0]).toMatchObject({ status: "exited", exitCode: 3 });
});

test("listing after reopen restores every lane exactly once", () => {
  const s = lanesReducer(initialLanes, { kind: "listed", sessions: [info("a"), info("b"), info("a")] });
  expect(s.lanes.map((l) => l.id)).toEqual(["a", "b"]);
});

test("a listed lane carries command, folder, start time and its daemon status", () => {
  const s = lanesReducer(initialLanes, {
    kind: "listed",
    sessions: [info("a"), info("b", { Exited: { code: 7 } }), info("c", { Exited: { code: null } })],
  });
  expect(s.lanes[0]).toEqual({
    id: "a",
    command: ["/bin/zsh", "-l"],
    cwd: "/tmp",
    createdAt: "2026-12-14T00:00:00Z",
    status: "running",
    exitCode: null,
    liveCwd: null,
    foreground: null,
    git: null,
    agent: null,
    title: null,
  });
  expect(s.lanes[1]).toMatchObject({ status: "exited", exitCode: 7 });
  expect(s.lanes[2]).toMatchObject({ status: "exited", exitCode: null });
});

test("created twice keeps one lane; exited for an unknown id changes nothing", () => {
  let s = lanesReducer(initialLanes, { kind: "created", info: info("a") });
  s = lanesReducer(s, { kind: "created", info: info("a") });
  s = lanesReducer(s, { kind: "created", info: info("b") });
  expect(s.lanes.map((l) => l.id)).toEqual(["a", "b"]);
  expect(lanesReducer(s, { kind: "exited", id: "zzz", code: 1 })).toEqual(s);
});

test("exiting one lane leaves the others running", () => {
  const listed = lanesReducer(initialLanes, { kind: "listed", sessions: [info("a"), info("b"), info("c")] });
  const s = lanesReducer(listed, { kind: "exited", id: "b", code: 0 });
  expect(s.lanes.map((l) => l.status)).toEqual(["running", "exited", "running"]);
});

test("a lane created after the list request started survives the late listing", () => {
  const requested = lanesReducer(initialLanes, { kind: "listed", sessions: [info("a")] });
  const withNew = lanesReducer(requested, { kind: "created", info: info("n") });
  const s = lanesReducer(withNew, { kind: "listed", sessions: [info("a")] });
  expect(s.lanes.map((l) => l.id)).toEqual(["a", "n"]);
});

test("a late listing does not turn an exited lane back into running", () => {
  let s = lanesReducer(initialLanes, { kind: "listed", sessions: [info("a"), info("b")] });
  s = lanesReducer(s, { kind: "exited", id: "a", code: 2 });
  s = lanesReducer(s, { kind: "listed", sessions: [info("a"), info("b")] });
  expect(s.lanes[0]).toMatchObject({ id: "a", status: "exited", exitCode: 2 });
  expect(s.lanes[1]).toMatchObject({ id: "b", status: "running" });
});

test("a listing still refreshes the daemon's view of a lane it knows", () => {
  let s = lanesReducer(initialLanes, { kind: "listed", sessions: [info("a")] });
  s = lanesReducer(s, { kind: "listed", sessions: [info("a", { Exited: { code: 5 } })] });
  expect(s.lanes[0]).toMatchObject({ status: "exited", exitCode: 5 });
});

test("forgotten removes exactly that lane and keeps the others in order", () => {
  const s0 = lanesReducer(initialLanes, {
    kind: "listed",
    sessions: [info("a"), info("b", { Exited: { code: 0 } }), info("c")],
  });
  const s1 = lanesReducer(s0, { kind: "forgotten", id: "b" });
  expect(s1.lanes).toHaveLength(2);
  expect(s1.lanes.map((l) => l.id)).toEqual(["a", "c"]);
  expect(lanesReducer(s1, { kind: "forgotten", id: "nope" }).lanes).toHaveLength(2);
});

test("a forgotten lane never comes back from a later listing, stale or fresh", () => {
  let s = lanesReducer(initialLanes, {
    kind: "listed",
    sessions: [info("a"), info("b", { Exited: { code: 0 } })],
  });
  s = lanesReducer(s, { kind: "forgotten", id: "b" });
  expect(s.lanes.map((l) => l.id)).toEqual(["a"]);
  const stale = [info("a"), info("b", { Exited: { code: 0 } })];
  s = lanesReducer(s, { kind: "listed", sessions: stale });
  expect(s.lanes.map((l) => l.id)).toEqual(["a"]);
  s = lanesReducer(s, { kind: "listed", sessions: [info("a")] });
  expect(s.lanes).toHaveLength(1);
});

test("a later listing moves a lane to its new folder, program and branch", () => {
  const at = (live_cwd: string, branch: string, foreground?: string): SessionInfo => ({
    ...info("a"),
    live_cwd,
    foreground,
    git: { repo: "kyra", branch },
  });
  let s = lanesReducer(initialLanes, { kind: "listed", sessions: [at("/r/kyra", "main")] });
  s = lanesReducer(s, { kind: "listed", sessions: [at("/r/kyra/apps", "FEATURE-x", "claude")] });
  expect(s.lanes).toHaveLength(1);
  expect(s.lanes[0]).toMatchObject({
    liveCwd: "/r/kyra/apps",
    foreground: "claude",
    git: { repo: "kyra", branch: "FEATURE-x" },
  });
});

test("an exited lane keeps the last folder and branch it was in, without a foreground program", () => {
  const live: SessionInfo = {
    ...info("a"),
    live_cwd: "/r/kyra/apps",
    foreground: "claude",
    git: { repo: "kyra", branch: "FEATURE-x" },
  };
  let s = lanesReducer(initialLanes, { kind: "listed", sessions: [live, { ...info("b"), live_cwd: "/r/b" }] });
  s = lanesReducer(s, {
    kind: "listed",
    sessions: [info("a", { Exited: { code: 0 } }), info("b", { Exited: { code: 1 } })],
  });
  expect(s.lanes.filter((l) => l.status === "exited")).toHaveLength(2);
  expect(s.lanes[0]).toMatchObject({ liveCwd: "/r/kyra/apps", git: { branch: "FEATURE-x" }, foreground: null });
  expect(s.lanes[1]).toMatchObject({ liveCwd: "/r/b", git: null });
});

test("a running lane takes the new listing's place as is, even when it says nothing", () => {
  let s = lanesReducer(initialLanes, { kind: "listed", sessions: [{ ...info("a"), live_cwd: "/r/x" }] });
  s = lanesReducer(s, { kind: "listed", sessions: [info("a")] });
  expect(s.lanes[0].liveCwd).toBeNull();
});

test("no listing has come until one does, and forgetting a lane does not undo it", () => {
  expect(initialLanes.listed).toBe(false);
  let s = lanesReducer(initialLanes, { kind: "created", info: info("a") });
  expect(s.listed).toBe(false);
  s = lanesReducer(s, { kind: "listed", sessions: [info("a")] });
  s = lanesReducer(s, { kind: "forgotten", id: "a" });
  expect(s.listed).toBe(true);
});

test("lost sessions are added as lost lanes after the ones already there, once each", () => {
  let s = lanesReducer(initialLanes, { kind: "listed", sessions: [info("a"), info("b", { Exited: { code: 0 } })] });
  s = lanesReducer(s, { kind: "lostListed", sessions: [info("l1"), info("l1"), info("l2")] });
  expect(s.lanes.map((l) => [l.id, l.status])).toEqual([
    ["a", "running"],
    ["b", "exited"],
    ["l1", "lost"],
    ["l2", "lost"],
  ]);
  expect(s.lanes[2]).toMatchObject({ exitCode: null, foreground: null, liveCwd: null, cwd: "/tmp" });
});

test("a lost listing never changes a lane that is already there, nor revives a forgotten one", () => {
  let s = lanesReducer(initialLanes, { kind: "listed", sessions: [info("a")] });
  s = lanesReducer(s, { kind: "lost", ids: ["a"] });
  s = lanesReducer(s, { kind: "listed", sessions: [info("c")] });
  s = lanesReducer(s, { kind: "forgotten", id: "gone" });
  s = lanesReducer(s, { kind: "lostListed", sessions: [info("a"), info("c"), info("gone")] });
  expect(Object.fromEntries(s.lanes.map((l) => [l.id, l.status]))).toEqual({ a: "lost", c: "running" });
});

test("a status seen stays seen in a listing asked for before, until another status comes", () => {
  const done = (change: number) => ({ ...info("a"), foreground: "claude", agent: { state: "done" as const, change, seen: false } });
  let s = lanesReducer(initialLanes, { kind: "listed", sessions: [done(2)] });
  s = lanesReducer(s, { kind: "seen", id: "a", change: 1 });
  expect(s.lanes[0].agent?.seen).toBe(false);
  s = lanesReducer(s, { kind: "seen", id: "a", change: 2 });
  s = lanesReducer(s, { kind: "listed", sessions: [done(2)] });
  expect(s.lanes[0].agent?.seen).toBe(true);
  s = lanesReducer(s, { kind: "listed", sessions: [done(4)] });
  expect(s.lanes[0].agent?.seen).toBe(false);
  expect(lanesReducer(s, { kind: "lost", ids: ["a"] }).lanes[0].agent).toBeNull();
});

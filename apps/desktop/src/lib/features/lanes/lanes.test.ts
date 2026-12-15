import { expect, test } from "vitest";
import type { SessionInfo } from "../../platform/protocol";
import { canForget, lanesReducer } from "./lanes";

function info(id: string, status: SessionInfo["status"] = "Running"): SessionInfo {
  return { id, command: ["/bin/zsh", "-l"], cwd: "/tmp", created_at: "2026-12-14T00:00:00Z", status };
}

test("an exited session stays as a lane with its code", () => {
  let s = lanesReducer([], { kind: "created", info: info("a") });
  s = lanesReducer(s, { kind: "exited", id: "a", code: 3 });
  expect(s).toHaveLength(1);
  expect(s[0]).toMatchObject({ status: "exited", exitCode: 3 });
});

test("listing after reopen restores every lane exactly once", () => {
  const s = lanesReducer([], { kind: "listed", sessions: [info("a"), info("b"), info("a")] });
  expect(s.map((l) => l.id)).toEqual(["a", "b"]);
});

test("a listed lane carries command, folder, start time and its daemon status", () => {
  const s = lanesReducer([], {
    kind: "listed",
    sessions: [info("a"), info("b", { Exited: { code: 7 } }), info("c", { Exited: { code: null } })],
  });
  expect(s[0]).toEqual({
    id: "a",
    command: ["/bin/zsh", "-l"],
    cwd: "/tmp",
    createdAt: "2026-12-14T00:00:00Z",
    status: "running",
    exitCode: null,
  });
  expect(s[1]).toMatchObject({ status: "exited", exitCode: 7 });
  expect(s[2]).toMatchObject({ status: "exited", exitCode: null });
});

test("created twice keeps one lane; exited for an unknown id changes nothing", () => {
  let s = lanesReducer([], { kind: "created", info: info("a") });
  s = lanesReducer(s, { kind: "created", info: info("a") });
  s = lanesReducer(s, { kind: "created", info: info("b") });
  expect(s.map((l) => l.id)).toEqual(["a", "b"]);
  expect(lanesReducer(s, { kind: "exited", id: "zzz", code: 1 })).toEqual(s);
});

test("exiting one lane leaves the others running", () => {
  const listed = lanesReducer([], { kind: "listed", sessions: [info("a"), info("b"), info("c")] });
  const s = lanesReducer(listed, { kind: "exited", id: "b", code: 0 });
  expect(s.map((l) => l.status)).toEqual(["running", "exited", "running"]);
});

test("a lane created after the list request started survives the late listing", () => {
  const requested = lanesReducer([], { kind: "listed", sessions: [info("a")] });
  const withNew = lanesReducer(requested, { kind: "created", info: info("n") });
  const s = lanesReducer(withNew, { kind: "listed", sessions: [info("a")] });
  expect(s.map((l) => l.id)).toEqual(["a", "n"]);
});

test("a late listing does not turn an exited lane back into running", () => {
  let s = lanesReducer([], { kind: "listed", sessions: [info("a"), info("b")] });
  s = lanesReducer(s, { kind: "exited", id: "a", code: 2 });
  s = lanesReducer(s, { kind: "listed", sessions: [info("a"), info("b")] });
  expect(s[0]).toMatchObject({ id: "a", status: "exited", exitCode: 2 });
  expect(s[1]).toMatchObject({ id: "b", status: "running" });
});

test("a listing still refreshes the daemon's view of a lane it knows", () => {
  let s = lanesReducer([], { kind: "listed", sessions: [info("a")] });
  s = lanesReducer(s, { kind: "listed", sessions: [info("a", { Exited: { code: 5 } })] });
  expect(s[0]).toMatchObject({ status: "exited", exitCode: 5 });
});

test("forgotten removes exactly that lane and keeps the others in order", () => {
  const s0 = lanesReducer([], {
    kind: "listed",
    sessions: [info("a"), info("b", { Exited: { code: 0 } }), info("c")],
  });
  const s1 = lanesReducer(s0, { kind: "forgotten", id: "b" });
  expect(s1).toHaveLength(2);
  expect(s1.map((l) => l.id)).toEqual(["a", "c"]);
  expect(lanesReducer(s1, { kind: "forgotten", id: "nope" })).toHaveLength(2);
});

test("only an exited lane can be forgotten", () => {
  const s = lanesReducer([], {
    kind: "listed",
    sessions: [info("a"), info("b", { Exited: { code: 0 } }), info("c", { Exited: { code: null } })],
  });
  expect(s.filter(canForget).map((l) => l.id)).toEqual(["b", "c"]);
});

import { expect, test } from "vitest";
import type { SessionInfo } from "../../platform/protocol";
import { lanesReducer } from "./lanes";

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

test("a listed lane carries command, folder and its daemon status", () => {
  const s = lanesReducer([], {
    kind: "listed",
    sessions: [info("a"), info("b", { Exited: { code: 7 } }), info("c", { Exited: { code: null } })],
  });
  expect(s[0]).toEqual({ id: "a", command: ["/bin/zsh", "-l"], cwd: "/tmp", status: "running", exitCode: null });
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

import { describe, expect, it } from "vitest";
import { CommandFailed, CommandRefused } from "../../platform/errors";
import type { Defaults, SessionInfo, SpawnSpec } from "../../platform/protocol";
import { mountedSessions } from "./view";
import { createWorkspace, type WorkspaceBackend, type WorkspaceState } from "./workspace";

const info = (id: string, running = true): SessionInfo => ({
  id,
  command: ["/bin/zsh", "-l"],
  cwd: "/tmp",
  created_at: "2026-12-14T09:00:00Z",
  status: running ? "Running" : { Exited: { code: 0 } },
});

/** Records every backend call; `create` fails with `createError` when set, like the daemon's refusal. */
function fakeBackend(sessions: SessionInfo[], createError?: Error, defaultsError?: Error) {
  const calls: string[] = [];
  const backend: WorkspaceBackend = {
    restore: async () => (calls.push("restore"), sessions),
    list: async () => (calls.push("list"), sessions),
    create: async (spec: SpawnSpec) => {
      calls.push(`create ${spec.cwd}`);
      if (createError) throw createError;
      return info("new");
    },
    forget: async (id) => void calls.push(`forget ${id}`),
    defaults: async (): Promise<Defaults> => {
      if (defaultsError) throw defaultsError;
      return { shell: "/bin/zsh", home: "/Users/x" };
    },
  };
  return { backend, calls };
}

async function restored(sessions: SessionInfo[], createError?: Error, defaultsError?: Error) {
  const { backend, calls } = fakeBackend(sessions, createError, defaultsError);
  let last: WorkspaceState | null = null;
  const notices: string[] = [];
  const workspace = createWorkspace(backend, (state) => (last = state), (message) => notices.push(message));
  await workspace.restore();
  calls.length = 0;
  return { workspace, calls, notices, latest: () => last! };
}

const nine = ["a", "b", "c", "d", "e", "f", "g", "h"].map((id) => info(id)).concat(info("x", false));

describe("workspace", () => {
  it("with 9 lanes exactly one terminal is mounted: the newest running one", async () => {
    const { workspace } = await restored(nine);
    expect(workspace.state().lanes.lanes).toHaveLength(9);
    expect(mountedSessions(workspace.state().view)).toEqual(["h"]);
  });

  it("clicking a lane shows it in place of the shown one", async () => {
    const { workspace, calls } = await restored(nine);
    workspace.select("x");
    expect(mountedSessions(workspace.state().view)).toEqual(["x"]);
    expect(calls).toHaveLength(0);
  });

  it("closing the view of a running lane keeps the lane, its status and the session: no request at all", async () => {
    const { workspace, calls } = await restored(nine);
    const lanesBefore = workspace.state().lanes;
    workspace.closeView();
    expect(mountedSessions(workspace.state().view)).toHaveLength(0);
    expect(workspace.state().lanes).toBe(lanesBefore);
    expect(workspace.state().lanes.lanes.filter((l) => l.id === "h" && l.status === "running")).toHaveLength(1);
    expect(calls).toHaveLength(0);
  });

  it("closing the view of an exited lane keeps the lane too", async () => {
    const { workspace, calls } = await restored(nine);
    workspace.select("x");
    workspace.closeView();
    expect(mountedSessions(workspace.state().view)).toHaveLength(0);
    expect(workspace.state().lanes.lanes.filter((l) => l.id === "x" && l.status === "exited")).toHaveLength(1);
    expect(calls).toHaveLength(0);
  });

  it("closing with nothing shown changes nothing and notifies nobody", async () => {
    const { workspace, latest } = await restored([]);
    const before = latest();
    workspace.closeView();
    expect(latest()).toBe(before);
  });

  it("a new terminal is shown in place of the shown one", async () => {
    const { workspace, calls } = await restored(nine);
    await workspace.newTerminal("/bin/zsh", "/tmp");
    expect(calls).toEqual(["create /tmp"]);
    expect(mountedSessions(workspace.state().view)).toEqual(["new"]);
    expect(workspace.state().lanes.lanes).toHaveLength(10);
  });

  it("a refused folder adds no lane, keeps the view and shows only the daemon's message", async () => {
    const refusal = new CommandRefused("session_create", "bad_cwd", "Folder not found: /Users/x/aj");
    const { workspace, notices } = await restored(nine, refusal);
    await workspace.newTerminal("/bin/zsh", "/Users/x/aj");
    expect(workspace.state().lanes.lanes).toHaveLength(9);
    expect(mountedSessions(workspace.state().view)).toEqual(["h"]);
    expect(notices).toHaveLength(1);
    expect(notices[0]).toBe("Folder not found: /Users/x/aj");
  });

  it("a failure that is not a refusal keeps what was being done and the full cause", async () => {
    const failure = new CommandFailed("session_create", "reading the reply: socket closed");
    const { workspace, notices } = await restored(nine, failure);
    await workspace.newTerminal("/bin/zsh", "/tmp");
    expect(notices).toEqual(["creating the terminal: session_create: reading the reply: socket closed"]);
  });

  it("a failed Cmd+W registration is reported, so Cmd+W never dies in silence", async () => {
    const { workspace, notices } = await restored(nine);
    const stop = await workspace.listenForClose(async () => {
      throw new Error("event.listen not allowed");
    });
    expect(notices).toEqual(["listening for Cmd+W: event.listen not allowed"]);
    expect(() => stop()).not.toThrow();
  });

  it("a registered Cmd+W closes the shown view", async () => {
    const { workspace, notices } = await restored(nine);
    let fire: () => void = () => {};
    let stopped = 0;
    const stop = await workspace.listenForClose(async (handler) => {
      fire = handler;
      return () => void stopped++;
    });
    fire();
    expect(mountedSessions(workspace.state().view)).toHaveLength(0);
    stop();
    expect(stopped).toBe(1);
    expect(notices).toHaveLength(0);
  });

  it("failing to read the shell and home is reported once and yields no defaults", async () => {
    const { workspace, notices } = await restored(nine, undefined, new Error("HOME is not set"));
    expect(await workspace.defaults()).toBeNull();
    expect(notices).toEqual(["reading the shell and home folder: HOME is not set"]);
  });

  it("removing the shown exited lane forgets it and empties the view", async () => {
    const { workspace, calls } = await restored(nine);
    workspace.select("x");
    await workspace.forget("x");
    expect(calls).toEqual(["forget x"]);
    expect(mountedSessions(workspace.state().view)).toHaveLength(0);
    expect(workspace.state().lanes.lanes).toHaveLength(8);
  });
});

// @vitest-environment happy-dom
import { flushSync, mount, unmount } from "svelte";
import { describe, expect, it, onTestFinished, vi } from "vitest";
import { CommandFailed, CommandRefused } from "../../platform/errors";
import * as tauri from "../../platform/tauri";
import type { AgentInfo, Defaults, SessionInfo, SpawnSpec } from "../../platform/protocol";
import { mountedSessions } from "./view";
import { createWorkspace, type WorkspaceBackend, type WorkspaceState } from "./workspace";
import Workspace from "./Workspace.svelte";

// The whole window is mounted by one test: nothing it asks the app for is answered unless that test says so.
vi.mock("../../platform/tauri", async (original) => {
  const real = await original<Record<string, unknown>>();
  const unanswered = () => new Promise(() => {});
  return Object.fromEntries(Object.entries(real).map(([name, value]) => [name, typeof value === "function" ? vi.fn(unanswered) : value]));
});

const info = (id: string, running = true): SessionInfo => ({
  id,
  command: ["/bin/zsh", "-l"],
  cwd: "/tmp",
  created_at: "2026-12-14T09:00:00Z",
  status: running ? "Running" : { Exited: { code: 0 } },
});

/** Records every backend call; `create` fails with `createError` when set, like the daemon's refusal.
 * `forget` refuses a running session (`still_running`) as the daemon does; `agents` and `kill` are settable. */
function fakeBackend(sessions: SessionInfo[], createError?: Error, defaultsError?: Error, lost: SessionInfo[] = []) {
  const calls: string[] = [];
  // Lost sessions are not in `calls`: they are asked for on every restore and restart.
  const knobs: {
    agents: AgentInfo[] | Error;
    killError?: Error;
    listError?: Error;
    listHold?: Promise<void>;
    lost: SessionInfo[];
    lostError?: Error;
    lostAsked: number;
  } = { agents: [], lost, lostAsked: 0 };
  const backend: WorkspaceBackend = {
    restore: async () => (calls.push("restore"), sessions),
    list: async () => {
      calls.push("list");
      const listed = [...sessions];
      if (knobs.listHold) await knobs.listHold;
      if (knobs.listError) throw knobs.listError;
      return listed;
    },
    create: async (spec: SpawnSpec) => {
      calls.push(`create ${spec.cwd}`);
      if (createError) throw createError;
      return info("new");
    },
    forget: async (id) => {
      calls.push(`forget ${id}`);
      if (sessions.find((s) => s.id === id)?.status === "Running") {
        throw new CommandRefused("session_forget", "still_running", `session ${id} is still running`);
      }
    },
    kill: async (id) => {
      calls.push(`kill ${id}`);
      if (knobs.killError) throw knobs.killError;
    },
    seen: async (id, change) => {
      calls.push(`seen ${id} ${change}`);
    },
    agents: async () => {
      calls.push("agents");
      if (knobs.agents instanceof Error) throw knobs.agents;
      return knobs.agents;
    },
    lost: async () => {
      knobs.lostAsked++;
      if (knobs.lostError) throw knobs.lostError;
      return knobs.lost;
    },
    dismiss: async (id) => {
      calls.push(`dismiss ${id}`);
    },
    defaults: async (): Promise<Defaults> => {
      if (defaultsError) throw defaultsError;
      return { shell: "/bin/zsh", home: "/Users/x" };
    },
  };
  return { backend, calls, knobs };
}

async function restored(sessions: SessionInfo[], createError?: Error, defaultsError?: Error, lost: SessionInfo[] = []) {
  const { backend, calls, knobs } = fakeBackend(sessions, createError, defaultsError, lost);
  let last: WorkspaceState | null = null;
  const notices: string[] = [];
  const sticky: string[] = [];
  const workspace = createWorkspace(
    backend,
    (state) => (last = state),
    (message, options) => {
      notices.push(message);
      if (options?.sticky) sticky.push(message);
    },
  );
  await workspace.restore();
  calls.length = 0;
  return { workspace, calls, notices, sticky, knobs, latest: () => last! };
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

  // The key is named as the system the window runs on names it.
  it.each([
    ["macos", "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)", "Cmd+W"],
    ["linux", "Mozilla/5.0 (X11; Linux x86_64)", "Ctrl+Shift+W"],
    ["windows", "Mozilla/5.0 (Windows NT 10.0; Win64; x64)", "Ctrl+Shift+W"],
  ])("on %s, a failed registration of the key that closes is reported, so it never dies in silence", async (_, agent, key) => {
    onTestFinished(() => void vi.restoreAllMocks());
    vi.spyOn(navigator, "userAgent", "get").mockReturnValue(agent);
    const { workspace, notices } = await restored(nine);
    const stop = await workspace.listenForClose(async () => {
      throw new Error("event.listen not allowed");
    }, () => {});
    expect(notices).toEqual([`listening for ${key}: event.listen not allowed`]);
    expect(() => stop()).not.toThrow();
  });

  it("a registered Cmd+W closes the shown lane the way its × does", async () => {
    const { workspace, notices } = await restored(nine);
    let fire: () => void = () => {};
    let stopped = 0;
    const closed: string[] = [];
    const stop = await workspace.listenForClose(
      async (handler) => {
        fire = handler;
        return () => void stopped++;
      },
      (id) => closed.push(id),
    );
    fire();
    workspace.select("x");
    fire();
    expect(closed).toEqual(["h", "x"]);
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

  it("Cmd+W with nothing shown closes nothing", async () => {
    const { workspace } = await restored([]);
    let fire: () => void = () => {};
    const closed: string[] = [];
    await workspace.listenForClose(
      async (handler) => ((fire = handler), () => {}),
      (id) => closed.push(id),
    );
    fire();
    expect(closed).toHaveLength(0);
  });

  describe("Cmd+T: a new terminal where the shown one is", () => {
    it("opens in the folder the shown terminal is in now, read from a fresh listing", async () => {
      const sessions = [info("a"), info("b")];
      const { workspace, calls } = await restored(sessions);
      sessions[1].live_cwd = "/Users/x/aj/src";
      await workspace.newTerminalHere("/bin/zsh", "/Users/x");
      expect(calls).toEqual(["list", "create /Users/x/aj/src"]);
      expect(workspace.state().view.shown).toBe("new");
    });

    it("with no live folder known, opens where the shown terminal started", async () => {
      const { workspace, calls } = await restored([info("a")]);
      await workspace.newTerminalHere("/bin/zsh", "/Users/x");
      expect(calls).toEqual(["list", "create /tmp"]);
    });

    it("with nothing shown, opens in the folder field's folder", async () => {
      const { workspace, calls } = await restored([]);
      await workspace.newTerminalHere("/bin/zsh", "/Users/x/aj");
      expect(calls).toEqual(["list", "create /Users/x/aj"]);
    });

    it("a failed listing still opens it, where the last listing saw the shown terminal", async () => {
      const sessions = [{ ...info("a"), live_cwd: "/Users/x/old" }];
      const { workspace, calls, notices, knobs } = await restored(sessions);
      knobs.listError = new CommandFailed("session_list", "daemon down");
      await workspace.newTerminalHere("/bin/zsh", "/Users/x");
      expect(calls).toEqual(["list", "create /Users/x/old"]);
      expect(notices).toHaveLength(0);
    });
  });

  it("the lanes an update opened again take the place of theirs, the shown one shown, and the others stay", async () => {
    const { workspace } = await restored([info("old", false), info("a"), info("b")]);
    workspace.reopened([
      { was: "a", now: info("a2") },
      { was: "b", now: info("b2") },
    ]);
    expect(workspace.state().lanes.lanes.map((l) => [l.id, l.status])).toEqual([
      ["old", "exited"],
      ["a2", "running"],
      ["b2", "running"],
    ]);
    expect(workspace.state().view.shown).toBe("b2");
  });

  describe("after the session service restarted", () => {
    it("running lanes the new service does not list are lost, and one notice counts them", async () => {
      const sessions = [info("a"), info("b"), info("x", false)];
      const { workspace, calls, notices, sticky } = await restored(sessions);
      sessions.splice(0, sessions.length, info("c"));
      await workspace.daemonRestarted();
      const status = Object.fromEntries(workspace.state().lanes.lanes.map((l) => [l.id, l.status]));
      expect(status).toEqual({ a: "lost", b: "lost", x: "exited", c: "running" });
      expect(calls).toEqual(["list"]);
      expect(notices).toEqual(["Kyra's session service restarted. 2 terminals from before were lost."]);
      expect(sticky).toEqual(notices);
    });

    it("a terminal opened while the new service was being listed is not counted as lost", async () => {
      const sessions = [info("a")];
      const { workspace, notices, knobs } = await restored(sessions);
      sessions.splice(0, sessions.length);
      let release = () => {};
      knobs.listHold = new Promise<void>((done) => (release = done));
      const restarted = workspace.daemonRestarted();
      await workspace.newTerminal("/bin/zsh", "/tmp");
      release();
      await restarted;
      const status = Object.fromEntries(workspace.state().lanes.lanes.map((l) => [l.id, l.status]));
      expect(status).toEqual({ a: "lost", new: "running" });
      expect(notices).toEqual(["Kyra's session service restarted. 1 terminal from before was lost."]);
    });

    it("a single lost lane is counted in the singular", async () => {
      const sessions = [info("a")];
      const { workspace, notices } = await restored(sessions);
      sessions.splice(0, sessions.length);
      await workspace.daemonRestarted();
      expect(notices).toEqual(["Kyra's session service restarted. 1 terminal from before was lost."]);
    });

    it("a lost lane's × removes it without asking", async () => {
      const sessions = [info("a")];
      const { workspace, calls } = await restored(sessions);
      sessions.splice(0, sessions.length);
      await workspace.daemonRestarted();
      calls.length = 0;
      expect(await workspace.close("a")).toEqual({ kind: "closed" });
      expect(calls).toEqual(["dismiss a"]);
      expect(workspace.state().lanes.lanes).toHaveLength(0);
    });

    it("when the listing fails no lane is marked lost and the failure is reported once", async () => {
      const { workspace, notices, knobs } = await restored([info("a")]);
      knobs.listError = new CommandFailed("session_list", "still down");
      await workspace.daemonRestarted();
      expect(workspace.state().lanes.lanes.map((l) => l.status)).toEqual(["running"]);
      expect(notices).toEqual(["listing sessions: session_list: still down"]);
    });
  });

  describe("lost sessions from the service's previous list", () => {
    const status = (workspace: { state: () => WorkspaceState }) =>
      Object.fromEntries(workspace.state().lanes.lanes.map((l) => [l.id, l.status]));

    it("lost sessions come back as lost lanes after the live ones are restored", async () => {
      const { workspace, notices } = await restored([info("a"), info("x", false)], undefined, undefined, [info("l1"), info("l2")]);
      expect(workspace.state().lanes.lanes.map((l) => l.id)).toEqual(["a", "x", "l1", "l2"]);
      expect(status(workspace)).toEqual({ a: "running", x: "exited", l1: "lost", l2: "lost" });
      expect(workspace.state().lanes.lanes[2]).toMatchObject({ cwd: "/tmp", status: "lost", foreground: null });
      expect(notices).toHaveLength(0);
    });

    it("a lane already lost by the automatic recovery is not duplicated", async () => {
      const sessions = [info("a")];
      const { workspace, knobs } = await restored(sessions);
      sessions.splice(0, sessions.length);
      knobs.lost = [info("a")];
      await workspace.daemonRestarted();
      expect(workspace.state().lanes.lanes.map((l) => [l.id, l.status])).toEqual([["a", "lost"]]);
      expect(knobs.lostAsked).toBe(2);
    });

    it("closing a lost lane dismisses it for good, without asking about agents or killing", async () => {
      const { workspace, calls } = await restored([info("a")], undefined, undefined, [info("l1")]);
      workspace.select("l1");
      expect(await workspace.close("l1")).toEqual({ kind: "closed" });
      expect(calls).toEqual(["dismiss l1"]);
      expect(workspace.state().lanes.lanes.map((l) => l.id)).toEqual(["a"]);
      expect(workspace.state().view.shown).toBeNull();
    });

    it("a failed dismissal keeps the lane and says so", async () => {
      const { backend, calls } = fakeBackend([], undefined, undefined, [info("l1")]);
      backend.dismiss = async () => {
        throw new CommandFailed("lost_dismiss", "disk full");
      };
      const notices: string[] = [];
      const workspace = createWorkspace(backend, () => {}, (m) => notices.push(m));
      await workspace.restore();
      expect(await workspace.close("l1")).toEqual({ kind: "closed" });
      expect(workspace.state().lanes.lanes.map((l) => l.id)).toEqual(["l1"]);
      expect(notices).toEqual(["removing the session: lost_dismiss: disk full"]);
      expect(calls).not.toContain("kill l1");
    });

    it("a lost lane is never the one shown on start", async () => {
      const { workspace } = await restored([info("x", false)], undefined, undefined, [info("l1")]);
      expect(workspace.state().view.shown).toBeNull();
      expect(mountedSessions(workspace.state().view)).toEqual([]);
      const again = await restored([info("a"), info("b")], undefined, undefined, [info("l1")]);
      expect(again.workspace.state().view.shown).toBe("b");
    });

    it("a failed reading of the lost ones is said once and leaves the restored lanes alone", async () => {
      const { backend, knobs } = fakeBackend([info("a")]);
      knobs.lostError = new CommandFailed("lost_sessions", "no config folder");
      const notices: string[] = [];
      const workspace = createWorkspace(backend, () => {}, (m) => notices.push(m));
      await workspace.restore();
      expect(status(workspace)).toEqual({ a: "running" });
      expect(workspace.state().view.shown).toBe("a");
      expect(notices).toEqual(["reading the lost terminals: lost_sessions: no config folder"]);
    });
  });

  describe("closing a lane with its ×", () => {
    const claude = (id: string): AgentInfo => ({ session_id: id, name: "claude", footprint_kib: 1024 });

    it("an exited lane is forgotten without a kill or an agent lookup", async () => {
      const { workspace, calls } = await restored([info("a"), info("x", false)]);
      expect(await workspace.close("x")).toEqual({ kind: "closed" });
      expect(calls).toEqual(["forget x"]);
    });

    it("a running shell is killed, then forgotten once the daemon reports it exited", async () => {
      const sessions = [info("a"), info("b"), info("x", false)];
      const { workspace, calls } = await restored(sessions);
      expect(await workspace.close("a")).toEqual({ kind: "closed" });
      expect(calls).toEqual(["agents", "kill a"]);
      sessions[0] = info("a", false);
      await workspace.refresh();
      await Promise.resolve();
      expect(calls.filter((c) => c.startsWith("forget"))).toEqual(["forget a"]);
      expect(workspace.state().lanes.lanes.map((l) => l.id)).toEqual(["b", "x"]);
    });

    it("a running lane with an agent in front asks first and kills only when confirmed", async () => {
      const { workspace, calls, knobs } = await restored([info("a"), info("b")]);
      knobs.agents = [claude("b"), claude("a")];
      expect(await workspace.close("a")).toEqual({ kind: "confirm", agent: "claude" });
      expect(calls).toEqual(["agents"]);
      await workspace.confirmClose("a");
      expect(calls).toEqual(["agents", "kill a"]);
    });

    it("when the agents cannot be read it asks first and kills nothing", async () => {
      const { workspace, calls, knobs } = await restored([info("a")]);
      knobs.agents = new CommandFailed("agent_summary", "socket closed");
      expect(await workspace.close("a")).toEqual({ kind: "confirm", agent: null });
      expect(calls).toEqual(["agents"]);
    });

    it("closing a lane again while its kill is pending sends no second kill and no notice", async () => {
      const sessions = [info("a"), info("b")];
      const { workspace, calls, notices } = await restored(sessions);
      await workspace.close("a");
      await workspace.close("a");
      await workspace.close("a");
      expect(calls.filter((c) => c === "kill a")).toHaveLength(1);
      expect(notices).toEqual([]);
      sessions[0] = info("a", false);
      await workspace.refresh();
      await Promise.resolve();
      expect(workspace.state().lanes.lanes.map((l) => l.id)).toEqual(["b"]);
    });

    it("a kill refused because the shell already ended forgets the lane without a notice", async () => {
      const sessions = [info("a"), info("b")];
      const { workspace, calls, knobs, notices } = await restored(sessions);
      sessions[0] = info("a", false);
      knobs.killError = new CommandFailed(
        "session_kill",
        "daemon error kill_failed: cannot kill session: child already exited",
      );
      expect(await workspace.close("a")).toEqual({ kind: "closed" });
      await Promise.resolve();
      expect(notices).toEqual([]);
      expect(calls.filter((c) => c.startsWith("forget"))).toEqual(["forget a"]);
      expect(workspace.state().lanes.lanes.map((l) => l.id)).toEqual(["b"]);
    });

    it("a refused kill is reported and the lane is not forgotten when it later exits", async () => {
      const sessions = [info("a")];
      const { workspace, calls, knobs, notices } = await restored(sessions);
      knobs.killError = new CommandFailed("session_kill", "daemon gone");
      await workspace.close("a");
      expect(notices).toHaveLength(1);
      sessions[0] = info("a", false);
      await workspace.refresh();
      await Promise.resolve();
      expect(calls.filter((c) => c.startsWith("forget"))).toHaveLength(0);
    });
  });
});

describe("what an agent finished", () => {
  const says = (id: string, state: "working" | "done", change: number): SessionInfo => ({
    ...info(id),
    foreground: "claude",
    agent: { state, change, seen: false },
  });
  const unseen = (state: WorkspaceState) => state.lanes.lanes.filter((l) => l.agent && !l.agent.seen).map((l) => l.id);
  const seen = (calls: string[]) => calls.filter((call) => call.startsWith("seen"));

  it("is seen on the lane on screen, and on another one when the user goes to it", async () => {
    const { backend, calls } = fakeBackend([says("a", "done", 2), says("b", "done", 5)]);
    const states: WorkspaceState[] = [];
    const workspace = createWorkspace(backend, (s) => states.push(s), () => {});
    workspace.attend(true);
    await workspace.restore();
    workspace.select("a");
    expect(unseen(workspace.state())).toEqual([]);
    expect(seen(calls)).toEqual(["seen b 5", "seen a 2"]);
  });

  it("waits while the user is in another app, and is seen when they come back", async () => {
    const { backend, calls } = fakeBackend([says("a", "done", 2)]);
    const workspace = createWorkspace(backend, () => {}, () => {});
    await workspace.restore();
    expect(unseen(workspace.state())).toEqual(["a"]);
    workspace.attend(true);
    expect(unseen(workspace.state())).toEqual([]);
    expect(seen(calls)).toEqual(["seen a 2"]);
  });

  it("is only about work that ended", async () => {
    const { backend, calls } = fakeBackend([says("a", "working", 1)]);
    const workspace = createWorkspace(backend, () => {}, () => {});
    workspace.attend(true);
    await workspace.restore();
    expect(seen(calls)).toEqual([]);
  });
});

describe("Settings in the window", () => {
  it("offers what installing needs on a build that can install, though the shell and home cannot be read", async () => {
    let openSettings = () => {};
    vi.mocked(tauri.onOpenSettings).mockImplementation(async (handler) => {
      openSettings = handler;
      return () => {};
    });
    vi.mocked(tauri.appDefaults).mockRejectedValue(new CommandFailed("app_defaults", "SHELL is not set"));
    vi.mocked(tauri.updateInstallable).mockResolvedValue(true);
    const app = mount(Workspace, { target: document.body });
    flushSync();
    await new Promise((resolve) => setTimeout(resolve));
    openSettings();
    flushSync();

    expect(document.querySelector("[role=dialog]")).not.toBeNull();
    expect(document.querySelector("#save-request")).not.toBeNull();
    unmount(app);
  });
});

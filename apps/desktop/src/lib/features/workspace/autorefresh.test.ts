import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { SessionInfo } from "../../platform/protocol";
import { REFRESH_MS, startAutoRefresh, type Visibility } from "./autorefresh";
import { createWorkspace, type WorkspaceBackend } from "./workspace";

const info = (id: string, running = true): SessionInfo => ({
  id,
  command: ["/bin/zsh", "-l"],
  cwd: "/tmp",
  created_at: "2026-12-14T09:00:00Z",
  status: running ? "Running" : { Exited: { code: 0 } },
});

/** A page visibility stub: `set` flips it and fires the change handlers, like `visibilitychange`. */
function visibility(initially: boolean) {
  let visible = initially;
  const handlers = new Set<() => void>();
  const source: Visibility = {
    isVisible: () => visible,
    onChange: (handler) => (handlers.add(handler), () => handlers.delete(handler)),
  };
  const set = (next: boolean) => {
    visible = next;
    handlers.forEach((handler) => handler());
  };
  return { source, set, listeners: () => handlers.size };
}

const timers = { every: (fn: () => void, ms: number) => setInterval(fn, ms), stop: (h: unknown) => clearInterval(h as number) };

function setup(sessions: SessionInfo[], fail = false) {
  const daemon = { down: fail };
  const calls: string[] = [];
  const notices: string[] = [];
  const backend: WorkspaceBackend = {
    restore: async () => sessions,
    lost: async () => [],
    dismiss: async () => {},
    list: async () => {
      calls.push("list");
      if (daemon.down) throw new Error("daemon is down");
      return sessions;
    },
    create: async () => info("new"),
    kill: async () => Promise.reject(new Error("kill is not part of these tests")),
    seen: async () => {},
    agents: async () => Promise.reject(new Error("agents is not part of these tests")),
    forget: async (id) => void calls.push(`forget ${id}`),
    defaults: async () => ({ shell: "/bin/zsh", home: "/Users/x" }),
  };
  const workspace = createWorkspace(backend, () => {}, (message) => notices.push(message));
  const lists = () => calls.filter((call) => call === "list").length;
  return { workspace, lists, notices, calls, daemon };
}

describe("startAutoRefresh", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it("lists exactly once per interval while visible", async () => {
    const { workspace, lists } = setup([info("a")]);
    startAutoRefresh(workspace.poll, visibility(true).source, timers);
    await vi.advanceTimersByTimeAsync(REFRESH_MS - 1);
    expect(lists()).toBe(0);
    await vi.advanceTimersByTimeAsync(1);
    expect(lists()).toBe(1);
    await vi.advanceTimersByTimeAsync(REFRESH_MS * 2);
    expect(lists()).toBe(3);
  });

  it("never lists while hidden, and resumes when shown again", async () => {
    const { workspace, lists } = setup([info("a")]);
    const page = visibility(true);
    startAutoRefresh(workspace.poll, page.source, timers);
    page.set(false);
    await vi.advanceTimersByTimeAsync(REFRESH_MS * 4);
    expect(lists()).toBe(0);
    page.set(true);
    await vi.advanceTimersByTimeAsync(REFRESH_MS);
    expect(lists()).toBe(1);
  });

  it("starting hidden lists nothing until shown", async () => {
    const { workspace, lists } = setup([info("a")]);
    startAutoRefresh(workspace.poll, visibility(false).source, timers);
    await vi.advanceTimersByTimeAsync(REFRESH_MS * 3);
    expect(lists()).toBe(0);
  });

  it("a slow listing is not stacked under the next tick", async () => {
    let release: () => void = () => {};
    let started = 0;
    const slow = () => (started++, new Promise<void>((resolve) => (release = resolve)));
    startAutoRefresh(slow, visibility(true).source, timers);
    await vi.advanceTimersByTimeAsync(REFRESH_MS * 3);
    expect(started).toBe(1);
    release();
    await vi.advanceTimersByTimeAsync(REFRESH_MS);
    expect(started).toBe(2);
  });

  it("stopping clears the timer and the visibility listener", async () => {
    const { workspace, lists } = setup([info("a")]);
    const page = visibility(true);
    const stop = startAutoRefresh(workspace.poll, page.source, timers);
    stop();
    await vi.advanceTimersByTimeAsync(REFRESH_MS * 2);
    expect(lists()).toBe(0);
    expect(page.listeners()).toBe(0);
  });
});

describe("workspace.poll", () => {
  it("does not bring back a lane forgotten while the listing was in flight", async () => {
    const { workspace } = setup([info("a"), info("x", false)]);
    await workspace.restore();
    await workspace.forget("x");
    await workspace.poll();
    expect(workspace.state().lanes.lanes.map((lane) => lane.id)).toEqual(["a"]);
  });

  it("reports a failing daemon once, not on every tick", async () => {
    const { workspace, notices } = setup([info("a")], true);
    await workspace.poll();
    await workspace.poll();
    await workspace.poll();
    expect(notices).toEqual(["listing sessions: daemon is down"]);
  });

  it("reports again after the daemon came back and failed anew", async () => {
    const { workspace, notices, daemon } = setup([info("a")], true);
    await workspace.poll();
    daemon.down = false;
    await workspace.poll();
    daemon.down = true;
    await workspace.poll();
    await workspace.poll();
    expect(notices).toHaveLength(2);
  });
});

describe("out-of-order listings", () => {
  /** A backend whose `list` calls resolve only when the test says, in any order. */
  function deferredBackend() {
    const pending: ((sessions: SessionInfo[]) => void)[] = [];
    const backend: WorkspaceBackend = {
      restore: async () => [],
      lost: async () => [],
      dismiss: async () => {},
      list: () => new Promise((resolve) => pending.push(resolve)),
      create: async () => info("new"),
    kill: async () => Promise.reject(new Error("kill is not part of these tests")),
    seen: async () => {},
    agents: async () => Promise.reject(new Error("agents is not part of these tests")),
      forget: async () => {},
      defaults: async () => ({ shell: "/bin/zsh", home: "/Users/x" }),
    };
    return { backend, pending };
  }
  const at = (live_cwd: string): SessionInfo => ({ ...info("a"), live_cwd });

  it("an older listing that resolves last does not overwrite a newer one", async () => {
    const { backend, pending } = deferredBackend();
    const workspace = createWorkspace(backend, () => {}, () => {});
    const older = workspace.refresh();
    const newer = workspace.poll();
    pending[1]([at("/new")]);
    await newer;
    pending[0]([at("/old")]);
    await older;
    expect(workspace.state().lanes.lanes.map((lane) => lane.liveCwd)).toEqual(["/new"]);
  });

  it("listings that resolve in order are all applied", async () => {
    const { backend, pending } = deferredBackend();
    const workspace = createWorkspace(backend, () => {}, () => {});
    const first = workspace.poll();
    const second = workspace.refresh();
    pending[0]([at("/first")]);
    await first;
    expect(workspace.state().lanes.lanes.map((lane) => lane.liveCwd)).toEqual(["/first"]);
    pending[1]([at("/second")]);
    await second;
    expect(workspace.state().lanes.lanes.map((lane) => lane.liveCwd)).toEqual(["/second"]);
  });
});

import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { SessionInfo } from "../../platform/protocol";
import { ASK_ENTER_MS } from "./ask";
import { createPreparing, type Preparation } from "./preparing";
import { SAVE_MS, WAIT_MS } from "./prepare";

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(0);
});
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

type State = "idle" | "working" | "blocked" | "done" | null;

/** A running lane with `program` in front, saying `state` (null: saying nothing). */
function session(id: string, state: State, program = "claude"): SessionInfo {
  const agent = state === null ? null : { name: program, state, need: null, since: "", change: 1, seen: false };
  return { id, command: [], cwd: "/", created_at: "", status: "Running", foreground: program, agent } as unknown as SessionInfo;
}

function make(...initial: SessionInfo[]) {
  let lanes = initial;
  let failing = false;
  let view: Preparation | null = null;
  const written: [string, string][] = [];
  const notified: string[] = [];
  /** Runs after each write: what an agent does meanwhile. */
  let after: (id: string, data: string) => void = () => {};
  const deps = {
    sessions: vi.fn(async () => {
      if (failing) throw new Error("no service");
      return lanes;
    }),
    laneName: (s: SessionInfo) => `lane ${s.id}`,
    input: vi.fn(async (id: string, data: Uint8Array) => {
      const text = new TextDecoder().decode(data);
      written.push([id, text]);
      after(id, text);
    }),
    request: () => "save",
    now: () => Date.now(),
    timers: {
      setTimer: (fn: () => void, ms: number): unknown => setTimeout(fn, ms),
      clearTimer: (handle: unknown) => clearTimeout(handle as ReturnType<typeof setTimeout>),
    },
    show: (next: Preparation | null) => (view = next),
    notify: (message: string) => notified.push(message),
  };
  const preparing = createPreparing(deps);
  /** Runs `job` to its end, the pause before each Enter included. */
  const run = async (job: Promise<unknown>) => {
    await vi.advanceTimersByTimeAsync(ASK_ENTER_MS);
    await job;
  };
  return {
    preparing,
    deps,
    written,
    notified,
    run,
    view: () => view!,
    raw: () => view,
    set: (...next: SessionInfo[]) => (lanes = next),
    fail: (on: boolean) => (failing = on),
    after: (fn: typeof after) => (after = fn),
    /** The poll of five seconds later. */
    async later(ms = 5_000) {
      vi.setSystemTime(Date.now() + ms);
      await run(preparing.refresh());
    },
  };
}

const asked = (id: string): [string, string][] => [
  [id, "save"],
  [id, "\r"],
];

test("an ask writes the text and then, apart, the Enter, only to agents that are free", async () => {
  const h = make(session("a", "idle"), session("v", null, "vim"), session("u", null), session("b", "done", "codex"));
  const started = h.preparing.start();
  await vi.advanceTimersByTimeAsync(0);
  expect(h.written).toEqual([["a", "save"], ["b", "save"]]);
  await vi.advanceTimersByTimeAsync(ASK_ENTER_MS - 1);
  expect(h.written).toHaveLength(2);
  await vi.advanceTimersByTimeAsync(1);
  await started;
  expect(h.written).toEqual([["a", "save"], ["b", "save"], ["a", "\r"], ["b", "\r"]]);
  expect(h.view()).toMatchObject({ shown: true, step: { at: "saving", pending: ["a", "b"], unasked: ["u"] } });
});

test("an agent that became busy, or a lane that went, between the look and the write is not written to, and is asked once when free", async () => {
  const h = make(session("a", "idle"), session("b", "idle"), session("c", "idle"));
  // The first look sees all three free; by the write "a" waits for a permission and "b" is gone.
  h.deps.sessions.mockImplementationOnce(async () => {
    const first = [session("a", "idle"), session("b", "idle"), session("c", "idle")];
    h.set(session("a", "blocked"), session("c", "idle"));
    return first;
  });
  await h.run(h.preparing.start());
  expect(h.written).toEqual(asked("c"));
  await h.later();
  expect(h.view()).toMatchObject({ step: { at: "choose" }, needs: ["a"], shown: true });
  h.set(session("a", "done"), session("c", "idle"));
  await h.later();
  await h.later();
  expect(h.written).toEqual([...asked("c"), ...asked("a")]);
});

test("an agent that asks for a permission between the text and the Enter gets no Enter, and is asked again later", async () => {
  const h = make(session("a", "idle"));
  h.after((_, text) => text === "save" && h.set(session("a", "blocked")));
  await h.run(h.preparing.start());
  expect(h.written).toEqual([["a", "save"]]);
  h.after(() => {});
  h.set(session("a", "idle"));
  await h.later();
  expect(h.written).toEqual([["a", "save"], ...asked("a")]);
});

test("a write that fails leaves the lane not asked, so it is asked again", async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  const h = make(session("a", "idle"));
  h.deps.input.mockRejectedValueOnce(new Error("gone"));
  await h.run(h.preparing.start());
  expect(h.written).toEqual([]);
  expect(h.view().step).toMatchObject({ at: "saving", asked: [] });
  await h.later();
  expect(h.written).toEqual(asked("a"));
});

test("a lane that can never be written to stays named, holds the install, and the person can go on without it", async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  const h = make(session("a", "idle"), session("b", "idle"));
  const write = h.deps.input.getMockImplementation()!;
  h.deps.input.mockImplementation(async (id, data) => {
    if (id === "b") throw new Error("session b is not attached");
    return write(id, data);
  });
  await h.run(h.preparing.start());
  expect(h.view().step).toMatchObject({ at: "saving", pending: ["a"], failed: ["b"] });

  // Every state drawn from here on, those in the middle of a new try included, says the same of it.
  const drawn: string[][] = [];
  const show = h.deps.show;
  h.deps.show = (next) => {
    if (next?.step.at === "saving") drawn.push(next.step.failed);
    return show(next);
  };
  await h.later();
  await h.later();
  expect(h.view().step).toMatchObject({ at: "saving", pending: [], done: ["a"], failed: ["b"] });
  expect(drawn.length).toBeGreaterThan(2);
  expect(drawn.every((failed) => failed.join() === "b")).toBe(true);

  await h.run(h.preparing.goOn());
  expect(h.view().step).toEqual({ at: "ready" });
});

test("going on without a lane that cannot be written to still waits for the agents that are saving", async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  const h = make(session("a", "idle"), session("b", "idle"));
  const write = h.deps.input.getMockImplementation()!;
  h.deps.input.mockImplementation(async (id, data) => {
    if (id === "b") throw new Error("no");
    return write(id, data);
  });
  await h.run(h.preparing.start());
  h.set(session("a", "working"), session("b", "idle"));
  await h.later();
  await h.run(h.preparing.goOn());
  expect(h.view().step).toMatchObject({ at: "saving", pending: ["a"], failed: [], leftOut: ["b"] });
  const tries = h.deps.input.mock.calls.filter(([id]) => id === "b").length;
  h.set(session("a", "done"), session("b", "idle"));
  await h.later();
  expect(h.view().step).toEqual({ at: "ready" });
  expect(h.deps.input.mock.calls.filter(([id]) => id === "b")).toHaveLength(tries);
});

test("a lane that could not be written to is no longer named so once it is asked, or gone", async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  const h = make(session("a", "idle"), session("b", "idle"));
  h.deps.input.mockRejectedValueOnce(new Error("no")).mockRejectedValueOnce(new Error("no"));
  await h.run(h.preparing.start());
  expect(h.view().step).toMatchObject({ failed: ["a", "b"] });
  h.set(session("a", "idle"));
  await h.later();
  expect(h.view().step).toMatchObject({ pending: ["a"], failed: [] });
});

test("an unknown lane that could not be written to can be asked again at once", async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  const h = make(session("u", null));
  await h.run(h.preparing.start());
  h.deps.input.mockRejectedValueOnce(new Error("no"));
  await h.run(h.preparing.askToo(["u"]));
  expect(h.view().step).toMatchObject({ at: "saving", pending: [], unasked: ["u"], failed: ["u"] });
  await h.run(h.preparing.askToo(["u"]));
  expect(h.view().step).toMatchObject({ pending: ["u"], unasked: [], failed: [] });
});

test("waiting hides the dialog, writes nothing, and a look with no busy agent brings it back and asks", async () => {
  const h = make(session("a", "working"), session("b", "idle"));
  await h.run(h.preparing.start());
  await h.run(h.preparing.wait());
  expect(h.view()).toMatchObject({ shown: false, step: { at: "waiting" } });
  await h.later();
  expect(h.written).toEqual([]);
  h.set(session("a", "done"), session("b", "idle"));
  await h.later();
  expect(h.view()).toMatchObject({ shown: true, step: { at: "saving" } });
  expect(h.written).toEqual([["a", "save"], ["b", "save"], ["a", "\r"], ["b", "\r"]]);
});

test("while the lanes cannot be listed nothing is sent, and the wait still ends by the clock", async () => {
  const h = make(session("a", "working"), session("b", "idle"));
  await h.run(h.preparing.start());
  await h.run(h.preparing.wait());
  h.fail(true);
  const { until } = h.view().step as { until: number };
  expect(until).toBeLessThanOrEqual(Date.now() + WAIT_MS);
  await h.later(until - 1 - Date.now());
  expect(h.view()).toMatchObject({ shown: false, step: { at: "waiting" } });
  await h.later(until - Date.now());
  expect(h.view()).toMatchObject({ shown: true, step: { at: "choose" } });
  expect(h.written).toEqual([]);
  expect(h.notified).toEqual([]);
});

test("stop looks first: it interrupts the agents busy now, and no agent that already finished", async () => {
  const h = make(session("a", "working"), session("b", "working", "codex"));
  await h.run(h.preparing.start());
  h.set(session("a", "done"), session("b", "blocked", "codex"));
  await h.run(h.preparing.stop());
  expect(h.written).toEqual([["b", "\x1b"]]);
  expect(h.view().step).toMatchObject({ at: "choose", stopping: { ids: ["b"] } });
  h.set(session("a", "done"), session("b", "idle", "codex"));
  await h.later();
  expect(h.view().step).toMatchObject({ at: "saving" });
  expect(h.written.slice(1)).toEqual([["a", "save"], ["b", "save"], ["a", "\r"], ["b", "\r"]]);
});

test("an interruption that could not be written can be tried again", async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  const h = make(session("a", "working"));
  await h.run(h.preparing.start());
  h.deps.input.mockRejectedValueOnce(new Error("no"));
  await h.run(h.preparing.stop());
  await h.run(h.preparing.stop());
  expect(h.written).toEqual([["a", "\x1b"]]);
});

test("looks less than a few seconds apart never make an agent done", async () => {
  const h = make(session("a", "idle"), session("u", null));
  await h.run(h.preparing.start());
  await h.later();
  // Right after that look: a press of a button, and a poll.
  await h.later(10);
  await h.run(h.preparing.askToo(["u"]));
  await h.run(h.preparing.goOn());
  await h.later(10);
  expect(h.view().step).toMatchObject({ at: "saving", pending: ["a", "u"], done: [] });
  // Two full looks after them.
  await h.later();
  await h.later();
  expect(h.view().step).toMatchObject({ pending: ["u"], done: ["a"] });
});

test("a look that comes while the asks are being written is not counted", async () => {
  const h = make(session("a", "idle"));
  const started = h.preparing.start();
  await vi.advanceTimersByTimeAsync(0);
  const looks = h.deps.sessions.mock.calls.length;
  await h.preparing.refresh();
  expect(h.deps.sessions.mock.calls.length).toBe(looks);
  await h.run(started);
});

test("asking a lane with an unknown state too writes to it, unless it is busy by then", async () => {
  const h = make(session("u", null), session("v", null));
  await h.run(h.preparing.start());
  expect(h.written).toEqual([]);
  h.set(session("u", null), session("v", "working"));
  await h.run(h.preparing.askToo(["u", "v"]));
  expect(h.written).toEqual([]);
  expect(h.view().step).toMatchObject({ at: "choose" });

  const g = make(session("u", null));
  await g.run(g.preparing.start());
  await g.run(g.preparing.askToo(["u"]));
  expect(g.written).toEqual(asked("u"));
});

test("hidden over a late agent, it comes back once only the person is left to answer", async () => {
  const h = make(session("a", "idle"), session("u", null));
  await h.run(h.preparing.start());
  h.set(session("a", "working"), session("u", null));
  await h.later(SAVE_MS);
  expect(h.view()).toMatchObject({ shown: true, step: { at: "saving", late: ["a"] } });
  h.preparing.hide();
  expect(h.view().shown).toBe(false);
  await h.later();
  expect(h.view().shown).toBe(false);
  h.set(session("a", "done"), session("u", null));
  await h.later();
  expect(h.view()).toMatchObject({ shown: true, step: { at: "saving", late: [], unasked: ["u"] } });
  await h.run(h.preparing.goOn());
  expect(h.view().step).toEqual({ at: "ready" });
});

test("hidden while they save, it stays so until something needs the person", async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  const h = make(session("a", "idle"));
  await h.run(h.preparing.start());
  h.set(session("a", "working"));
  h.preparing.hide();
  await h.later();
  expect(h.view()).toMatchObject({ shown: false, step: { at: "saving", pending: ["a"] } });
  // A lane that cannot be written to is new to the person.
  h.deps.input.mockRejectedValue(new Error("no"));
  h.set(session("a", "working"), session("b", "idle"));
  await h.later();
  expect(h.view()).toMatchObject({ shown: true, step: { failed: ["b"] } });
  // Hidden knowing of it, trying it again and again does not bring it back.
  h.preparing.hide();
  await h.later();
  await h.later();
  expect(h.view().shown).toBe(false);
  await h.run(h.preparing.start());
  expect(h.view().shown).toBe(true);
});

test("going on over the last agent ends ready and shown, and closing it ends the preparation", async () => {
  const h = make(session("a", "idle"));
  await h.run(h.preparing.start());
  h.set(session("a", "working"));
  await h.later(SAVE_MS);
  h.preparing.hide();
  await h.run(h.preparing.goOn());
  expect(h.view()).toMatchObject({ shown: true, step: { at: "ready" } });
  h.preparing.close();
  expect(h.raw()).toBeNull();
  const looks = h.deps.sessions.mock.calls.length;
  await h.later();
  expect(h.deps.sessions.mock.calls.length).toBe(looks);
});

test("Update again brings the dialog back without asking anyone twice", async () => {
  const h = make(session("a", "idle"), session("b", "idle"));
  await h.run(h.preparing.start());
  await h.run(h.preparing.start());
  expect(h.written).toHaveLength(4);

  const g = make(session("a", "working"));
  await g.run(g.preparing.start());
  await g.run(g.preparing.wait());
  await g.run(g.preparing.start());
  expect(g.view()).toMatchObject({ shown: true, step: { at: "choose" } });
  expect(g.written).toEqual([]);
});

test("closing Kyra while it waits resumes nothing: the next open starts over", async () => {
  const h = make(session("a", "working"));
  await h.run(h.preparing.start());
  await h.run(h.preparing.wait());
  // What a new open of Kyra has.
  const shown: (Preparation | null)[] = [];
  const again = createPreparing({ ...h.deps, show: (next) => shown.push(next) });
  h.set(session("a", "done"));
  const looks = h.deps.sessions.mock.calls.length;
  await again.refresh();
  expect([h.deps.sessions.mock.calls.length, shown, h.written]).toEqual([looks, [], []]);
});

test("lanes that cannot be listed when first asked for reject, and nothing is started or written", async () => {
  const h = make(session("a", "idle"));
  h.fail(true);
  await expect(h.preparing.start()).rejects.toThrow("no service");
  expect([h.raw(), h.written, h.notified]).toEqual([null, [], []]);
});

test("go on does not reach ready over an agent its own look failed to ask", async () => {
  const h = make(session("a", "idle"));
  await h.run(h.preparing.start());
  h.set(session("a", "working"));
  await h.later(SAVE_MS);
  h.deps.sessions.mockImplementationOnce(async () => {
    h.set(session("a", "working"), session("b", "working"));
    return [session("a", "working"), session("b", "idle")];
  });
  await h.run(h.preparing.goOn());
  expect(h.view().step.at).toBe("saving");
  expect(h.written.filter(([id]) => id === "b")).toEqual([]);
});

test("Update while waiting does not cut an unknown agent's two minutes", async () => {
  const h = make(session("u", null));
  await h.run(h.preparing.start());
  await h.run(h.preparing.askToo(["u"]));
  h.set(session("u", null), session("b", "working"));
  await h.later();
  await h.run(h.preparing.wait());
  await h.later();
  await h.run(h.preparing.start());
  expect(h.view().step).toMatchObject({ at: "choose", kept: { done: [] } });
  expect(h.view().shown).toBe(true);
});

test("Update right after a look does not finish an agent", async () => {
  const h = make(session("a", "idle"));
  await h.run(h.preparing.start());
  h.set(session("a", "idle"), session("c", "working"));
  await h.later();
  await h.run(h.preparing.wait());
  vi.setSystemTime(Date.now() + 10);
  await h.run(h.preparing.start());
  expect(h.view().step).toMatchObject({ at: "choose", kept: { done: [] } });
});

test("a press whose own look ends the steps does nothing more", async () => {
  const h = make(session("a", "idle"));
  await h.run(h.preparing.start());
  h.set(session("a", "working"));
  await h.later();
  await h.later(SAVE_MS);
  expect(h.view().step).toMatchObject({ at: "saving", late: ["a"] });
  // As the app does: the steps are closed as soon as they say they are done.
  const show = h.deps.show;
  h.deps.show = (next) => {
    if (next?.step.at === "ready") queueMicrotask(() => h.preparing.close());
    return show(next);
  };
  h.set(session("a", "done"));
  vi.setSystemTime(Date.now() + 5_000);
  await expect(h.preparing.goOn()).resolves.toBeUndefined();
  expect(h.raw()).toBeNull();
});

import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { SessionInfo } from "../../platform/protocol";
import { createUpdateFlow } from "./flow";
import { STEP_SEEN_MS } from "./paced";
import type { Pause } from "./pause";
import type { Preparation } from "./preparing";
import type { Progress } from "./progress";

beforeEach(() => void vi.useFakeTimers());
afterEach(() => void vi.useRealTimers());

test("downloaded and with nothing to save, each step is seen, the pause counts ten seconds and Kyra restarts", async () => {
  const calls: string[] = [];
  const preparations: (Preparation | null)[] = [];
  let progress: Progress | null = null;
  let pause: Pause | null = null;
  const { preparing, installing } = createUpdateFlow({
    sessions: async (): Promise<SessionInfo[]> => [],
    laneName: () => "",
    input: async () => {},
    request: () => "",
    now: () => Date.now(),
    timers: { setTimer: (fn, ms) => setTimeout(fn, ms), clearTimer: (timer) => clearTimeout(timer as number) },
    notify: () => {},
    download: async () => void calls.push("download"),
    prepare: async () => void calls.push("make ready"),
    install: async () => void calls.push("install"),
    ready: () => {},
    visible: () => true,
    showPause: (next) => (pause = next),
    toast: () => 0,
    dismiss: () => {},
    showPreparation: (next) => preparations.push(next),
    showProgress: (next) => (progress = next),
    underWay: () => {},
  });
  await installing.update("0.3.1");
  expect(calls).toEqual(["download"]);
  await preparing.refresh();
  await vi.advanceTimersByTimeAsync(0);
  expect(calls).toEqual(["download", "make ready"]);
  expect(preparations.at(-1)).toBeNull();
  expect(progress).not.toBeNull();
  expect(pause).toBeNull();
  await vi.advanceTimersByTimeAsync(5 * STEP_SEEN_MS);
  expect(progress).toBeNull();
  expect(pause).not.toBeNull();
  expect(calls).toEqual(["download", "make ready"]);
  await vi.advanceTimersByTimeAsync(10_000);
  expect(pause).toBeNull();
  expect(calls).toEqual(["download", "make ready", "install"]);
});

test("after lanes that could not be listed, \"Update\" runs again through the same preparation and installs", async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  const calls: string[] = [];
  let progress: Progress | null = null;
  let pause: Pause | null = null;
  const sessions = vi.fn(async (): Promise<SessionInfo[]> => []).mockRejectedValueOnce(new Error("no service"));
  const { preparing, installing } = createUpdateFlow({
    sessions,
    laneName: () => "",
    input: async () => {},
    request: () => "",
    now: () => Date.now(),
    timers: { setTimer: (fn, ms) => setTimeout(fn, ms), clearTimer: (timer) => clearTimeout(timer as number) },
    notify: () => {},
    download: async () => void calls.push("download"),
    prepare: async () => void calls.push("make ready"),
    install: async () => void calls.push("install"),
    ready: () => {},
    visible: () => true,
    showPause: (next) => (pause = next),
    toast: () => 0,
    dismiss: () => {},
    showPreparation: () => {},
    showProgress: (next) => (progress = next),
    underWay: () => {},
  });
  await installing.update("0.3.1");
  expect(progress).toMatchObject({ failure: { message: "update.failed.other" } });
  expect(calls).toEqual(["download"]);

  await installing.update("0.3.1");
  await preparing.refresh();
  await vi.advanceTimersByTimeAsync(5 * STEP_SEEN_MS);
  expect(calls).toEqual(["download", "download", "make ready"]);
  expect(progress).toBeNull();
  expect(pause).toMatchObject({ version: "0.3.1" });
});

const agent = (id: string, state: string, change: number) =>
  ({ id, command: ["/bin/zsh", "-l"], status: "Running", foreground: "claude", agent: { state, change, seen: true } }) as unknown as SessionInfo;

test("an agent that worked after it saved, while another was still saving, is asked again before the restart", async () => {
  let sessions = [agent("A", "idle", 1), agent("B", "idle", 1)];
  const calls: string[] = [];
  let pause: Pause | null = null;
  const { preparing, installing, pause: restart } = createUpdateFlow({
    sessions: async () => sessions,
    laneName: (s) => s.id,
    input: async (id) => void calls.push(`write ${id}`),
    request: () => "",
    now: () => Date.now(),
    timers: { setTimer: (fn, ms) => setTimeout(fn, ms), clearTimer: (t) => clearTimeout(t as number) },
    notify: () => {},
    download: async () => {},
    prepare: async () => {},
    install: async () => void calls.push("install"),
    ready: () => {},
    visible: () => true,
    showPause: (next) => (pause = next),
    toast: () => 0,
    dismiss: () => {},
    showPreparation: () => {},
    showProgress: () => {},
    underWay: () => {},
  });
  const step = async (a: SessionInfo, b: SessionInfo) => {
    sessions = [a, b];
    await vi.advanceTimersByTimeAsync(5_000);
    const looked = preparing.refresh();
    await vi.advanceTimersByTimeAsync(500);
    await looked;
  };
  void installing.update("1.1.0");
  await vi.advanceTimersByTimeAsync(500);
  await step(agent("A", "working", 2), agent("B", "working", 2));
  await step(agent("A", "idle", 3), agent("B", "working", 2));
  await step(agent("A", "working", 4), agent("B", "working", 2));
  await step(agent("A", "idle", 5), agent("B", "working", 2));
  await step(agent("A", "idle", 5), agent("B", "idle", 3));
  await step(agent("A", "idle", 5), agent("B", "idle", 3));
  await vi.advanceTimersByTimeAsync(5 * STEP_SEEN_MS);
  expect(pause).not.toBeNull();
  calls.length = 0;
  void restart.now();
  await vi.advanceTimersByTimeAsync(500);
  expect(calls).not.toContain("install");
  expect(calls).toContain("write A");
});

test("another version started while the pause waits behind a dialog takes that pause away", async () => {
  const calls: string[] = [];
  let pause: Pause | null = null;
  const { preparing, installing } = createUpdateFlow({
    sessions: async () => [],
    laneName: () => "",
    input: async () => {},
    request: () => "",
    now: () => Date.now(),
    timers: { setTimer: (fn, ms) => setTimeout(fn, ms), clearTimer: (t) => clearTimeout(t as number) },
    notify: () => {},
    download: (version) => (calls.push(`download ${version}`), version === "0.3.1" ? Promise.resolve() : new Promise(() => {})),
    prepare: async () => {},
    install: async () => void calls.push("install"),
    ready: () => {},
    visible: () => false,
    showPause: (next) => (pause = next),
    toast: () => 0,
    dismiss: () => {},
    showPreparation: () => {},
    showProgress: () => {},
    underWay: () => {},
  });
  await installing.update("0.3.1");
  await preparing.refresh();
  await vi.advanceTimersByTimeAsync(5 * STEP_SEEN_MS);
  expect(pause).not.toBeNull();
  void installing.update("0.3.2");
  expect(calls).toEqual(["download 0.3.1", "download 0.3.2"]);
  expect(pause).toBeNull();
});

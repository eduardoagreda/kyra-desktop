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

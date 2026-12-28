import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { SessionInfo } from "../../platform/protocol";
import { createUpdateFlow } from "./flow";
import type { Preparation } from "./preparing";
import type { Progress } from "./progress";

beforeEach(() => void vi.useFakeTimers());
afterEach(() => void vi.useRealTimers());

test("downloaded and with nothing to save, the steps reach ready, close and the install starts", async () => {
  const calls: string[] = [];
  const preparations: (Preparation | null)[] = [];
  let progress: Progress | null = null;
  const { preparing, installing } = createUpdateFlow({
    sessions: async (): Promise<SessionInfo[]> => [],
    laneName: () => "",
    input: async () => {},
    request: () => "",
    now: () => Date.now(),
    timers: { setTimer: (fn, ms) => setTimeout(fn, ms), clearTimer: () => {} },
    notify: () => {},
    download: async () => void calls.push("download"),
    install: async () => void calls.push("install"),
    toast: () => 0,
    dismiss: () => {},
    showPreparation: (next) => preparations.push(next),
    showProgress: (next) => (progress = next),
  });
  await installing.update("0.3.1");
  expect(calls).toEqual(["download"]);
  await preparing.refresh();
  await vi.advanceTimersByTimeAsync(0);
  expect(calls).toEqual(["download", "install"]);
  expect(preparations.at(-1)).toBeNull();
  expect(progress).toMatchObject({ completed: 4, failure: null });
});

test("after lanes that could not be listed, \"Update\" runs again through the same preparation and installs", async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  const calls: string[] = [];
  let progress: Progress | null = null;
  const sessions = vi.fn(async (): Promise<SessionInfo[]> => []).mockRejectedValueOnce(new Error("no service"));
  const { preparing, installing } = createUpdateFlow({
    sessions,
    laneName: () => "",
    input: async () => {},
    request: () => "",
    now: () => Date.now(),
    timers: { setTimer: (fn, ms) => setTimeout(fn, ms), clearTimer: () => {} },
    notify: () => {},
    download: async () => void calls.push("download"),
    install: async () => void calls.push("install"),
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
  await vi.advanceTimersByTimeAsync(0);
  expect(calls).toEqual(["download", "download", "install"]);
  expect(progress).toMatchObject({ completed: 4, failure: null });
});

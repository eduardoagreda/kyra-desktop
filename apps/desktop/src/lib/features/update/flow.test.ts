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

import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { CHECK_RETRY_MS, LOOK_AGAIN_MS, type Offer } from "./offer";
import { createUpdates } from "./updates";

const offer = (version: string): Offer => ({ version, current: "0.2.9", notes: [], canInstall: true, download: null });

beforeEach(() => vi.useFakeTimers());
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

function make(found: Offer | null, announced: string | null = null) {
  const deps = {
    check: vi.fn(async (_force: boolean): Promise<Offer | null> => found),
    announced: () => announced,
    save: vi.fn(),
    pend: vi.fn(),
    open: vi.fn(),
    enabled: vi.fn(() => true),
    now: vi.fn(() => Date.now()),
    timers: {
      setTimer: (fn: () => void, ms: number): unknown => setTimeout(fn, ms),
      clearTimer: (handle: unknown) => clearTimeout(handle as ReturnType<typeof setTimeout>),
    },
  };
  return { deps, updates: createUpdates(deps) };
}

test("by itself Kyra asks without forcing, keeps what it finds pending and announces it", async () => {
  const { deps, updates } = make(offer("0.3.0"));
  await updates.auto();
  expect(deps.check).toHaveBeenCalledWith(false);
  expect(deps.pend).toHaveBeenCalledWith(offer("0.3.0"));
  expect(deps.open).toHaveBeenCalledWith(true);
  // Opening is not announcing: that is recorded when the dialog is closed.
  expect(deps.save).not.toHaveBeenCalled();
});

test("a version already announced stays pending without opening the dialog", async () => {
  const { deps, updates } = make(offer("0.3.0"), "0.3.0");
  await updates.auto();
  expect(deps.pend).toHaveBeenCalledWith(offer("0.3.0"));
  expect(deps.open).not.toHaveBeenCalled();
});

test("finding nothing, or failing, takes nothing pending away and says nothing", async () => {
  const none = make(null);
  await none.updates.auto();
  await expect(none.updates.ask()).resolves.toBe(false);
  expect(none.deps.pend).not.toHaveBeenCalled();
  expect(none.deps.open).not.toHaveBeenCalled();

  none.deps.check.mockRejectedValue(new Error("no network"));
  const logged = vi.spyOn(console, "error").mockImplementation(() => {});
  await expect(none.updates.auto()).resolves.toBeUndefined();
  expect(none.deps.pend).not.toHaveBeenCalled();
  logged.mockRestore();
});

test("asked from Settings it forces the check and keeps what it finds pending, without opening the dialog", async () => {
  const { deps, updates } = make(offer("0.3.0"));
  await expect(updates.ask()).resolves.toBe(true);
  expect(deps.check).toHaveBeenCalledWith(true);
  expect(deps.pend).toHaveBeenCalledWith(offer("0.3.0"));
  expect(deps.open).not.toHaveBeenCalled();
});

test("a failure reaches who asked", async () => {
  const { deps, updates } = make(null);
  deps.check.mockRejectedValue(new Error("no network"));
  await expect(updates.ask()).rejects.toThrow("no network");
});

test("asking to see a version opens its dialog, announced or not", () => {
  const { deps, updates } = make(null, "0.3.0");
  updates.see(offer("0.3.0"));
  expect(deps.open).toHaveBeenCalledWith(true);
});

test("closing the dialog records the version as announced and leaves it pending", () => {
  const { deps, updates } = make(null);
  updates.close(offer("0.3.0"));
  expect(deps.save).toHaveBeenCalledWith({ announcedVersion: "0.3.0" });
  expect(deps.open).toHaveBeenCalledWith(false);
  expect(deps.pend).not.toHaveBeenCalled();
});

/** A check that fails every time it is asked, and nothing logged on screen. */
function failing() {
  const made = make(null);
  made.deps.check.mockRejectedValue(new Error("no network"));
  vi.spyOn(console, "error").mockImplementation(() => {});
  return made;
}

test("a failed check of its own is tried again after each wait, then left to the next moment", async () => {
  const { deps, updates } = failing();
  await updates.auto();
  let asked = 1;
  for (const wait of CHECK_RETRY_MS) {
    await vi.advanceTimersByTimeAsync(wait - 1);
    expect(deps.check).toHaveBeenCalledTimes(asked);
    await vi.advanceTimersByTimeAsync(1);
    expect(deps.check).toHaveBeenCalledTimes(++asked);
    expect(deps.check).toHaveBeenLastCalledWith(false);
  }
  await vi.advanceTimersByTimeAsync(24 * 60 * 60 * 1000);
  expect(deps.check).toHaveBeenCalledTimes(asked);
  expect(deps.open).not.toHaveBeenCalled();
});

test("a retry that answers, with a new version or none, ends the retries", async () => {
  for (const answer of [null, offer("0.3.0")]) {
    const { deps, updates } = failing();
    await updates.auto();
    deps.check.mockResolvedValue(answer);
    await vi.advanceTimersByTimeAsync(CHECK_RETRY_MS[0]);
    await vi.advanceTimersByTimeAsync(24 * 60 * 60 * 1000);
    expect(deps.check).toHaveBeenCalledTimes(2);
    expect(deps.open).toHaveBeenCalledTimes(answer ? 1 : 0);
  }
});

test("an answer to the person's own check ends the retries too", async () => {
  const { deps, updates } = failing();
  await updates.auto();
  deps.check.mockResolvedValueOnce(null);
  await updates.ask();
  await vi.advanceTimersByTimeAsync(24 * 60 * 60 * 1000);
  expect(deps.check).toHaveBeenCalledTimes(2);
});

test("a check started again while one waits keeps a single round of retries", async () => {
  const { deps, updates } = failing();
  await updates.auto();
  await updates.auto();
  await vi.advanceTimersByTimeAsync(CHECK_RETRY_MS[0]);
  expect(deps.check).toHaveBeenCalledTimes(3);
});

test("stopping cancels the retry that waits, and the one a running check would ask for", async () => {
  const waiting = failing();
  await waiting.updates.auto();
  waiting.updates.stopRetries();
  await vi.advanceTimersByTimeAsync(24 * 60 * 60 * 1000);
  expect(waiting.deps.check).toHaveBeenCalledTimes(1);

  const running = failing();
  let fail = (_cause: Error) => {};
  running.deps.check.mockImplementation(() => new Promise((_, reject) => (fail = reject)));
  const check = running.updates.auto();
  running.updates.stopRetries();
  fail(new Error("no network"));
  await check;
  await vi.advanceTimersByTimeAsync(24 * 60 * 60 * 1000);
  expect(running.deps.check).toHaveBeenCalledTimes(1);
});

test("the network coming back and the window coming to the front look again an hour after a look that ended well", async () => {
  for (const moment of ["networkBack", "cameToFront"] as const) {
    for (const first of ["auto", "ask"] as const) {
      const { deps, updates } = make(offer("0.3.0"));
      await updates.auto();
      await vi.advanceTimersByTimeAsync(LOOK_AGAIN_MS);
      await updates[first]();
      await vi.advanceTimersByTimeAsync(LOOK_AGAIN_MS - 1);
      await updates[moment]();
      expect(deps.check).toHaveBeenCalledTimes(2);
      await vi.advanceTimersByTimeAsync(1);
      await updates[moment]();
      expect(deps.check).toHaveBeenCalledTimes(3);
      expect(deps.check).toHaveBeenLastCalledWith(false);
    }
  }
});

test("no moment looks before the first look of the start", async () => {
  const { deps, updates } = make(null);
  await updates.networkBack();
  await updates.cameToFront();
  expect(deps.check).not.toHaveBeenCalled();
});

test("after a failure the network coming back looks at once, and the window coming to the front leaves the try that waits", async () => {
  const { deps, updates } = failing();
  await updates.auto();
  await updates.cameToFront();
  expect(deps.check).toHaveBeenCalledTimes(1);
  deps.check.mockResolvedValue(null);
  await updates.networkBack();
  expect(deps.check).toHaveBeenCalledTimes(2);
  await vi.advanceTimersByTimeAsync(LOOK_AGAIN_MS - 1);
  expect(deps.check).toHaveBeenCalledTimes(2);
});

test("with no try left to wait for, the window coming to the front looks", async () => {
  const { deps, updates } = failing();
  await updates.auto();
  for (const wait of CHECK_RETRY_MS) await vi.advanceTimersByTimeAsync(wait);
  expect(deps.check).toHaveBeenCalledTimes(4);
  await updates.cameToFront();
  expect(deps.check).toHaveBeenCalledTimes(5);
});

test("a moment during a look of its own starts no other", async () => {
  const { deps, updates } = make(null);
  let answer = (_offer: null) => {};
  deps.check.mockImplementation(() => new Promise((done) => (answer = done)));
  const first = updates.auto();
  await updates.networkBack();
  await updates.cameToFront();
  expect(deps.check).toHaveBeenCalledTimes(1);
  answer(null);
  await first;
});

test("with the switch off no moment looks, and that time does not count as a look", async () => {
  const { deps, updates } = make(null);
  deps.enabled.mockReturnValue(false);
  await updates.auto();
  await updates.cameToFront();
  expect(deps.check).not.toHaveBeenCalled();
  deps.enabled.mockReturnValue(true);
  await updates.cameToFront();
  expect(deps.check).toHaveBeenCalledTimes(1);
});

test("a clock set back does not stop the looks", async () => {
  const { deps, updates } = make(null);
  await updates.auto();
  deps.now.mockReturnValue(Date.now() - 10 * LOOK_AGAIN_MS);
  await updates.cameToFront();
  expect(deps.check).toHaveBeenCalledTimes(2);
});

test("the network that comes back during a look that then fails is looked for at once", async () => {
  const { deps, updates } = failing();
  let fail = (_cause: Error) => {};
  deps.check.mockImplementationOnce(() => new Promise((_, reject) => (fail = reject)));
  const first = updates.auto();
  await updates.networkBack();
  expect(deps.check).toHaveBeenCalledTimes(1);
  deps.check.mockResolvedValue(null);
  fail(new Error("no network"));
  await first;
  expect(deps.check).toHaveBeenCalledTimes(2);
  // That one answered: neither a retry nor another look follows.
  await vi.advanceTimersByTimeAsync(24 * 60 * 60 * 1000);
  expect(deps.check).toHaveBeenCalledTimes(2);
});

test("the switch turned off during that look leaves nothing to look for", async () => {
  const { deps, updates } = failing();
  let fail = (_cause: Error) => {};
  deps.check.mockImplementationOnce(() => new Promise((_, reject) => (fail = reject)));
  const first = updates.auto();
  await updates.networkBack();
  updates.stopRetries();
  deps.enabled.mockReturnValue(false);
  fail(new Error("no network"));
  await first;
  await vi.advanceTimersByTimeAsync(24 * 60 * 60 * 1000);
  expect(deps.check).toHaveBeenCalledTimes(1);
});

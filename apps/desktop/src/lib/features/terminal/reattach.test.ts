import { expect, test } from "vitest";
import { createReattacher, type ReattachNote } from "./reattach";
import { MAX_REATTACH_ATTEMPTS, backoffMs } from "./stream";

function harness(exists: () => Promise<boolean> = async () => true) {
  const notes: ReattachNote[] = [];
  const timers: { fn: () => void; ms: number; cleared: boolean }[] = [];
  let attaches = 0;
  const reattacher = createReattacher({
    sessionExists: exists,
    attach: () => void attaches++,
    setTimer: (fn, ms) => timers.push({ fn, ms, cleared: false }) - 1,
    clearTimer: (h) => void (timers[h as number].cleared = true),
    notify: (n) => void notes.push(n),
  });
  return { reattacher, notes, timers, attaches: () => attaches };
}

const tick = () => new Promise((resolve) => setTimeout(resolve, 0));

test("a live session is reattached after the backoff, and the delay grows per failure", async () => {
  const h = harness();
  await h.reattacher.schedule("drop");
  expect(h.timers.map((t) => t.ms)).toEqual([backoffMs(0)]);
  h.timers[0].fn();
  expect(h.attaches()).toBe(1);
  await h.reattacher.schedule("drop");
  expect(h.timers[1].ms).toBe(backoffMs(1));
  expect(h.notes).toEqual([
    { kind: "reconnecting", reason: "drop" },
    { kind: "reconnecting", reason: "drop" },
  ]);
});

test("disposing while the session list is pending never attaches or arms a timer", async () => {
  let resolveList!: (v: boolean) => void;
  const h = harness(() => new Promise<boolean>((r) => (resolveList = r)));
  const pending = h.reattacher.schedule("drop");
  h.reattacher.dispose();
  resolveList(true);
  await pending;
  await tick();
  expect(h.timers).toHaveLength(0);
  expect(h.attaches()).toBe(0);
  expect(h.notes).toEqual([]);
});

test("disposing before the timer fires clears it and a late fire attaches nothing", async () => {
  const h = harness();
  await h.reattacher.schedule("drop");
  h.reattacher.dispose();
  expect(h.timers[0].cleared).toBe(true);
  h.timers[0].fn();
  expect(h.attaches()).toBe(0);
});

test("a session that no longer exists is reported gone and not retried", async () => {
  const h = harness(async () => false);
  await h.reattacher.schedule("drop");
  expect(h.notes).toEqual([{ kind: "gone" }]);
  expect(h.timers).toHaveLength(0);
});

test("a failing list is reported and the reattach still goes ahead", async () => {
  const h = harness(async () => {
    throw new Error("socket down");
  });
  await h.reattacher.schedule("drop");
  expect(h.notes[0]).toMatchObject({ kind: "list-failed" });
  expect(h.notes[1]).toEqual({ kind: "reconnecting", reason: "drop" });
  expect(h.timers).toHaveLength(1);
});

test("after the bounded attempts it gives up instead of arming another timer, and attached() resets the count", async () => {
  const h = harness();
  for (let i = 0; i < MAX_REATTACH_ATTEMPTS; i++) await h.reattacher.schedule("drop");
  expect(h.timers).toHaveLength(MAX_REATTACH_ATTEMPTS);
  await h.reattacher.schedule("drop");
  expect(h.notes.at(-1)).toEqual({ kind: "gave-up", reason: "drop" });
  expect(h.timers).toHaveLength(MAX_REATTACH_ATTEMPTS);
  h.reattacher.attached();
  await h.reattacher.schedule("drop");
  expect(h.timers).toHaveLength(MAX_REATTACH_ATTEMPTS + 1);
  expect(h.timers.at(-1)!.ms).toBe(backoffMs(0));
});

test("disposing while the list is pending and then failing reports nothing", async () => {
  let rejectList!: (e: Error) => void;
  const h = harness(() => new Promise<boolean>((_, rej) => (rejectList = rej)));
  const pending = h.reattacher.schedule("drop");
  h.reattacher.dispose();
  rejectList(new Error("late"));
  await pending;
  expect(h.notes).toEqual([]);
  expect(h.timers).toHaveLength(0);
});

import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { createPaced, STEP_SEEN_MS } from "./paced";
import { downloaded, installed, reported, saved, startProgress, type Progress } from "./progress";

beforeEach(() => void vi.useFakeTimers());
afterEach(() => void vi.useRealTimers());

function paced() {
  const shown: (Progress | null)[] = [];
  const p = createPaced((next) => shown.push(next), { setTimer: (fn, ms) => setTimeout(fn, ms), clearTimer: (t) => clearTimeout(t as number) });
  return { ...p, shown };
}

const here = saved(downloaded(startProgress("0.3.1")));
const sign = reported(here, { step: "sign", done: 0, total: 0 });
const install = reported(sign, { step: "install", done: 0, total: 0 });

test("steps that come at once are each on screen for their moment, in order", async () => {
  const p = paced();
  for (const step of [sign, install, installed(install)]) p.show(step);
  let through = false;
  void p.seen().then(() => (through = true));
  expect(p.shown).toEqual([sign]);
  await vi.advanceTimersByTimeAsync(STEP_SEEN_MS);
  expect(p.shown).toEqual([sign, install]);
  await vi.advanceTimersByTimeAsync(STEP_SEEN_MS);
  expect(p.shown).toEqual([sign, install, installed(install)]);
  expect(through).toBe(false);
  await vi.advanceTimersByTimeAsync(STEP_SEEN_MS);
  expect(through).toBe(true);
});

test("the bytes of a download are shown as they come", () => {
  const p = paced();
  const start = startProgress("0.3.1");
  p.show(start);
  const more = reported(start, { step: "download", done: 5, total: 9 });
  p.show(more);
  expect(p.shown).toEqual([start, more]);
});

test("a failure, hiding it and closing it wait for nothing, and what waited is dropped", async () => {
  for (const last of [{ ...install, failure: { message: "update.failed.sign", code: "sign", detail: null } } as Progress, { ...install, hidden: true }, null]) {
    const p = paced();
    p.show(sign);
    p.show(install);
    p.show(last);
    await p.seen();
    await vi.advanceTimersByTimeAsync(5 * STEP_SEEN_MS);
    expect(p.shown).toEqual([sign, last]);
  }
});

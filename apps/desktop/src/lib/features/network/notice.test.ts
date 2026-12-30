import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { realTimers } from "../review/review";
import { createToasts, TOAST_MS, type Toast } from "../toasts/toasts";
import { createNetworkNotice, GONE_AFTER_MS } from "./notice";

let shown: Toast[] = [];
beforeEach(() => {
  vi.useFakeTimers();
  shown = [];
});
afterEach(() => vi.useRealTimers());

function make() {
  const toasts = createToasts({ ...realTimers, onChange: (next) => (shown = next) });
  return { toasts, network: createNetworkNotice({ push: toasts.push, dismiss: toasts.dismiss, timers: realTimers }) };
}
const messages = () => shown.map((toast) => [toast.message, toast.good ?? false]);

test("a network that is gone is told after three seconds, for as long as it is gone", () => {
  const { network } = make();
  network.gone();
  vi.advanceTimersByTime(GONE_AFTER_MS - 1);
  expect(messages()).toEqual([]);
  vi.advanceTimersByTime(1);
  expect(GONE_AFTER_MS).toBe(3000);
  expect(messages()).toEqual([["No internet connection", false]]);
  vi.advanceTimersByTime(60 * 60 * 1000);
  expect(messages()).toEqual([["No internet connection", false]]);
});

test("its return takes the place of that notice, in green, and goes by itself", () => {
  const { network } = make();
  network.gone();
  vi.advanceTimersByTime(GONE_AFTER_MS);
  network.back();
  expect(messages()).toEqual([["Internet connection restored", true]]);
  vi.advanceTimersByTime(TOAST_MS);
  expect(messages()).toEqual([]);
});

test("a cut of less than three seconds shows nothing", () => {
  const { network } = make();
  network.gone();
  vi.advanceTimersByTime(GONE_AFTER_MS - 1);
  network.back();
  vi.advanceTimersByTime(60 * 1000);
  expect(messages()).toEqual([]);
});

test("the same news twice is told once", () => {
  const { network } = make();
  network.back();
  network.gone();
  vi.advanceTimersByTime(GONE_AFTER_MS);
  network.gone();
  vi.advanceTimersByTime(GONE_AFTER_MS);
  expect(messages()).toHaveLength(1);
  network.back();
  network.back();
  expect(messages()).toHaveLength(1);
});

test("the return is told also when the person closed the first notice", () => {
  const { toasts, network } = make();
  network.gone();
  vi.advanceTimersByTime(GONE_AFTER_MS);
  toasts.dismiss(shown[0].id);
  network.back();
  expect(messages()).toEqual([["Internet connection restored", true]]);
});

test("nothing is told after it stops", () => {
  const { network } = make();
  network.gone();
  network.stop();
  vi.advanceTimersByTime(GONE_AFTER_MS);
  expect(messages()).toEqual([]);
});

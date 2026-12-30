import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { realTimers } from "../review/review";
import { createToasts, TOAST_MS, type Toast } from "../toasts/toasts";
import { createNetworkNotice, followNetwork, GONE_AFTER_MS } from "./notice";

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

/** The system's news, sent by hand, and the answer to whether there is no network. */
function source() {
  let send = (_up: boolean) => {};
  let answer = (_gone: boolean) => {};
  const order: string[] = [];
  const deps = {
    listen: vi.fn(async (handler: (up: boolean) => void) => {
      order.push("listen");
      send = handler;
      return () => void order.push("stop");
    }),
    gone: vi.fn(() => {
      order.push("ask");
      return new Promise<boolean>((resolve) => (answer = resolve));
    }),
  };
  return { deps, order, send: (up: boolean) => send(up), answer: (gone: boolean) => answer(gone) };
}
const settled = () => vi.advanceTimersByTimeAsync(0);

test("a network that was gone before Kyra listened is asked for, after listening", async () => {
  const { deps, order, answer, send } = source();
  const told: boolean[] = [];
  const stop = followNetwork(deps, (up) => told.push(up));
  await settled();
  answer(true);
  await settled();
  send(true);
  expect(told).toEqual([false, true]);
  stop();
  await settled();
  expect(order).toEqual(["listen", "ask", "stop"]);
});

test("an answer that comes after newer news is not told", async () => {
  const { deps, answer, send } = source();
  const told: boolean[] = [];
  followNetwork(deps, (up) => told.push(up));
  await settled();
  send(true);
  answer(true);
  await settled();
  expect(told).toEqual([true]);
});

test("an answer is not told after it stops, nor that there is a network", async () => {
  const told: boolean[] = [];
  for (const [gone, stops] of [[true, true], [false, false]]) {
    const { deps, answer } = source();
    const stop = followNetwork(deps, (up) => told.push(up));
    await settled();
    if (stops) stop();
    answer(gone);
    await settled();
  }
  expect(told).toEqual([]);
});

test("when it cannot listen it does not ask: nothing would tell of the return", async () => {
  const error = vi.spyOn(console, "error").mockImplementation(() => {});
  const { deps } = source();
  deps.listen.mockRejectedValue(new Error("no events"));
  followNetwork(deps, () => {})();
  await settled();
  expect(deps.gone).not.toHaveBeenCalled();
  expect(error).toHaveBeenCalledTimes(1);
  error.mockRestore();
});

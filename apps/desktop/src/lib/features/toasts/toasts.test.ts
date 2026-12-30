import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createToasts, MAX_TOASTS, TOAST_MS, type Toast } from "./toasts";

let changes: Toast[][];
const make = () =>
  createToasts({
    setTimer: (fn, ms) => setTimeout(fn, ms),
    clearTimer: (handle) => clearTimeout(handle as ReturnType<typeof setTimeout>),
    onChange: (list) => changes.push(list),
  });

describe("toasts", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    changes = [];
  });
  afterEach(() => vi.useRealTimers());

  it("a toast expires at 6 s exactly once", () => {
    const toasts = make();
    toasts.push("Folder not found: /x");
    expect(TOAST_MS).toBe(6000);
    vi.advanceTimersByTime(TOAST_MS - 1);
    expect(toasts.list()).toHaveLength(1);
    vi.advanceTimersByTime(1);
    expect(toasts.list()).toHaveLength(0);
    const changesAtExpiry = changes.length;
    vi.advanceTimersByTime(TOAST_MS * 3);
    expect(changes.length).toBe(changesAtExpiry);
    expect(changes.filter((list) => list.length === 0)).toHaveLength(1);
  });

  it("a sticky toast stays until it is dismissed, hover or not", () => {
    const toasts = make();
    const id = toasts.push("Kyra's session service restarted.", { sticky: true });
    vi.advanceTimersByTime(TOAST_MS * 10);
    toasts.hover(id, true);
    toasts.hover(id, false);
    vi.advanceTimersByTime(TOAST_MS * 10);
    expect(toasts.list()).toHaveLength(1);
    toasts.dismiss(id);
    expect(toasts.list()).toHaveLength(0);
  });

  it("hovering pauses the expiry; leaving gives it the full 6 s again", () => {
    const toasts = make();
    const id = toasts.push("a");
    vi.advanceTimersByTime(5000);
    toasts.hover(id, true);
    vi.advanceTimersByTime(TOAST_MS * 2);
    expect(toasts.list()).toHaveLength(1);
    toasts.hover(id, false);
    vi.advanceTimersByTime(TOAST_MS - 1);
    expect(toasts.list()).toHaveLength(1);
    vi.advanceTimersByTime(1);
    expect(toasts.list()).toHaveLength(0);
  });

  it("a fourth toast drops the oldest, so at most 3 are shown", () => {
    const toasts = make();
    for (const message of ["one", "two", "three", "four"]) toasts.push(message);
    expect(MAX_TOASTS).toBe(3);
    expect(toasts.list().map((t) => t.message)).toEqual(["two", "three", "four"]);
    vi.advanceTimersByTime(TOAST_MS);
    expect(toasts.list()).toHaveLength(0);
    expect(changes.filter((list) => list.length === 0)).toHaveLength(1);
  });

  it("the × removes exactly that toast, and its timer no longer fires", () => {
    const toasts = make();
    const first = toasts.push("one");
    toasts.push("two");
    toasts.dismiss(first);
    expect(toasts.list().map((t) => t.message)).toEqual(["two"]);
    const before = changes.length;
    toasts.dismiss(first);
    expect(changes.length).toBe(before);
    vi.advanceTimersByTime(TOAST_MS);
    expect(toasts.list()).toHaveLength(0);
  });

  it("each toast gets its own id, even for the same message", () => {
    const toasts = make();
    toasts.push("same");
    toasts.push("same");
    expect(new Set(toasts.list().map((t) => t.id)).size).toBe(2);
  });

  it("a plain toast keeps its 6 s and the limit of 3 next to one with an action", () => {
    const toasts = make();
    const run = () => {};
    toasts.push("notice", { sticky: true, action: { label: "Do it", run } });
    expect(toasts.list()[0].action).toEqual({ label: "Do it", run });
    toasts.push("plain");
    expect(toasts.list()[1]).toEqual({ id: 2, message: "plain" });
    vi.advanceTimersByTime(TOAST_MS - 1);
    expect(toasts.list()).toHaveLength(2);
    vi.advanceTimersByTime(1);
    expect(toasts.list().map((t) => t.message)).toEqual(["notice"]);
    for (const message of ["one", "two", "three"]) toasts.push(message);
    expect(toasts.list().map((t) => t.message)).toEqual(["notice", "two", "three"]);
  });

  it("a toast with an action survives three plain ones: the oldest without one leaves", () => {
    const toasts = make();
    toasts.push("notice", { sticky: true, action: { label: "Do it", run() {} } });
    for (const message of ["one", "two", "three"]) toasts.push(message);
    expect(toasts.list().map((t) => t.message)).toEqual(["notice", "two", "three"]);
    vi.advanceTimersByTime(TOAST_MS);
    expect(toasts.list().map((t) => t.message)).toEqual(["notice"]);
  });

  it("when all three have an action, a fourth still shows and the oldest leaves", () => {
    const toasts = make();
    const action = { label: "Do it", run() {} };
    for (const message of ["a", "b", "c"]) toasts.push(message, { sticky: true, action });
    toasts.push("plain");
    expect(toasts.list().map((t) => t.message)).toEqual(["b", "c", "plain"]);
    toasts.push("d", { sticky: true, action });
    expect(toasts.list().map((t) => t.message)).toEqual(["b", "c", "d"]);
  });

  it("an action can be shown busy and free again, without moving its toast", () => {
    const toasts = make();
    const run = () => {};
    const id = toasts.push("notice", { sticky: true, action: { label: "Do it", run } });
    toasts.push("plain");
    toasts.busy(id, true);
    expect(toasts.list()[0].action).toEqual({ label: "Do it", run, disabled: true });
    expect(changes.at(-1)).toBe(toasts.list());
    toasts.busy(id, false);
    expect(toasts.list()[0].action?.disabled).toBe(false);
    const before = changes.length;
    toasts.busy(toasts.list()[1].id, true);
    toasts.busy(99, true);
    expect(changes.length).toBe(before);
  });

  it("a sticky toast is not the one that leaves while another would go by itself", () => {
    const toasts = make();
    toasts.push("stays", { sticky: true });
    for (const message of ["a", "b", "c"]) toasts.push(message);
    expect(toasts.list().map((t) => t.message)).toEqual(["stays", "b", "c"]);
  });
});

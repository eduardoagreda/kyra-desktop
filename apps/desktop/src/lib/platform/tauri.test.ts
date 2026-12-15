import { beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.fn();
const listeners = new Map<string, () => void>();
vi.mock("@tauri-apps/api/core", () => ({ invoke, Channel: class {} }));
vi.mock("@tauri-apps/api/event", () => ({
  listen: async (event: string, handler: () => void) => {
    listeners.set(event, handler);
    return () => listeners.delete(event);
  },
}));

const { CLOSE_VIEW_EVENT, onCloseView } = await import("./tauri");

describe("onCloseView", () => {
  beforeEach(() => {
    invoke.mockClear();
    listeners.clear();
  });

  it("listens to the menu's close event and sends no command of its own", async () => {
    let closes = 0;
    await onCloseView(() => closes++);
    listeners.get(CLOSE_VIEW_EVENT)!();
    listeners.get(CLOSE_VIEW_EVENT)!();
    expect(CLOSE_VIEW_EVENT).toBe("close-view");
    expect(closes).toBe(2);
    expect(invoke).toHaveBeenCalledTimes(0);
  });

  it("stops listening when the returned function runs", async () => {
    const stop = await onCloseView(() => {});
    stop();
    expect(listeners.size).toBe(0);
  });
});

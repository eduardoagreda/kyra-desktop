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

const { CLOSE_VIEW_EVENT, CommandRefused, folderSuggestions, onCloseView, sessionCreate } = await import("./tauri");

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

describe("call", () => {
  it("a refusal from the backend rejects with only its human message", async () => {
    invoke.mockRejectedValueOnce({ code: "bad_cwd", message: "Folder not found: /Users/x/tmp" });
    const spec = { command: ["/bin/zsh"], cwd: "tmp", env: {}, cols: 80, rows: 24 };
    const error = await sessionCreate(spec).catch((e: unknown) => e);
    expect(error).toBeInstanceOf(CommandRefused);
    expect((error as Error).message).toBe("Folder not found: /Users/x/tmp");
  });
});

describe("folderSuggestions", () => {
  it("asks the folder_suggestions command with the typed text", async () => {
    invoke.mockClear();
    invoke.mockResolvedValueOnce(["~/Documents/Simplit/"]);
    expect(await folderSuggestions("~/Documents/Si")).toEqual(["~/Documents/Simplit/"]);
    expect(invoke).toHaveBeenCalledTimes(1);
    expect(invoke).toHaveBeenCalledWith("folder_suggestions", { input: "~/Documents/Si" });
  });
});

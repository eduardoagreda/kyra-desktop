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

const {
  CLOSE_VIEW_EVENT,
  NEW_TERMINAL_EVENT,
  FOCUS_FOLDER_EVENT,
  DAEMON_RESTARTED_EVENT,
  CommandRefused,
  QUIT_REQUESTED_EVENT,
  agentStop,
  folderSuggestions,
  onCloseView,
  onNewTerminal,
  onFocusFolder,
  onDaemonRestarted,
  onQuitRequested,
  preferencesSave,
  sessionCreate,
} = await import("./tauri");

describe("quit wiring", () => {
  beforeEach(() => {
    invoke.mockClear();
    listeners.clear();
  });

  it("Cmd+Q arrives as the menu's quit-requested event and sends no command of its own", async () => {
    let asked = 0;
    await onQuitRequested(() => asked++);
    listeners.get(QUIT_REQUESTED_EVENT)!();
    expect(QUIT_REQUESTED_EVENT).toBe("quit-requested");
    expect(asked).toBe(1);
    expect(invoke).toHaveBeenCalledTimes(0);
  });

  it("the agent and preference commands carry their arguments by the backend's names", async () => {
    invoke.mockResolvedValue(undefined);
    await agentStop("s1");
    await preferencesSave({ confirmQuit: false, stopAgents: true });
    expect(invoke.mock.calls).toEqual([
      ["agent_stop", { id: "s1" }],
      ["preferences_save", { preferences: { confirmQuit: false, stopAgents: true } }],
    ]);
  });
});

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

describe("onNewTerminal", () => {
  beforeEach(() => {
    invoke.mockClear();
    listeners.clear();
  });

  it("listens to the menu's new-terminal event and sends no command of its own", async () => {
    let asks = 0;
    const stop = await onNewTerminal(() => asks++);
    listeners.get(NEW_TERMINAL_EVENT)!();
    expect(NEW_TERMINAL_EVENT).toBe("new-terminal");
    expect(asks).toBe(1);
    expect(invoke).toHaveBeenCalledTimes(0);
    stop();
    expect(listeners.size).toBe(0);
  });
});

describe("onFocusFolder", () => {
  beforeEach(() => {
    invoke.mockClear();
    listeners.clear();
  });

  it("listens to the menu's focus-folder event and sends no command of its own", async () => {
    let asks = 0;
    const stop = await onFocusFolder(() => asks++);
    listeners.get(FOCUS_FOLDER_EVENT)!();
    expect(FOCUS_FOLDER_EVENT).toBe("focus-folder");
    expect(asks).toBe(1);
    expect(invoke).toHaveBeenCalledTimes(0);
    stop();
    expect(listeners.size).toBe(0);
  });
});

describe("onDaemonRestarted", () => {
  beforeEach(() => {
    invoke.mockClear();
    listeners.clear();
  });

  it("listens to the backend's restart event and sends no command of its own", async () => {
    let restarts = 0;
    const stop = await onDaemonRestarted(() => restarts++);
    listeners.get(DAEMON_RESTARTED_EVENT)!();
    expect(DAEMON_RESTARTED_EVENT).toBe("daemon-restarted");
    expect(restarts).toBe(1);
    expect(invoke).toHaveBeenCalledTimes(0);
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

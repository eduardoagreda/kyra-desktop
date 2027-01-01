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

/** The handler the window was given for its close. */
let closing: (event: { preventDefault(): void }) => void;
vi.mock("@tauri-apps/api/window", () => ({
  Effect: {},
  EffectState: {},
  getCurrentWindow: () => ({
    onCloseRequested: async (handler: typeof closing) => {
      closing = handler;
      return () => {};
    },
  }),
}));

const {
  gitBashInstall,
  onCloseRequested,
  shellFound,
  CLOSE_VIEW_EVENT,
  NEW_TERMINAL_EVENT,
  FOCUS_FOLDER_EVENT,
  DAEMON_RESTARTED_EVENT,
  NETWORK_EVENT,
  networkGone,
  onNetwork,
  CommandRefused,
  OPEN_SETTINGS_EVENT,
  QUIT_REQUESTED_EVENT,
  TOGGLE_REVIEW_EVENT,
  agentStop,
  folderSuggestions,
  onCloseView,
  onNewTerminal,
  onFocusFolder,
  onDaemonRestarted,
  onOpenSettings,
  onQuitRequested,
  onToggleReview,
  preferencesSave,
  reviewChanges,
  reviewInMain,
  docFind,
  docImage,
  docRead,
  reviewDoc,
  reviewDocs,
  reviewFile,
  reviewRepos,
  reviewUnwatch,
  reviewWatch,
  serviceRestart,
  serviceVersion,
  sessionCreate,
  updateCheck,
  updateIdentity,
  worktreeMemoryLoad,
  worktreeMemorySave,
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
    const preferences = {
      confirmQuit: false,
      stopAgents: true,
      reviewLayout: "one-at-a-time" as const,
      docsShare: 0.5,
      terminalStripPx: 200,
      docTree: "beside" as const,
      laneShows: "line" as const,
      windowOpacity: 70,
      seenVersion: "0.2.0",
      language: "es" as const,
      checkUpdates: false,
      prereleases: true,
      announcedVersion: "0.3.0",
      saveRequest: null,
      shell: "powershell" as const,
      gitBashSkipped: true,
    };
    await preferencesSave(preferences);
    expect(invoke.mock.calls).toEqual([
      ["agent_stop", { id: "s1" }],
      ["preferences_save", { preferences }],
    ]);
  });
});

describe("onOpenSettings", () => {
  beforeEach(() => {
    invoke.mockClear();
    listeners.clear();
  });

  it("listens to the menu's open-settings event and sends no command of its own", async () => {
    let opened = 0;
    await onOpenSettings(() => opened++);
    listeners.get(OPEN_SETTINGS_EVENT)!();
    expect(OPEN_SETTINGS_EVENT).toBe("open-settings");
    expect(opened).toBe(1);
    expect(invoke).toHaveBeenCalledTimes(0);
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

describe("onToggleReview", () => {
  beforeEach(() => {
    invoke.mockClear();
    listeners.clear();
  });

  it("listens to the menu's toggle-review event and sends no command of its own", async () => {
    let toggles = 0;
    const stop = await onToggleReview(() => toggles++);
    listeners.get(TOGGLE_REVIEW_EVENT)!();
    expect(TOGGLE_REVIEW_EVENT).toBe("toggle-review");
    expect(toggles).toBe(1);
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
    invoke.mockResolvedValueOnce(["~/Documents/Sites/"]);
    expect(await folderSuggestions("~/Documents/Si")).toEqual(["~/Documents/Sites/"]);
    expect(invoke).toHaveBeenCalledTimes(1);
    expect(invoke).toHaveBeenCalledWith("folder_suggestions", { input: "~/Documents/Si" });
  });
});

describe("review commands", () => {
  type Call = [string, { root: string; channel: { onmessage: (message: null) => void } }];
  const channelOf = (call: number) => (invoke.mock.calls[call] as Call)[1].channel;

  beforeEach(() => {
    invoke.mockReset();
    invoke.mockResolvedValue(undefined);
  });

  it("carry their arguments by the backend's names", async () => {
    await reviewRepos(["/r", "/s"]);
    await reviewChanges("/r", false);
    await reviewChanges("/r", true);
    await reviewInMain("/r");
    await reviewFile("/r", "HEAD", "b.ts", "a.ts");
    await reviewFile("/r", "HEAD", "b.ts", null);
    await reviewDocs("/r");
    await reviewDoc("/r", "odd/a.md", "main");
    await docFind("/r", ["a.md"]);
    await docRead("/r/a.md", "1:2");
    await docImage("/r/a.md", "x.png");
    await reviewUnwatch();
    expect(invoke.mock.calls).toEqual([
      ["review_repos", { folders: ["/r", "/s"] }],
      ["review_changes", { root: "/r", whole: false }],
      ["review_changes", { root: "/r", whole: true }],
      ["review_in_main", { root: "/r" }],
      ["review_file", { root: "/r", base: "HEAD", path: "b.ts", oldPath: "a.ts" }],
      ["review_file", { root: "/r", base: "HEAD", path: "b.ts", oldPath: null }],
      ["review_docs", { root: "/r" }],
      ["review_doc", { root: "/r", path: "odd/a.md", source: "main" }],
      ["review_find_docs", { folder: "/r", written: ["a.md"] }],
      ["review_read_doc", { path: "/r/a.md", seen: "1:2" }],
      ["review_loose_image", { path: "/r/a.md", href: "x.png" }],
      ["review_unwatch", undefined],
    ]);
  });

  it("the memory of worktrees is loaded with no arguments and saved as `memory`", async () => {
    const memory = { known: { "/r": ["/r"] }, choices: { l1: { "/r": { root: "/r", by: "author" as const } } } };
    invoke.mockResolvedValueOnce(memory);
    expect(await worktreeMemoryLoad()).toEqual(memory);
    await worktreeMemorySave(memory);
    expect(invoke.mock.calls).toEqual([["worktree_memory_load", undefined], ["worktree_memory_save", { memory }]]);
  });

  it("a watch calls back on every message, until another one or its end", async () => {
    const heard: string[] = [];
    await reviewWatch("/r", () => heard.push("r"));
    expect(invoke.mock.calls).toEqual([["review_watch", { root: "/r", channel: channelOf(0) }]]);
    channelOf(0).onmessage(null);
    channelOf(0).onmessage(null);
    const second = reviewWatch("/s", () => heard.push("s"));
    channelOf(0).onmessage(null);
    await second;
    channelOf(1).onmessage(null);
    const end = reviewUnwatch();
    channelOf(1).onmessage(null);
    await end;
    expect(heard).toEqual(["r", "r", "s"]);
  });

  it("watching and unwatching reach the backend one at a time and in order, also after a failure", async () => {
    let fail = (_: string) => {};
    invoke.mockReturnValueOnce(new Promise((_, reject) => (fail = reject)));
    const first = reviewWatch("/r", () => {}).catch((error: Error) => error.message);
    const last = reviewUnwatch();
    await new Promise((resolve) => setTimeout(resolve));
    expect(invoke).toHaveBeenCalledTimes(1);
    fail("no");
    expect(await first).toBe("review_watch: no");
    await last;
    expect(invoke.mock.calls.map(([command]) => command)).toEqual(["review_watch", "review_unwatch"]);
  });
});

describe("the session service", () => {
  beforeEach(() => invoke.mockClear());

  it("asks for its version and its restart by the command names", async () => {
    await serviceVersion();
    await serviceRestart();
    expect(invoke.mock.calls.map(([command]) => command)).toEqual(["service_version", "service_restart"]);
  });
});

describe("update wiring", () => {
  it("asks update_check, saying whether the person asked", async () => {
    invoke.mockReset().mockResolvedValue(null);
    await expect(updateCheck(true)).resolves.toBeNull();
    await updateCheck(false);
    expect(invoke.mock.calls).toEqual([
      ["update_check", { force: true }],
      ["update_check", { force: false }],
    ]);
  });

  it("asks update_identity what will sign the next version", async () => {
    invoke.mockReset().mockResolvedValue("new");
    await expect(updateIdentity()).resolves.toBe("new");
    expect(invoke.mock.calls.map(([command]) => command)).toEqual(["update_identity"]);
  });
});

describe("the network", () => {
  it("is told by the backend's event until it is stopped", async () => {
    listeners.clear();
    const told: boolean[] = [];
    const stop = await onNetwork((up) => told.push(up));
    const send = listeners.get(NETWORK_EVENT)! as (event: { payload: boolean }) => void;
    send({ payload: false });
    send({ payload: true });
    expect(NETWORK_EVENT).toBe("network");
    expect(told).toEqual([false, true]);
    stop();
    expect(listeners.size).toBe(0);
  });

  it("can be asked for", async () => {
    invoke.mockClear();
    await networkGone();
    expect(invoke.mock.calls[0][0]).toBe("network_gone");
  });
});

describe("Git Bash and the window's close", () => {
  beforeEach(() => invoke.mockClear());

  it("asks whether Git Bash is there", async () => {
    await shellFound();
    expect(invoke.mock.calls.map(([command]) => command)).toEqual(["shell_found"]);
  });

  it("installs it, and hands on each step the backend tells", async () => {
    const steps: unknown[] = [];
    await gitBashInstall((step) => steps.push(step));
    const [command, args] = invoke.mock.calls[0] as [string, { channel: { onmessage(step: unknown): void } }];
    expect(command).toBe("git_bash_install");
    args.channel.onmessage({ state: "looking" });
    expect(steps).toEqual([{ state: "looking" }]);
  });

  it("holds the window's close back, then tells", async () => {
    const done: string[] = [];
    await onCloseRequested(() => done.push("told"));
    closing({ preventDefault: () => done.push("held") });
    expect(done).toEqual(["held", "told"]);
  });
});

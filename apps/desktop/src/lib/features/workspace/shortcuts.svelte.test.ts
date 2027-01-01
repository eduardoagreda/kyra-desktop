// @vitest-environment happy-dom
// The window's shortcuts on Windows, where the page takes the menu's keys itself.
import { flushSync, mount, unmount } from "svelte";
import { afterEach, describe, expect, it, vi } from "vitest";
import { DEFAULT_PREFERENCES } from "../../platform/preferences";
import * as tauri from "../../platform/tauri";
import Workspace from "./Workspace.svelte";

vi.mock("../../platform/tauri", async (original) => {
  const real = await original<Record<string, unknown>>();
  const unanswered = () => new Promise(() => {});
  return Object.fromEntries(Object.entries(real).map(([name, value]) => [name, typeof value === "function" ? vi.fn(unanswered) : value]));
});
// xterm draws on a canvas, which this page does not have.
vi.mock("../terminal/Terminal.svelte", () => ({ default: () => {} }));
// There is no window to see through here.
vi.mock("../../platform/glass", async (original) => ({ ...(await original<object>()), applyGlass: async () => {} }));

const AGENTS = {
  windows: "Mozilla/5.0 (Windows NT 10.0; Win64; x64)",
  linux: "Mozilla/5.0 (X11; Linux x86_64)",
  macos: "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)",
};

let app: Record<string, unknown> | undefined;
afterEach(() => {
  if (app) unmount(app);
  app = undefined;
  document.body.innerHTML = "";
  vi.restoreAllMocks();
  vi.clearAllMocks();
});

/** The window with one terminal, once it listed it. */
async function opened(system: keyof typeof AGENTS) {
  vi.spyOn(navigator, "userAgent", "get").mockReturnValue(AGENTS[system]);
  vi.mocked(tauri.appDefaults).mockResolvedValue({ shell: "the-shell", home: "/tmp" });
  vi.mocked(tauri.preferencesLoad).mockResolvedValue(DEFAULT_PREFERENCES);
  vi.mocked(tauri.sessionRestore).mockResolvedValue([
    { id: "a", command: ["sh"], cwd: "/tmp/repo", created_at: "2026-12-30T00:00:00Z", status: "Running" },
  ]);
  vi.mocked(tauri.lostSessions).mockResolvedValue([]);
  vi.mocked(tauri.sessionList).mockResolvedValue([]);
  vi.mocked(tauri.agentSummary).mockResolvedValue([]);
  app = mount(Workspace, { target: document.body });
  await vi.waitFor(() => expect(document.body.textContent).toContain("repo"));
  flushSync();
}

function press(key: string, shiftKey = false, repeat = false) {
  const event = new KeyboardEvent("keydown", { key, shiftKey, repeat, ctrlKey: true, bubbles: true, cancelable: true });
  const reached = vi.fn();
  // Where the terminal's input is: under the window, which takes the key first.
  const target = document.body.appendChild(document.createElement("textarea"));
  target.addEventListener("keydown", reached);
  target.dispatchEvent(event);
  target.remove();
  flushSync();
  return { taken: event.defaultPrevented && reached.mock.calls.length === 0 };
}

const settled = () => new Promise((done) => setTimeout(done, 0));

describe("on Windows", () => {
  it("Ctrl+T opens a terminal", async () => {
    await opened("windows");
    expect(press("t").taken).toBe(true);
    await vi.waitFor(() => expect(tauri.sessionCreate).toHaveBeenCalledOnce());
  });

  it("Ctrl+, opens Settings", async () => {
    await opened("windows");
    expect(press(",").taken).toBe(true);
    expect(document.querySelector('[role="dialog"]')).not.toBeNull();
  });

  it("Ctrl+Q asks to quit", async () => {
    await opened("windows");
    expect(press("q").taken).toBe(true);
    await vi.waitFor(() => expect(document.querySelector('[role="alertdialog"], [role="dialog"]')).not.toBeNull());
    expect(tauri.appQuit).not.toHaveBeenCalled();
  });

  it("Ctrl+Shift+W closes the shown terminal", async () => {
    await opened("windows");
    expect(press("W", true).taken).toBe(true);
    await vi.waitFor(() => expect(tauri.sessionKill).toHaveBeenCalledWith("a"));
  });

  it("Ctrl+Shift+L goes to the folder", async () => {
    await opened("windows");
    expect(press("L", true).taken).toBe(true);
    expect(document.activeElement?.tagName).toBe("INPUT");
  });

  it("a shortcut held acts once, and its repeats reach neither the terminal nor the webview", async () => {
    await opened("windows");
    const held = [["t", false], [",", false], ["q", false], ["W", true], ["L", true]] as const;
    for (const [key, shift] of held) expect(press(key, shift, true).taken).toBe(true);
    await settled();
    expect(tauri.sessionCreate).not.toHaveBeenCalled();
    expect(tauri.sessionKill).not.toHaveBeenCalled();
    expect(document.querySelector('[role="dialog"], [role="alertdialog"]')).toBeNull();
    expect(document.activeElement?.tagName).not.toBe("INPUT");
  });

  it("Ctrl+W, Ctrl+L, Ctrl+D and Ctrl+C are the program's", async () => {
    await opened("windows");
    for (const letter of ["w", "l", "d", "c"]) expect(press(letter).taken).toBe(false);
    await settled();
    expect(tauri.sessionKill).not.toHaveBeenCalled();
  });
});

describe.each(["linux", "macos"] as const)("on %s", (system) => {
  it("the page takes none of the menu's keys", async () => {
    await opened(system);
    for (const [key, shift] of [["t", false], [",", false], ["q", false], ["W", true], ["L", true]] as const)
      expect(press(key, shift).taken).toBe(false);
    await settled();
    expect(tauri.sessionCreate).not.toHaveBeenCalled();
    expect(tauri.sessionKill).not.toHaveBeenCalled();
    expect(document.querySelector('[role="dialog"]')).toBeNull();
  });
});

describe("Ctrl+Z", () => {
  function pressed(markup: string) {
    const asked = (document.execCommand = vi.fn(() => true));
    const host = document.body.appendChild(document.createElement("div"));
    host.innerHTML = markup;
    const event = new KeyboardEvent("keydown", { key: "z", ctrlKey: true, bubbles: true, cancelable: true });
    host.querySelector("input, textarea")!.dispatchEvent(event);
    host.remove();
    return { asked: asked.mock.calls, taken: event.defaultPrevented };
  }
  const undone = { asked: [["undo"]], taken: true };
  const left = { asked: [], taken: false };

  it("undoes in a text field of Linux, and is the program's in a terminal", async () => {
    await opened("linux");
    for (const field of ["<textarea></textarea>", "<input>", '<input type="text">', '<input type="search">'])
      expect(pressed(field)).toEqual(undone);
    expect(pressed('<div class="xterm"><textarea></textarea></div>')).toEqual(left);
  });

  it("is left alone where there is no text to undo", async () => {
    await opened("linux");
    for (const type of ["checkbox", "radio", "range", "button"]) expect(pressed(`<input type="${type}">`)).toEqual(left);
  });

  it.each(["windows", "macos"] as const)("is the webview's own on %s", async (system) => {
    await opened(system);
    expect(pressed("<textarea></textarea>")).toEqual(left);
  });
});

describe("a choice of Settings that could not be saved", () => {
  it("goes with the next one that is saved", async () => {
    await opened("windows");
    vi.mocked(tauri.preferencesSave).mockRejectedValueOnce(new Error("disk")).mockResolvedValue(undefined);
    press(",");
    const choose = (name: string, at: number) => {
      document.querySelectorAll<HTMLInputElement>(`input[name="${name}"]`)[at].click();
      flushSync();
    };
    choose("shell", 1);
    await vi.waitFor(() => expect(document.body.textContent).toContain("disk"));
    choose("language", 1);
    await vi.waitFor(() => expect(tauri.preferencesSave).toHaveBeenCalledTimes(2));
    expect(vi.mocked(tauri.preferencesSave).mock.lastCall![0]).toMatchObject({ shell: "powershell", language: "en" });
  });
});

describe("the webview's menu of the right click, which offers to reload and to print", () => {
  function prevented(markup: string) {
    const host = document.body.appendChild(document.createElement("div"));
    host.innerHTML = markup;
    const event = new MouseEvent("contextmenu", { bubbles: true, cancelable: true });
    host.querySelector("[data-at]")!.dispatchEvent(event);
    host.remove();
    return event.defaultPrevented;
  }
  const elsewhere = ["<div data-at></div>", '<input type="checkbox" data-at>', "<button data-at>x</button>"];
  const kept = [
    "<input data-at>",
    "<textarea data-at></textarea>",
    '<div class="xterm"><textarea data-at></textarea></div>',
    '<div class="xterm"><div data-at></div></div>',
  ];

  it.each(["windows", "linux"] as const)("opens only in a text field and in a terminal, on %s", async (system) => {
    await opened(system);
    expect(elsewhere.map(prevented)).toEqual(elsewhere.map(() => true));
    expect(kept.map(prevented)).toEqual(kept.map(() => false));
  });

  /** A right click at a point, with text selected from (10, 10) to (50, 20). */
  function preventedAt(x: number, y: number, collapsed = false) {
    const range = { getClientRects: () => [{ left: 10, right: 50, top: 10, bottom: 20 }] };
    const selection = { isCollapsed: collapsed, rangeCount: 1, getRangeAt: () => range };
    vi.spyOn(window, "getSelection").mockReturnValue(selection as unknown as Selection);
    const at = document.body.appendChild(document.createElement("p"));
    const event = new MouseEvent("contextmenu", { clientX: x, clientY: y, bubbles: true, cancelable: true });
    at.dispatchEvent(event);
    at.remove();
    return event.defaultPrevented;
  }

  it("opens on selected text of Linux, for its Copy", async () => {
    await opened("linux");
    expect(preventedAt(30, 15)).toBe(false);
    // Off the selection, and with nothing selected.
    expect([preventedAt(80, 15), preventedAt(30, 40), preventedAt(30, 15, true)]).toEqual([true, true, true]);
  });

  /** As above, and the webview says that `under` is the text at the point: a selection scrolled out of view keeps its
   * rectangles over what is drawn there instead. */
  function preventedOver(under: Node) {
    const chosen = document.createTextNode("chosen");
    const range = {
      getClientRects: () => [{ left: 10, right: 50, top: 10, bottom: 20 }],
      isPointInRange: (node: Node) => node === chosen,
    };
    const selection = { isCollapsed: false, rangeCount: 1, getRangeAt: () => range };
    vi.spyOn(window, "getSelection").mockReturnValue(selection as unknown as Selection);
    const caret = vi.fn(() => ({ startContainer: under === document ? chosen : under, startOffset: 0 }));
    Object.assign(document, { caretRangeFromPoint: caret });
    const at = document.body.appendChild(document.createElement("p"));
    const event = new MouseEvent("contextmenu", { clientX: 30, clientY: 15, bubbles: true, cancelable: true });
    at.dispatchEvent(event);
    at.remove();
    delete (document as { caretRangeFromPoint?: unknown }).caretRangeFromPoint;
    expect(caret).toHaveBeenCalledWith(30, 15);
    return event.defaultPrevented;
  }

  it("asks on Linux that the text under the point is selected too, not its rectangles alone", async () => {
    await opened("linux");
    // `document` stands here for the selected text itself.
    expect(preventedOver(document)).toBe(false);
    expect(preventedOver(document.body)).toBe(true);
  });

  it("stays closed on selected text of Windows", async () => {
    await opened("windows");
    expect(preventedAt(30, 15)).toBe(true);
  });

  it("opens anywhere on macOS, as it did", async () => {
    await opened("macos");
    expect([...elsewhere, ...kept].map(prevented)).toEqual([...elsewhere, ...kept].map(() => false));
  });
});

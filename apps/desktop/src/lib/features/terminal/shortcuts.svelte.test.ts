// @vitest-environment happy-dom
// Ctrl+C and Ctrl+V in a terminal, with the real xterm: what reaches the program and what the clipboard gets.
import type { Terminal as Xterm } from "@xterm/xterm";
import { flushSync, mount, unmount } from "svelte";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { AttachEvent } from "../../platform/protocol";
import { windowsShortcut } from "../../platform/shortcuts";
import * as tauri from "../../platform/tauri";
import Terminal from "./Terminal.svelte";

const given = vi.hoisted(() => ({ term: null as unknown }));
vi.mock("@xterm/xterm", async (original) => {
  const real = await original<typeof import("@xterm/xterm")>();
  return {
    ...real,
    Terminal: class extends real.Terminal {
      constructor(options: ConstructorParameters<typeof real.Terminal>[0]) {
        super(options);
        given.term = this;
      }
    },
  };
});
vi.mock("./widths", async (original) => ({ ...(await original<object>()), useShellWidths: () => {} }));
vi.mock("./letters", () => ({ measureLettersExactly: () => {} }));
// The ruler beside the scrollbar is a canvas, which happy-dom does not draw.
vi.mock("../../platform/theme", async (original) => ({ ...(await original<object>()), terminalScrollbar: {} }));
// Nothing the terminal asks the app for is answered unless a test says so.
vi.mock("../../platform/tauri", async (original) => {
  const real = await original<Record<string, unknown>>();
  const unanswered = () => new Promise(() => {});
  return Object.fromEntries(Object.entries(real).map(([name, value]) => [name, typeof value === "function" ? vi.fn(unanswered) : value]));
});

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

const written = (text: string) => new Promise<void>((done) => (given.term as Xterm).write(text, done));
const sent = () => vi.mocked(tauri.sessionWrite).mock.calls.map(([, bytes]) => new TextDecoder().decode(bytes));
const settled = () => new Promise((done) => setTimeout(done, 0));

/** A terminal on that system holding `ls -la`: restoring until `attached`, which ends its replay. */
async function opened(system: keyof typeof AGENTS) {
  vi.spyOn(navigator, "userAgent", "get").mockReturnValue(AGENTS[system]);
  const clipboard: string[] = [];
  let emit = (_: AttachEvent) => {};
  vi.mocked(tauri.sessionAttach).mockImplementation(async (_, onEvent) => void (emit = onEvent));
  vi.mocked(tauri.sessionWrite).mockResolvedValue(undefined);
  vi.mocked(tauri.sessionResize).mockResolvedValue(undefined);
  vi.mocked(tauri.sessionDetach).mockResolvedValue(undefined);
  app = mount(Terminal, {
    target: document.body,
    props: { sessionId: "a", exited: false, onExited: () => {}, folder: "/tmp", onOpenDoc: () => {} },
  });
  flushSync();
  const term = given.term as Xterm;
  // happy-dom has no clipboard: as a webview does, the command tells who has the focus, and xterm fills it.
  document.execCommand = vi.fn((command: string) => {
    const data = { setData: (_: string, text: string) => void clipboard.push(text) };
    const event = Object.assign(new Event(command, { bubbles: true, cancelable: true }), { clipboardData: data });
    term.textarea!.dispatchEvent(event);
    return true;
  });
  await written("ls -la");
  const press = (key: string, shiftKey = false, more: KeyboardEventInit = {}) => {
    const keyCode = key.toUpperCase().charCodeAt(0);
    const event = new KeyboardEvent("keydown", { key, keyCode, shiftKey, ctrlKey: true, bubbles: true, cancelable: true, ...more });
    term.textarea!.dispatchEvent(event);
    return event;
  };
  const attached = async () => {
    emit({ event: "Message", data: { ReplayEnd: { id: "a" } } });
    await written("");
    await settled();
  };
  const paste = (text: string) => {
    const data = { getData: () => text };
    term.textarea!.dispatchEvent(Object.assign(new Event("paste", { bubbles: true, cancelable: true }), { clipboardData: data }));
  };
  return { term, press, attached, paste, clipboard };
}

describe.each(["windows", "linux"] as const)("Ctrl+C in a terminal of %s", (system) => {
  for (const restoring of [true, false]) {
    const when = restoring ? "while it is restoring" : "once attached";

    it(`copies what is selected, clears it and sends nothing, ${when}`, async () => {
      const terminal = await opened(system);
      if (!restoring) await terminal.attached();
      terminal.term.select(0, 0, 6);
      const event = terminal.press("c");
      await settled();
      expect(terminal.clipboard).toEqual(["ls -la"]);
      expect(terminal.term.hasSelection()).toBe(false);
      expect(event.defaultPrevented).toBe(true);
      expect(sent()).toEqual([]);
    });

    it(`reaches the program with nothing selected, ${when}`, async () => {
      const terminal = await opened(system);
      if (!restoring) await terminal.attached();
      terminal.press("c");
      await settled();
      expect(sent()).toEqual(["\x03"]);
      expect(terminal.clipboard).toEqual([]);
    });
  }

  it("swallows the repeats of a press that copied, until the key is released", async () => {
    const terminal = await opened(system);
    await terminal.attached();
    terminal.term.select(0, 0, 6);
    terminal.press("c");
    const repeats = [terminal.press("c", false, { repeat: true }), terminal.press("c", false, { repeat: true })];
    // Ctrl let go first: the C still held writes nothing either.
    repeats.push(terminal.press("c", false, { repeat: true, ctrlKey: false }));
    await settled();
    expect(sent()).toEqual([]);
    expect(repeats.map((event) => event.defaultPrevented)).toEqual([true, true, true]);
    expect(terminal.clipboard).toEqual(["ls -la"]);
    terminal.press("c");
    terminal.press("c", false, { repeat: true });
    await settled();
    expect(sent()).toEqual(["\x03", "\x03"]);
  });

  it("repeats Ctrl+C held with nothing selected from the start", async () => {
    const terminal = await opened(system);
    await terminal.attached();
    terminal.press("c");
    terminal.press("c", false, { repeat: true });
    terminal.press("c", false, { repeat: true });
    await settled();
    expect(sent()).toEqual(["\x03", "\x03", "\x03"]);
  });

  it("keeps the selection when the copy did not work", async () => {
    const terminal = await opened(system);
    await terminal.attached();
    const logged = vi.spyOn(console, "error").mockImplementation(() => {});
    document.execCommand = vi.fn(() => false);
    terminal.term.select(0, 0, 6);
    terminal.press("c");
    await settled();
    expect(terminal.term.getSelection()).toBe("ls -la");
    expect(sent()).toEqual([]);
    expect(logged).toHaveBeenCalledWith("the selection was not copied");
  });

  it("copies with Shift too", async () => {
    const terminal = await opened(system);
    terminal.term.select(0, 0, 2);
    terminal.press("C", true);
    await settled();
    expect(terminal.clipboard).toEqual(["ls"]);
    expect(sent()).toEqual([]);
  });
});

describe.each(["windows", "linux"] as const)("Ctrl+V in a terminal of %s", (system) => {
  it.each([false, true])("is left to the webview, whose paste goes in once and in brackets (Shift: %s)", async (shift) => {
    const terminal = await opened(system);
    await terminal.attached();
    await written("\x1b[?2004h");
    const event = terminal.press(shift ? "V" : "v", shift);
    await settled();
    expect(sent()).toEqual([]);
    expect(event.defaultPrevented).toBe(false);
    terminal.paste("echo hi");
    await settled();
    expect(sent()).toEqual(["\x1b[200~echo hi\x1b[201~"]);
  });
});

describe("a terminal of macOS", () => {
  it("sends Ctrl+C and Ctrl+V to the program, a selection or not", async () => {
    const terminal = await opened("macos");
    await terminal.attached();
    terminal.term.select(0, 0, 6);
    terminal.press("c");
    terminal.press("v");
    await settled();
    expect(sent()).toEqual(["\x03", "\x16"]);
    expect(terminal.clipboard).toEqual([]);
  });
});

describe("a layout that is not Latin", () => {
  /** A letter of a Russian layout, of which WebKitGTK gives no key code. */
  const russian = { key: "с", code: "KeyC", keyCode: 0 };

  it("reaches the program as the control byte of the key's place, on Linux", async () => {
    const terminal = await opened("linux");
    terminal.press("с", false, russian);
    await settled();
    // While restoring too, as any Ctrl+C.
    expect(sent()).toEqual(["\x03"]);
    await terminal.attached();
    for (const [key, code] of [["ц", "KeyW"], ["д", "KeyL"], ["в", "KeyD"]]) terminal.press(key, false, { code, keyCode: 0 });
    await settled();
    expect(sent()).toEqual(["\x03", "\x17", "\x0c", "\x04"]);
  });

  it("copies with Ctrl+C all the same", async () => {
    const terminal = await opened("linux");
    await terminal.attached();
    terminal.term.select(0, 0, 6);
    terminal.press("с", false, russian);
    await settled();
    expect(terminal.clipboard).toEqual(["ls -la"]);
    expect(sent()).toEqual([]);
  });
});

describe("the other keys of the app in a terminal", () => {
  it.each(["w", "l", "d"])("Ctrl+%s reaches the program", async (letter) => {
    const terminal = await opened("linux");
    await terminal.attached();
    terminal.press(letter);
    await settled();
    expect(sent()).toEqual([String.fromCharCode(letter.charCodeAt(0) - 96)]);
  });
});

describe.each(["windows", "linux"] as const)("Ctrl+Shift+Q in a terminal of %s", (system) => {
  it.each([
    ["a Latin layout", "Q", {}],
    ["a layout that is not Latin", "Й", { code: "KeyQ", keyCode: 0 }],
  ])("sends what Ctrl+Q sent, once, and nothing else (%s)", async (_, key, more) => {
    const terminal = await opened(system);
    await terminal.attached();
    terminal.term.select(0, 0, 6);
    const event = terminal.press(key, true, more);
    await settled();
    expect(sent()).toEqual(["\x11"]);
    expect(event.defaultPrevented).toBe(true);
    expect(terminal.clipboard).toEqual([]);
    expect(terminal.term.getSelection()).toBe("ls -la");
    // Nor is it a shortcut of the app, which on Windows the page itself takes.
    expect(windowsShortcut(event)).toBeNull();
  });
});

describe("Ctrl+Shift+Q in a terminal of macOS", () => {
  it("is left as it was", async () => {
    const terminal = await opened("macos");
    await terminal.attached();
    const event = terminal.press("Q", true);
    await settled();
    expect(sent()).toEqual([]);
    expect(event.defaultPrevented).toBe(false);
  });
});

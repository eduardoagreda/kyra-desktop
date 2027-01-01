// @vitest-environment happy-dom
// What a terminal names opens in the review, which is not made for Windows yet.
import { flushSync, mount, unmount } from "svelte";
import { afterEach, describe, expect, it, vi } from "vitest";
import Terminal from "./Terminal.svelte";

/** xterm draws on a canvas, which this page does not have: what matters here is what it is given. */
const given = vi.hoisted(() => ({
  linkProviders: 0,
  linkHandler: null as null | { activate(event: MouseEvent, address: string): void },
}));
vi.mock("@xterm/xterm", () => ({
  Terminal: class {
    cols = 80;
    rows = 24;
    options;
    constructor(options: { linkHandler: typeof given.linkHandler }) {
      this.options = options;
      given.linkHandler = options.linkHandler;
    }
    registerLinkProvider() {
      given.linkProviders += 1;
      return { dispose() {} };
    }
    loadAddon() {}
    open() {}
    write() {}
    focus() {}
    dispose() {}
    attachCustomKeyEventHandler() {}
    onData = () => ({ dispose() {} });
    onBinary = () => ({ dispose() {} });
    onResize = () => ({ dispose() {} });
  },
}));
vi.mock("@xterm/addon-fit", () => ({ FitAddon: class { fit() {} } }));
vi.mock("@xterm/addon-web-links", () => ({ WebLinksAddon: class {} }));
vi.mock("./widths", async (original) => ({ ...(await original<object>()), useShellWidths: () => {} }));
vi.mock("./letters", () => ({ measureLettersExactly: () => {} }));
vi.mock("./wheel", () => ({ wheelSideways: () => {} }));
vi.mock("./composition", () => ({ composeAtEnd: () => {}, typeCommitted: () => {} }));
// Nothing the terminal asks the app for is answered.
vi.mock("../../platform/tauri", async (original) => {
  const real = await original<Record<string, unknown>>();
  const unanswered = () => new Promise(() => {});
  return Object.fromEntries(Object.entries(real).map(([name, value]) => [name, typeof value === "function" ? vi.fn(unanswered) : value]));
});

let app: Record<string, unknown> | undefined;
afterEach(() => {
  if (app) unmount(app);
  app = undefined;
  given.linkProviders = 0;
  given.linkHandler = null;
  vi.restoreAllMocks();
});

/** A terminal on that system, and every document it asked the window to open. */
function terminal(agent: string) {
  vi.spyOn(navigator, "userAgent", "get").mockReturnValue(agent);
  const onOpenDoc = vi.fn();
  app = mount(Terminal, {
    target: document.body,
    props: { sessionId: "a", exited: false, onExited: () => {}, folder: "/tmp", onOpenDoc },
  });
  flushSync();
  const click = new MouseEvent("click", { ctrlKey: true, metaKey: true });
  given.linkHandler!.activate(click, "file:///tmp/notes.md");
  return onOpenDoc;
}

describe("a document named in a terminal", () => {
  it("is only text on Windows: no path is looked for, and a link to it opens nothing", () => {
    const opened = terminal("Mozilla/5.0 (Windows NT 10.0; Win64; x64)");
    expect(given.linkProviders).toBe(0);
    expect(opened).not.toHaveBeenCalled();
  });

  it("opens from its path or its link elsewhere", () => {
    const opened = terminal("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)");
    expect(given.linkProviders).toBe(1);
    expect(opened).toHaveBeenCalledOnce();
  });
});

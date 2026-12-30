import { describe, expect, it, vi } from "vitest";
import { hyperlinkHandler, linkHandler } from "./links";

const click = (keys: Partial<Pick<MouseEvent, "metaKey" | "ctrlKey" | "shiftKey" | "altKey">> = {}) =>
  ({ metaKey: false, ctrlKey: false, shiftKey: false, altKey: false, ...keys }) as MouseEvent;

describe("a web address in the terminal", () => {
  it("opens with Cmd held, or Ctrl", () => {
    const open = vi.fn(() => Promise.resolve());
    const handle = linkHandler(open, () => {});

    handle(click({ metaKey: true }), "https://example.com/a?b=1");
    handle(click({ ctrlKey: true }), "http://localhost:5173");

    expect(open.mock.calls).toEqual([["https://example.com/a?b=1"], ["http://localhost:5173"]]);
  });

  it("does not open on a click alone, nor with another key", () => {
    const open = vi.fn(() => Promise.resolve());
    const handle = linkHandler(open, () => {});

    handle(click(), "https://example.com");
    handle(click({ shiftKey: true }), "https://example.com");
    handle(click({ altKey: true }), "https://example.com");

    expect(open).not.toHaveBeenCalled();
  });

  it("tells why an address did not open", async () => {
    const why = new Error("refused");
    const failed = vi.fn();
    const handle = linkHandler(() => Promise.reject(why), failed);

    handle(click({ metaKey: true }), "https://example.com");
    await Promise.resolve();
    await Promise.resolve();

    expect(failed).toHaveBeenCalledWith(why);
  });
});

describe("a hyperlink a program printed in the terminal", () => {
  it("opens with Cmd held, and not on a click alone", () => {
    const open = vi.fn(() => Promise.resolve());
    const { activate } = hyperlinkHandler(open, () => {}, () => {});

    activate(click(), "https://example.com");
    activate(click({ metaKey: true }), "https://example.com/page");

    expect(open.mock.calls).toEqual([["https://example.com/page"]]);
  });

  it("to a document of this computer is handed over as its path, and to anything else does nothing", () => {
    const open = vi.fn(() => Promise.resolve());
    const openDoc = vi.fn();
    const handler = hyperlinkHandler(open, () => {}, openDoc);
    // Without it xterm shows no link for an address that is not of the web.
    expect(handler.allowNonHttpProtocols).toBe(true);

    handler.activate(click(), "file:///r/a.md");
    expect(openDoc).not.toHaveBeenCalled();
    for (const uri of ["file:///r/el%20dise%C3%B1o.md", "file://my-mac/r/B.MD#L3", "file:///r/a.txt", "file:///r/%zz.md", "javascript:alert(1)//a.md", "vscode://file/r/a.md", "not an address.md"]) {
      handler.activate(click({ metaKey: true }), uri);
    }
    expect(openDoc.mock.calls).toEqual([["/r/el diseño.md"], ["/r/B.MD"]]);
    expect(open).not.toHaveBeenCalled();
    handler.activate(click({ metaKey: true }), "https://example.com/README.md");
    expect(open).toHaveBeenCalledTimes(1);
  });
});

// @vitest-environment happy-dom
import { beforeEach, expect, test, vi } from "vitest";

const library = vi.hoisted(() => ({
  loaded: 0,
  initialize: vi.fn(),
  render: vi.fn(),
}));
// The factory runs when the module is first imported, so `loaded` counts the loads.
vi.mock("mermaid", () => {
  library.loaded++;
  return { default: { initialize: library.initialize, render: library.render } };
});

import { renderMermaid } from "./mermaid";

beforeEach(() => {
  library.initialize.mockClear();
  library.render.mockReset();
  library.render.mockImplementation(async (id: string) => ({ svg: `<svg id="${id}"></svg>` }));
});

test("mermaid is loaded only when a diagram is drawn, once, and strictly", async () => {
  expect(library.loaded).toBe(0);
  expect(await renderMermaid("a", "graph TD\n A-->B")).toEqual({ svg: '<svg id="a"></svg>' });
  await renderMermaid("b", "graph TD\n B-->C");
  expect(library.loaded).toBe(1);
  expect(library.initialize).toHaveBeenCalledTimes(1);
  expect(library.initialize).toHaveBeenCalledWith(expect.objectContaining({ startOnLoad: false, securityLevel: "strict" }));
  expect(library.render).toHaveBeenCalledWith("a", "graph TD\n A-->B");
});

test("a diagram that fails gives its error and leaves nothing behind", async () => {
  library.render.mockImplementation(async (id: string) => {
    // What mermaid leaves in the page when it fails.
    document.body.insertAdjacentHTML("beforeend", `<div id="d${id}">Syntax error in text</div><svg id="${id}"></svg>`);
    throw new Error("Parse error on line 2");
  });
  expect(await renderMermaid("bad", "graph TD\n A--")).toEqual({ error: "Parse error on line 2" });
  expect(document.body.innerHTML).toBe("");
});

test("an error that is not an Error is still said", async () => {
  library.render.mockRejectedValue("plain text");
  expect(await renderMermaid("x", "g")).toEqual({ error: "plain text" });
});

test("diagrams are drawn one at a time, in order", async () => {
  const log: string[] = [];
  const gates: (() => void)[] = [];
  library.render.mockImplementation(
    (id: string) =>
      new Promise((resolve) => {
        log.push(`start ${id}`);
        gates.push(() => (log.push(`end ${id}`), resolve({ svg: id })));
      }),
  );
  const first = renderMermaid("1", "a");
  const second = renderMermaid("2", "b");
  await vi.waitFor(() => expect(log).toEqual(["start 1"]));
  gates[0]();
  await first;
  await vi.waitFor(() => expect(log).toEqual(["start 1", "end 1", "start 2"]));
  gates[1]();
  expect(await second).toEqual({ svg: "2" });
});

test("a link in a diagram has no address the webview could follow", async () => {
  library.render.mockResolvedValue({
    svg: '<svg><a xlink:href="https://x.test/" href="https://x.test/"><text>A</text></a><use href="#arrow"></use></svg>',
  });
  const drawn = await renderMermaid("l", "g");
  expect(drawn).toEqual({ svg: expect.not.stringContaining("x.test") });
  expect(drawn).toEqual({ svg: expect.stringContaining("#arrow") });
});

test("a library that could not be loaded is tried again by the next diagram", async () => {
  vi.resetModules();
  library.initialize.mockImplementationOnce(() => {
    throw new Error("not loaded");
  });
  const { renderMermaid: draw } = await import("./mermaid");
  expect(await draw("1", "g")).toEqual({ error: "not loaded" });
  expect(await draw("2", "g")).toEqual({ svg: '<svg id="2"></svg>' });
});

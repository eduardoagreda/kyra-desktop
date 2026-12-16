// @vitest-environment happy-dom
import { flushSync, mount, unmount } from "svelte";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { Pane } from "../review/layout";
import StageFixture, { counts } from "./StageFixture.svelte";

type Props = {
  layout: "side-by-side" | "one-at-a-time";
  reviewing: boolean;
  hasCode: boolean;
  chosen: Pane | undefined;
  sizes: { docsShare: number; terminalStripPx: number };
  onPane: (pane: Pane) => void;
  onSizes: (patch: Partial<Props["sizes"]>) => void;
};
let props = $state<Props>(null!);
let picked: Pane[];
let saved: Partial<Props["sizes"]>[];
let app: Record<string, unknown>;
let measure: () => void;

beforeEach(() => {
  counts.made = counts.thrown = 0;
  picked = [];
  saved = [];
  vi.stubGlobal(
    "ResizeObserver",
    class {
      constructor(callback: () => void) {
        measure = callback;
      }
      observe() {}
      disconnect() {}
    },
  );
  props = {
    layout: "side-by-side",
    reviewing: false,
    hasCode: true,
    chosen: undefined,
    sizes: { docsShare: 0.45, terminalStripPx: 200 },
    onPane: (pane) => picked.push(pane),
    onSizes: (patch) => saved.push(patch),
  };
  app = mount(StageFixture, { target: document.body, props });
  flushSync();
});
afterEach(() => {
  unmount(app);
  vi.unstubAllGlobals();
});

/** Tells the stage how big it is, as the browser would. */
function resize(width: number, height: number) {
  const stage = document.querySelector<HTMLElement>(".stage")!;
  Object.defineProperty(stage, "clientWidth", { configurable: true, value: width });
  Object.defineProperty(stage, "clientHeight", { configurable: true, value: height });
  measure();
  flushSync();
}
const terminal = () => document.querySelector(".terminal-probe");
const slot = () => document.querySelector<HTMLElement>(".slot")!;
const area = () => document.querySelector<HTMLElement>(".area");
const buttons = () => [...document.querySelectorAll<HTMLButtonElement>(".switch button")];
const pressed = () => buttons().filter((b) => b.getAttribute("aria-pressed") === "true").map((b) => b.textContent);

test("the terminal is the same element when the review comes, goes, changes layout and changes pane", () => {
  const first = terminal();
  props.reviewing = true;
  flushSync();
  props.layout = "one-at-a-time";
  flushSync();
  props.chosen = "code";
  flushSync();
  props.chosen = "docs";
  flushSync();
  props.layout = "side-by-side";
  flushSync();
  props.reviewing = false;
  flushSync();
  expect(terminal()).toBe(first);
  expect(counts).toEqual({ made: 1, thrown: 0 });
});

test("without a review there is only the terminal: no switch, no divider", () => {
  props.layout = "one-at-a-time";
  flushSync();
  expect([buttons().length, area(), document.querySelector("[role=separator]")]).toEqual([0, null, null]);
  expect(slot().hasAttribute("inert")).toBe(false);
});

test("side by side has both, a divider between them, and no switch", () => {
  props.reviewing = true;
  flushSync();
  expect(buttons()).toHaveLength(0);
  expect(document.querySelectorAll("[role=separator]")).toHaveLength(1);
  expect(area()!.hasAttribute("inert")).toBe(false);
  expect(slot().hasAttribute("inert")).toBe(false);
  expect(document.querySelector(".review-probe")!.getAttribute("data-stacked")).toBe("false");
});

test("one at a time offers Terminal, Code and Docs, starts on the terminal, and only the pane picked is reachable", () => {
  props.reviewing = true;
  props.layout = "one-at-a-time";
  flushSync();
  expect(buttons().map((b) => b.textContent)).toEqual(["Terminal", "Code", "Docs"]);
  expect(pressed()).toEqual(["Terminal"]);
  expect([area()!.hasAttribute("inert"), slot().hasAttribute("inert")]).toEqual([true, false]);
  expect(document.querySelector("[role=separator]")).toBeNull();

  props.chosen = "code";
  flushSync();
  expect(pressed()).toEqual(["Code"]);
  expect([area()!.hasAttribute("inert"), slot().hasAttribute("inert")]).toEqual([false, true]);
  expect(document.querySelector(".review-probe")!.getAttribute("data-pane")).toBe("code");

  props.chosen = "docs";
  flushSync();
  expect(document.querySelector(".review-probe")!.getAttribute("data-pane")).toBe("docs");
});

test("a click on the switch says which pane was picked", () => {
  props.reviewing = true;
  props.layout = "one-at-a-time";
  flushSync();
  buttons()[2].click();
  expect(picked).toEqual(["docs"]);
});

test("without changes there is no Code pane, and a Code choice falls back to the terminal", () => {
  props.reviewing = true;
  props.layout = "one-at-a-time";
  props.hasCode = false;
  props.chosen = "code";
  flushSync();
  expect(buttons().map((b) => b.textContent)).toEqual(["Terminal", "Docs"]);
  expect(pressed()).toEqual(["Terminal"]);
});

test("under 900 px wide it is one at a time, and side by side again when there is room, with the preference untouched", () => {
  props.reviewing = true;
  flushSync();
  resize(899, 800);
  expect(buttons()).toHaveLength(3);
  resize(1280, 800);
  expect(buttons()).toHaveLength(0);
  expect(props.layout).toBe("side-by-side");
});

test("the strip divider moves with the arrows and saves the height when the key is let go", () => {
  props.reviewing = true;
  flushSync();
  resize(1280, 800);
  const bar = document.querySelector<HTMLElement>("[role=separator]")!;
  bar.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowUp", bubbles: true, cancelable: true }));
  flushSync();
  expect(slot().style.getPropertyValue("--strip")).toBe("216px");
  expect(saved).toEqual([]);
  bar.dispatchEvent(new KeyboardEvent("keyup", { key: "ArrowUp", bubbles: true }));
  expect(saved).toEqual([{ terminalStripPx: 216 }]);
});

test("a strip saved too tall for the window is shown at half of it", () => {
  props.reviewing = true;
  props.sizes = { docsShare: 0.45, terminalStripPx: 900 };
  flushSync();
  resize(1280, 800);
  expect(slot().style.getPropertyValue("--strip")).toBe("400px");
});

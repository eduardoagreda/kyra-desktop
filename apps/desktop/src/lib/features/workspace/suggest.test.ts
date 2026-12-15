import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { DEBOUNCE_MS, createSuggest, type SuggestView } from "./suggest";

/** A suggester whose backend answers each request only when the test resolves it. */
function harness() {
  const requests: { input: string; answer: (list: string[]) => void }[] = [];
  let view: SuggestView = { items: [], active: -1, open: false };
  const suggest = createSuggest({
    fetch: (input) => new Promise((answer) => requests.push({ input, answer })),
    setTimer: (fn, ms) => setTimeout(fn, ms),
    clearTimer: (handle) => clearTimeout(handle as ReturnType<typeof setTimeout>),
    onChange: (next) => (view = next),
  });
  return { suggest, requests, view: () => view };
}

/** Focused, typed `text`, and the backend answered `items`. */
async function shown(items: string[], text = "~/Documents/") {
  const h = harness();
  h.suggest.focus();
  h.suggest.input(text);
  vi.advanceTimersByTime(DEBOUNCE_MS);
  h.requests.at(-1)!.answer(items);
  await Promise.resolve();
  return h;
}

const THREE = ["~/Documents/Other/", "~/Documents/Simplit/", "~/Documents/Work/"];

describe("folder suggestions", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it("down, down, up highlights the second suggestion", async () => {
    const h = await shown(THREE);
    h.suggest.key("ArrowDown");
    h.suggest.key("ArrowDown");
    h.suggest.key("ArrowUp");
    expect(h.view().active).toBe(0);
    expect(h.view().items.length).toBe(3);
  });

  it("enter or tab on a highlighted suggestion accepts its text and closes the list", async () => {
    for (const key of ["Enter", "Tab"]) {
      const h = await shown(THREE);
      h.suggest.key("ArrowDown");
      h.suggest.key("ArrowDown");
      expect(h.suggest.key(key)).toEqual({ kind: "accept", text: "~/Documents/Simplit/" });
      expect(h.view().open).toBe(false);
    }
  });

  it("accepting asks again for the folders inside it", async () => {
    const h = await shown(THREE);
    h.suggest.key("ArrowDown");
    h.suggest.key("Enter");
    expect(h.requests.map((r) => r.input)).toEqual(["~/Documents/", "~/Documents/Other/"]);
  });

  it("tab with a single suggestion accepts it without a highlight", async () => {
    const h = await shown(["~/Documents/Simplit/"], "~/Documents/Si");
    expect(h.suggest.key("Tab")).toEqual({ kind: "accept", text: "~/Documents/Simplit/" });
  });

  it("escape closes the list without changing the text", async () => {
    const h = await shown(THREE);
    h.suggest.key("ArrowDown");
    expect(h.suggest.key("Escape")).toEqual({ kind: "handled" });
    expect(h.view().open).toBe(false);
  });

  it("enter with nothing highlighted creates the terminal instead of accepting", async () => {
    const h = await shown(THREE);
    const outcomes = [h.suggest.key("Enter")];
    expect(outcomes.filter((o) => o.kind === "create").length).toBe(1);
    expect(outcomes.filter((o) => o.kind === "accept").length).toBe(0);
  });

  it("a late answer to an older request is ignored", async () => {
    const h = harness();
    h.suggest.focus();
    h.suggest.input("~/D");
    vi.advanceTimersByTime(DEBOUNCE_MS);
    h.suggest.input("~/Do");
    vi.advanceTimersByTime(DEBOUNCE_MS);
    expect(h.requests.length).toBe(2);
    h.requests[1].answer(["~/Documents/"]);
    h.requests[0].answer(["~/Desktop/", "~/Documents/", "~/Downloads/"]);
    await Promise.resolve();
    expect(h.view().items).toEqual(["~/Documents/"]);
  });

  it("typing quickly sends one request after the pause", () => {
    const h = harness();
    h.suggest.focus();
    for (const text of ["~", "~/", "~/D"]) h.suggest.input(text);
    vi.advanceTimersByTime(DEBOUNCE_MS - 1);
    expect(h.requests.length).toBe(0);
    vi.advanceTimersByTime(1);
    expect(h.requests.map((r) => r.input)).toEqual(["~/D"]);
  });

  it("focusing the field alone asks for nothing", () => {
    const h = harness();
    h.suggest.focus();
    vi.advanceTimersByTime(DEBOUNCE_MS * 10);
    expect(h.requests.length).toBe(0);
    expect(h.view().open).toBe(false);
  });

  it("tab with several suggestions and none highlighted does nothing: the list stays as it was", async () => {
    const h = await shown(THREE);
    expect(h.suggest.key("Tab")).toEqual({ kind: "handled" });
    expect(h.view()).toEqual({ items: THREE, active: -1, open: true });
    vi.advanceTimersByTime(DEBOUNCE_MS);
    expect(h.requests).toHaveLength(1);
  });

  it("down arrow on a list closed with esc asks again for the same text, which stays as typed", async () => {
    const h = await shown(THREE, "~/Documents/");
    h.suggest.key("Escape");
    expect(h.view().open).toBe(false);
    expect(h.suggest.key("ArrowDown", "~/Documents/")).toEqual({ kind: "handled" });
    expect(h.requests.map((r) => r.input)).toEqual(["~/Documents/", "~/Documents/"]);
    h.requests.at(-1)!.answer(THREE);
    await Promise.resolve();
    expect(h.view()).toEqual({ items: THREE, active: -1, open: true });
  });

  it("down arrow asks for the field's text even when it was never typed, like the default folder", async () => {
    const h = harness();
    h.suggest.focus();
    expect(h.suggest.key("ArrowDown", "/Users/x")).toEqual({ kind: "handled" });
    expect(h.requests.map((r) => r.input)).toEqual(["/Users/x"]);
  });

  it("down arrow in a field that is not focused passes and asks nothing", () => {
    const h = harness();
    expect(h.suggest.key("ArrowDown", "/Users/x")).toEqual({ kind: "pass" });
    expect(h.requests).toHaveLength(0);
  });

  it("keys pressed before the answer for new text never accept the old list", async () => {
    const h = await shown(THREE);
    h.suggest.input("~/Documents/S");
    const outcomes = [h.suggest.key("ArrowDown"), h.suggest.key("Enter")];
    expect(outcomes.filter((o) => o.kind === "accept").length).toBe(0);
    expect(outcomes.filter((o) => o.kind === "create").length).toBe(1);
  });

  it("enter that creates the terminal closes the list", async () => {
    const h = await shown(THREE);
    expect(h.suggest.key("Enter")).toEqual({ kind: "create" });
    expect(h.view().open).toBe(false);
  });
});

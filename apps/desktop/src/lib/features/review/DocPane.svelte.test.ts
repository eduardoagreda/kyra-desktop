// @vitest-environment happy-dom
import { flushSync, mount, tick, unmount } from "svelte";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { DocEntry } from "../../platform/review";
import DocPane from "./DocPane.svelte";
import { renderBlocks } from "./markdown";
import type { LaneReview, OpenDoc } from "./review";

vi.mock("./markdown", async (original) => {
  const real = await original<typeof import("./markdown")>();
  return { ...real, renderBlocks: vi.fn(real.renderBlocks) };
});
const mermaid = vi.hoisted(() => ({ renderMermaid: vi.fn() }));
vi.mock("./mermaid", () => mermaid);

const entry = (path: string, over: Partial<DocEntry> = {}): DocEntry => ({
  path, oldPath: null, source: "worktree", matches: true, changed: false, recentMs: 1, notInMain: false, stamp: "1", ...over,
});
const open = (path: string, text: string, over: Partial<OpenDoc> = {}, before: string | null = null): OpenDoc => ({
  entry: entry(path), view: { text, before, against: before === null ? null : "base" }, scrollTop: 0, chosen: false, ...over,
});
const lane = (over: Partial<LaneReview> = {}): LaneReview => ({
  open: true, root: "/r", changes: null, file: null, unseen: [], problem: null, loading: false, answered: true,
  docs: [entry("odd/a.md"), entry("odd/b.md")], doc: open("odd/a.md", "# A"), unseenDocs: [], docsProblem: null, docsAnswered: true,
  ...over,
});

let review = $state.raw<LaneReview>(null!);
let app: Record<string, unknown>;
let opened: string[];
let scrolled: [string, number][];
let web: string[];
let images: { source: string; path: string; href: string }[];
let answer: (href: string) => string | null;
let near: { target: Element; fire: () => void }[];

beforeEach(() => {
  opened = [];
  scrolled = [];
  web = [];
  images = [];
  answer = () => null;
  near = [];
  mermaid.renderMermaid.mockReset();
  mermaid.renderMermaid.mockResolvedValue({ svg: '<svg data-drawn="yes"></svg>' });
  // happy-dom has no layout: each image is near when the test says so.
  vi.stubGlobal(
    "IntersectionObserver",
    class {
      callback: (entries: { isIntersecting: boolean; target: Element }[]) => void;
      constructor(callback: typeof this.callback) {
        this.callback = callback;
      }
      observe(target: Element) {
        near.push({ target, fire: () => this.callback([{ isIntersecting: true, target }]) });
      }
      unobserve() {}
      disconnect() {}
    },
  );
  review = lane();
  app = mount(DocPane, {
    target: document.body,
    props: {
      get review() {
        return review;
      },
      onOpen: (path: string) => opened.push(path),
      onScrolled: (path: string, top: number) => scrolled.push([path, top]),
      onWeb: (url: string) => web.push(url),
      loadImage: async (source: string, path: string, href: string) => {
        images.push({ source, path, href });
        return answer(href);
      },
    },
  });
  flushSync();
});
afterEach(() => {
  unmount(app);
  vi.unstubAllGlobals();
});

async function change(next: LaneReview) {
  review = next;
  flushSync();
  await tick();
}
const pane = () => document.querySelector<HTMLElement>("article.doc")!;
const text = () => document.body.textContent ?? "";
function click(element: Element) {
  const event = new MouseEvent("click", { bubbles: true, cancelable: true });
  element.dispatchEvent(event);
  return event.defaultPrevented;
}

test("a document is rendered, not shown as text", async () => {
  await change(lane({ doc: open("odd/a.md", "# Title\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n- [x] done\n\n```\n+--+\n|  |\n```\n") }));
  expect(document.querySelector("h1")?.textContent).toBe("Title");
  expect(document.querySelectorAll("table td")).toHaveLength(2);
  expect(document.querySelector<HTMLInputElement>("input[type=checkbox]")).toMatchObject({ checked: true, disabled: true });
  expect(document.querySelector("pre code")?.textContent).toBe("+--+\n|  |\n");
  expect(text()).not.toContain("# Title");
});

test("every click on a link is ours: the browser opens only http and https, and a relative document opens in place", async () => {
  await change(
    lane({
      doc: open("odd/a.md", "[web](https://example.com/x) [doc](b.md) [js](javascript:alert(1)) [ghost](nothing.md) [pic](x.png) [top](#top) [**bold**](https://example.com/y)"),
    }),
  );
  const links = [...document.querySelectorAll("a")];
  expect(links.map((a) => a.textContent)).toEqual(["web", "doc", "ghost", "pic", "top", "bold"]);
  // The one with a scheme that is not http has no link at all.
  expect(text()).toContain("[js](javascript:alert(1))");
  for (const link of links) expect(click(link)).toBe(true);
  expect(web).toEqual(["https://example.com/x", "https://example.com/y"]);
  expect(opened).toEqual(["odd/b.md"]);
  // A click on what is inside a link is a click on the link.
  web.length = 0;
  click(document.querySelector("strong")!);
  expect(web).toEqual(["https://example.com/y"]);
  // And a middle click goes nowhere.
  const middle = new MouseEvent("auxclick", { bubbles: true, cancelable: true, button: 1 });
  links[0].dispatchEvent(middle);
  expect([middle.defaultPrevented, web.length]).toEqual([true, 1]);
});

test("a mermaid diagram is drawn, and one that fails shows its source and the error", async () => {
  await change(lane({ doc: open("odd/a.md", "```mermaid\ngraph TD\n  A-->B\n```\n") }));
  await tick();
  expect(mermaid.renderMermaid).toHaveBeenCalledWith(expect.stringMatching(/^kyra-diagram-\d+$/), "graph TD\n  A-->B");
  expect(document.querySelector("svg[data-drawn=yes]")).not.toBeNull();

  mermaid.renderMermaid.mockResolvedValue({ error: "Parse error on line 2" });
  await change(lane({ doc: open("odd/a.md", "```mermaid\ngraph TD\n  A--\n```\n") }));
  await tick();
  expect(document.querySelector("svg")).toBeNull();
  expect(document.querySelector("pre code")?.textContent).toContain("A--");
  expect(document.querySelector("[role=alert]")?.textContent).toContain("Parse error on line 2");
});

test("an image stored in the repo is asked for when it is near, from its own document and checkout", async () => {
  await change(lane({ doc: { ...open("odd/a.md", "![one](shots/a.png) ![two](shots/gone.png) ![remote](https://x.example/y.png)"), entry: entry("odd/a.md", { source: "main" }) } }));
  expect(document.querySelectorAll("img")).toHaveLength(2);
  expect(images).toEqual([]);
  expect(document.querySelector("img")?.hasAttribute("src")).toBe(false);
  expect(text()).toContain("remote");
  answer = (href) => (href === "shots/a.png" ? "data:image/png;base64,AAAA" : null);
  near.forEach(({ fire }) => fire());
  await tick();
  expect(images).toEqual([
    { source: "main", path: "odd/a.md", href: "shots/a.png" },
    { source: "main", path: "odd/a.md", href: "shots/gone.png" },
  ]);
  expect(document.querySelector("img")?.getAttribute("src")).toBe("data:image/png;base64,AAAA");
  expect(document.querySelectorAll("img")).toHaveLength(1);
  expect(text()).toContain("two");
});

test("the open document updates in place and keeps its position", async () => {
  // A document that was read before comes back where it was left.
  await change(lane({ doc: open("odd/b.md", "first\n\nsecond\n", { scrollTop: 50 }) }));
  expect(pane().scrollTop).toBe(50);
  const [before, kept] = [pane(), document.querySelector(".block")!];
  await change(lane({ doc: open("odd/b.md", "first\n\nsecond edited\n", { scrollTop: 50, entry: entry("odd/b.md", { stamp: "2" }) }, "first\n\nsecond\n") }));
  expect(pane()).toBe(before);
  expect(document.querySelector(".block")).toBe(kept);
  expect(pane().scrollTop).toBe(50);
  expect(document.querySelector(".changed")?.textContent).toBe("second edited");
});

test("a scroll tells which document and where, and a different document is another pane", async () => {
  pane().scrollTop = 40;
  pane().dispatchEvent(new Event("scroll"));
  expect(scrolled).toEqual([["odd/a.md", 40]]);
  const first = pane();
  await change(lane({ doc: open("odd/b.md", "# B") }));
  expect(pane()).not.toBe(first);
  expect(pane().getAttribute("aria-label")).toBe("odd/b.md");
  expect(pane().scrollTop).toBe(0);
});

test("the list marks what is unseen, and picking one opens it", async () => {
  await change(lane({ unseenDocs: ["odd/b.md"] }));
  const select = document.querySelector("select")!;
  expect([...select.options].map((option) => option.textContent)).toEqual(["odd/a.md", "● odd/b.md"]);
  expect(select.value).toBe("odd/a.md");
  select.value = "odd/b.md";
  select.dispatchEvent(new Event("change", { bubbles: true }));
  expect(opened).toEqual(["odd/b.md"]);
});

test("where it comes from, and that the main checkout does not have it yet", async () => {
  expect(text()).toContain("worktree");
  expect(text()).not.toContain("Not in main checkout yet");
  await change(lane({ doc: { ...open("odd/a.md", "x"), entry: entry("odd/a.md", { source: "main", notInMain: true }) } }));
  expect(text()).toContain("main checkout");
  expect(text()).toContain("Not in main checkout yet");
});

test("with no document of the lane the first one says it may belong to another", async () => {
  const note = "Latest in this repo, may belong to another lane";
  await change(lane({ docs: [entry("odd/x.md", { matches: false }), entry("odd/y.md", { matches: false })], doc: { ...open("odd/x.md", "x"), entry: entry("odd/x.md", { matches: false }) } }));
  expect(text()).toContain(note);
  await change(lane({ docs: [entry("odd/x.md", { matches: false }), entry("odd/a.md")] }));
  expect(text()).not.toContain(note);
});

test("what it says when there is nothing to read, still looking or could not read", async () => {
  await change(lane({ docs: [], doc: null }));
  expect(text()).toContain("No feature documents in this repo");
  await change(lane({ docs: [], doc: null, docsAnswered: false }));
  expect(text()).toContain("Looking for documents…");
  expect(text()).not.toContain("No documents");
  await change(lane({ docs: [], doc: null, docsProblem: "Could not read the documents. Kyra will try again when something changes." }));
  expect(document.querySelector("[role=alert]")?.textContent).toContain("Could not read the documents");
  expect(text()).not.toContain("No documents in");
  // Listed, text on its way.
  await change(lane({ doc: null }));
  expect(text()).toContain("Loading…");
});

const FENCE = "```mermaid\ngraph TD\n  A-->B\n```";
test("an update draws again neither the diagrams nor the images that did not change", async () => {
  answer = () => "data:image/png;base64,AA==";
  await change(lane({ doc: open("odd/a.md", `intro\n\n${FENCE}\n\n![pic](pic.png)`) }));
  near[0].fire();
  await vi.waitFor(() => expect(pane().querySelector("img")?.getAttribute("src")).toBe("data:image/png;base64,AA=="));
  const image = pane().querySelector("img");
  for (const text of [`intro\n\n${FENCE}\n\n![pic](pic.png)\n\nafter`, `above\n\nintro\n\n${FENCE}\n\n![pic](pic.png)\n\nafter`]) {
    await change(lane({ doc: open("odd/a.md", text) }));
    expect(pane().querySelector("img")).toBe(image);
    expect(image?.getAttribute("src")).toBe("data:image/png;base64,AA==");
  }
  expect(mermaid.renderMermaid).toHaveBeenCalledTimes(1);
  expect(images).toHaveLength(1);
});

test("a document whose text cannot be read does not stay loading", async () => {
  await change(lane({ doc: null, problem: "Could not read the changes." }));
  expect(text()).not.toContain("Loading…");
});

test("it says how many diagrams are still to be drawn, over a text that is already there", async () => {
  vi.useFakeTimers();
  try {
    const diagrams: ((answer: { svg: string }) => void)[] = [];
    mermaid.renderMermaid.mockImplementation(() => new Promise((resolve) => diagrams.push(resolve)));
    const notice = () => document.querySelector('.pending[role="status"]')?.textContent?.trim() ?? null;
    const step = async (ms: number) => {
      await vi.advanceTimersByTimeAsync(ms);
      flushSync();
    };
    await change(lane({ doc: open("odd/a.md", `# Plan\n\n${FENCE}\n\nand\n\n${FENCE}`) }));
    expect(diagrams).toHaveLength(2);
    expect(document.querySelector("h1")?.textContent).toBe("Plan");
    // Most come at once; the notice would only blink.
    expect(notice()).toBeNull();
    await step(400);
    expect(notice()).toBe("Drawing 2 diagrams…");
    diagrams[1]({ svg: "<svg></svg>" });
    await step(0);
    expect(notice()).toBe("Drawing 1 diagram…");
    diagrams[0]({ svg: "<svg></svg>" });
    await step(0);
    expect(notice()).toBeNull();
  } finally {
    vi.useRealTimers();
  }
});

test("a version of a document is worked out once, and a scroll works out nothing", async () => {
  vi.mocked(renderBlocks).mockClear();
  await change(lane({ doc: open("odd/a.md", "# A\n\nmore", {}, "# A") }));
  expect(renderBlocks).toHaveBeenCalledTimes(1);
  await change(lane({ doc: open("odd/a.md", "# A\n\nmore", { scrollTop: 40 }, "# A") }));
  expect(renderBlocks).toHaveBeenCalledTimes(1);
});

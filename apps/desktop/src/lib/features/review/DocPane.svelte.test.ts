// @vitest-environment happy-dom
import { flushSync, mount, tick, unmount } from "svelte";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { setLanguage } from "../../i18n/language.svelte";
import type { DocEntry } from "../../platform/review";
import DocPane from "./DocPane.svelte";
import { LOOSE_UNREADABLE } from "./files";
import { renderBlocks } from "./markdown";
import type { LaneReview, LooseHandlers, OpenDoc, OpenLoose, DocPlace } from "./review";

vi.mock("./markdown", async (original) => {
  const real = await original<typeof import("./markdown")>();
  return { ...real, renderBlocks: vi.fn(real.renderBlocks) };
});
const mermaid = vi.hoisted(() => ({ renderMermaid: vi.fn() }));
vi.mock("./mermaid", () => mermaid);

const entry = (path: string, over: Partial<DocEntry> = {}): DocEntry => ({
  path, oldPath: null, source: "worktree", matches: true, changed: false, recentMs: 1, notInMain: false, stamp: "1", ...over,
});
const open = (path: string, text: string, over: Partial<OpenDoc> = {}): OpenDoc => ({
  entry: entry(path), view: { text }, scrollTop: 0, chosen: false, ...over,
});
const lane = (over: Partial<LaneReview> = {}): LaneReview => ({
  open: true, root: "/r", docRoot: "/r", changes: null, file: null, unseen: [], problem: null, loading: false, answered: true,
  docs: [entry("odd/a.md"), entry("odd/b.md")], doc: open("odd/a.md", "# A"), unseenDocs: [], docsProblem: null, docsAnswered: true, offered: null, whole: false, inMain: null, loose: null, looseProblem: null,
  ...over,
});

let review = $state.raw<LaneReview>(null!);
let app: Record<string, unknown>;
let opened: string[];
let scrolled: [string, number][];
let places: (DocPlace | null)[];
let web: string[];
let images: { source: string; path: string; href: string }[];
let answer: (href: string) => string | null;
let looseRepo = $state<string | null>(null);
let looseCalls: unknown[][];
let near: { target: Element; fire: () => void }[];

beforeEach(() => {
  opened = [];
  scrolled = [];
  places = [];
  web = [];
  images = [];
  answer = () => null;
  near = [];
  looseRepo = "r";
  looseCalls = [];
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
      get byPath(): LooseHandlers {
        return {
          repo: looseRepo,
          onLink: (path) => looseCalls.push(["link", path]),
          onScrolled: (path, top) => looseCalls.push(["scroll", path, top]),
          loadImage: async (path, href) => (looseCalls.push(["image", path, href]), null),
        };
      },
      onOpen: (path: string) => opened.push(path),
      onScrolled: (path: string, top: number, place: DocPlace | null) => {
        scrolled.push([path, top]);
        places.push(place);
      },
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
  setLanguage("en");
  unmount(app);
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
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
  await change(lane({ doc: open("odd/b.md", "first\n\nsecond edited\n", { scrollTop: 50, entry: entry("odd/b.md", { stamp: "2" }) }) }));
  expect(pane()).toBe(before);
  expect(document.querySelector(".block")).toBe(kept);
  expect(pane().scrollTop).toBe(50);
  expect(pane().textContent).toContain("second edited");
});

test("a document that changed is drawn without a mark", async () => {
  await change(lane({ doc: open("odd/a.md", `new\n\n- one\n- two\n\n| a |\n|---|\n| 1 |\n\n${FENCE}`, { entry: entry("odd/a.md", { changed: true }) }) }));
  expect(text()).toContain("two");
  expect(pane().querySelector(".changed")).toBeNull();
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

const toggle = () => document.querySelector<HTMLButtonElement>("button.current")!;
const treeDocs = () => [...document.querySelectorAll<HTMLButtonElement>(".tree button.doc")];

test("the tree opens over the document, marks what is unseen and what is the lane's, and picking one opens it", async () => {
  await change(lane({ unseenDocs: ["odd/b.md"], docs: [entry("odd/a.md"), entry("odd/b.md"), entry("README.md", { matches: false })] }));
  expect(toggle().textContent).toContain("odd/a.md");
  expect(document.querySelector(".tree")).toBeNull();
  toggle().click();
  flushSync();
  expect(toggle().getAttribute("aria-expanded")).toBe("true");
  expect(treeDocs().map((b) => b.dataset.path)).toEqual(["odd/a.md", "odd/b.md", "README.md"]);
  expect(treeDocs().map((b) => b.textContent!.replace(/\s+/g, " ").trim())).toEqual(["a.md SOL", "● b.md SOL", "README.md"]);
  expect(treeDocs()[0].getAttribute("aria-current")).toBe("true");
  treeDocs()[1].click();
  flushSync();
  expect(opened).toEqual(["odd/b.md"]);
  expect(document.querySelector(".tree")).toBeNull();
});

test("Escape and a click elsewhere close the tree without opening anything", async () => {
  await change(lane());
  toggle().click();
  flushSync();
  document.querySelector(".popover")!.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
  flushSync();
  expect(document.querySelector(".tree")).toBeNull();
  expect(document.activeElement).toBe(toggle());
  toggle().click();
  flushSync();
  document.querySelector("article.doc")!.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true }));
  flushSync();
  expect(document.querySelector(".tree")).toBeNull();
  expect(opened).toEqual([]);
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
  await change(lane({ doc: open("odd/a.md", "# A\n\nmore") }));
  expect(renderBlocks).toHaveBeenCalledTimes(1);
  await change(lane({ doc: open("odd/a.md", "# A\n\nmore", { scrollTop: 40 }) }));
  expect(renderBlocks).toHaveBeenCalledTimes(1);
});

/** happy-dom has no layout: every block of the document is 50 high, but for those that hold one of these texts. */
function layout(tall: Record<string, number>) {
  const height = (block: Element) => Object.entries(tall).find(([part]) => block.textContent!.includes(part))?.[1] ?? 50;
  vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(function (this: Element) {
    if (this.parentElement !== pane()) return new DOMRect(0, 0, 100, 300);
    const above = [...pane().children].slice(0, [...pane().children].indexOf(this));
    return new DOMRect(0, above.reduce((sum, block) => sum + height(block), 0) - pane().scrollTop, 100, height(this));
  });
}

test("a document opened again goes to what was being read, whatever is drawn above it by then", async () => {
  layout({});
  const body = "one\n\ntwo\n\nthree\n\nfour";
  await change(lane({ doc: open("odd/b.md", body) }));
  pane().scrollTop = 120;
  pane().dispatchEvent(new Event("scroll"));
  expect(scrolled.at(-1)).toEqual(["odd/b.md", 120]);
  const place = places.at(-1)!;
  expect(place).toMatchObject({ offset: -20 });
  // What is above was 100 high when it was left, and is 30 now.
  await change(lane({ doc: open("odd/a.md", "# A") }));
  layout({ one: 10, two: 20 });
  await change(lane({ doc: open("odd/b.md", body, { scrollTop: 120, place }) }));
  expect(pane().scrollTop).toBe(50);
  // What was being read is not there any more: the same height is the best there is.
  await change(lane({ doc: open("odd/a.md", "# A") }));
  await change(lane({ doc: open("odd/b.md", "one\n\ntwo\n\nother\n\nfour", { scrollTop: 120, place }) }));
  expect(pane().scrollTop).toBe(120);
});

test("what comes above the text being read does not move it", async () => {
  layout({ new: 70 });
  await change(lane({ doc: open("odd/a.md", "one\n\ntwo\n\nthree") }));
  pane().scrollTop = 60;
  await change(lane({ doc: open("odd/a.md", "new\n\none\n\ntwo\n\nthree") }));
  expect(pane().scrollTop).toBe(130);
});

test("a block above the text being read that grows does not move it, and one below does nothing", async () => {
  let resized: (targets: Element[]) => void = () => {};
  vi.stubGlobal(
    "ResizeObserver",
    class {
      constructor(callback: (entries: { target: Element }[]) => void) {
        resized = (targets) => callback(targets.map((target) => ({ target })));
      }
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  layout({});
  await change(lane({ doc: open("odd/b.md", "one\n\ntwo\n\nthree") }));
  pane().scrollTop = 60;
  resized([...pane().children]);
  layout({ one: 80 });
  resized([pane().children[0]]);
  expect(pane().scrollTop).toBe(90);
  layout({ one: 80, three: 400 });
  resized([pane().children[2]]);
  expect(pane().scrollTop).toBe(90);
});

test("a diagram being drawn again does not keep the error of the one before", async () => {
  mermaid.renderMermaid.mockResolvedValue({ error: "bad arrow" });
  await change(lane({ doc: open("odd/a.md", "```mermaid\ngraph X\n```") }));
  await tick();
  expect(text()).toContain("bad arrow");
  mermaid.renderMermaid.mockReturnValue(new Promise(() => {}));
  await change(lane({ doc: open("odd/a.md", "```mermaid\ngraph Y\n```") }));
  expect(text()).not.toContain("bad arrow");
});

test("the text off the screen is left to the browser to skip, but not what has images, which are loaded before they show", async () => {
  await change(lane({ doc: open("odd/a.md", `text\n\n![pic](pic.png)\n\n${FENCE}`) }));
  expect([...pane().children].map((block) => block.classList.contains("skippable"))).toEqual([true, false, false]);
});

/** As the browser does it: a block that may be skipped is 50 high until it is drawn, and then as high as `real` says. */
function skipping(real: (block: Element) => number) {
  const height = (block: Element) => (shown(block) === "visible" ? real(block) : 50);
  vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(function (this: Element) {
    if (this.parentElement !== pane()) return new DOMRect(0, 0, 100, 300);
    const above = [...pane().children].slice(0, [...pane().children].indexOf(this));
    return new DOMRect(0, above.reduce((sum, block) => sum + height(block), 0) - pane().scrollTop, 100, height(this));
  });
}
const shown = (block: Element) => (block as HTMLElement).style.contentVisibility;

test("the block being read is drawn before its place is worked out, when it changes and when the document is opened again", async () => {
  skipping((block) => (block.textContent!.includes("log") ? 1000 : 50));
  const place = { key: "0 - log one", offset: -600 };
  await change(lane({ doc: open("odd/b.md", "intro\n\n- log one\n\nend", { scrollTop: 650, place }) }));
  expect(shown(pane().children[0])).toBe("");
  expect(shown(pane().children[1])).toBe("visible");
  expect(pane().scrollTop).toBe(650);
  await change(lane({ doc: open("odd/b.md", "intro\n\n- log one\n- log two\n\nend") }));
  expect(shown(pane().children[1])).toBe("visible");
  expect(pane().scrollTop).toBe(650);
});

test("what is not on screen is drawn afterwards, without moving the text being read", async () => {
  skipping((block) => (block.textContent!.includes("long") ? 500 : 50));
  const place = { key: "0 here", offset: -10 };
  await change(lane({ doc: open("odd/b.md", "long one\n\nlong two\n\nhere\n\nlong three", { scrollTop: 110, place }) }));
  expect(pane().scrollTop).toBe(110);
  await vi.waitFor(() => expect([...pane().children].map(shown)).toEqual(Array(4).fill("visible")));
  expect(pane().scrollTop).toBe(1010);
  expect(pane().children[2].getBoundingClientRect().top).toBe(-10);
});

test("the webview keeps whole pixels of a scroll, and what that loses does not add up", async () => {
  // Each block is long and takes longer than a slice, so each is drawn in its own.
  let now = 0;
  vi.spyOn(performance, "now").mockImplementation(() => (now += 10));
  skipping(() => 50.4);
  const place = { key: "0 here", offset: -10 };
  const body = [...Array(10).keys()].map((n) => `p${n}`.padEnd(5000, "x")).join("\n\n");
  await change(lane({ doc: open("odd/b.md", `${body}\n\nhere`, { scrollTop: 510, place }) }));
  let top = pane().scrollTop;
  Object.defineProperty(pane(), "scrollTop", { configurable: true, get: () => top, set: (to: number) => (top = Math.floor(to)) });
  await vi.waitFor(() => expect([...pane().children].map(shown)).toEqual(Array(11).fill("visible")));
  expect(Math.abs(pane().children[10].getBoundingClientRect().top + 10)).toBeLessThanOrEqual(1);
});

test("while the author scrolls nothing is drawn and the place is left alone, and it goes on once the scroll stops", async () => {
  vi.useFakeTimers();
  try {
    skipping((block) => (block.textContent!.includes("long") ? 500 : 50));
    const place = { key: "0 here", offset: -10 };
    await change(lane({ doc: open("odd/b.md", "long one\n\nlong two\n\nhere\n\nlong three", { scrollTop: 110, place }) }));
    const before = [...pane().children].map(shown);
    const scroll = async (to: number, ms: number) => {
      pane().scrollTop = to;
      pane().dispatchEvent(new Event("scroll"));
      await vi.advanceTimersByTimeAsync(ms);
    };
    await scroll(130, 100);
    await scroll(160, 100);
    expect([...pane().children].map(shown)).toEqual(before);
    expect(pane().scrollTop).toBe(160);
    await vi.advanceTimersByTimeAsync(200);
    expect([...pane().children].map(shown)).toEqual(Array(4).fill("visible"));
  } finally {
    vi.useRealTimers();
  }
});

test("a document read from another checkout than the code says which one", async () => {
  await change(lane({ root: "/x/web-worktrees/sol-1234", docRoot: "/x/api" }));
  expect(document.querySelector(".mark.from")?.textContent).toBe("From api");
  await change(lane());
  expect(document.querySelector(".mark.from")).toBeNull();
});

test("the texts of the documents are in Spanish when the language is Spanish", async () => {
  setLanguage("es");
  await change(lane({ docs: [], doc: null, docsAnswered: false }));
  expect(document.querySelector("[role=region]")?.getAttribute("aria-label")).toBe("Documentos");
  expect(document.body.textContent).toContain("Buscando documentos…");
});

const loose = (over: Partial<OpenLoose["doc"]> = {}): OpenLoose => ({
  doc: { path: "/x/other/docs/plan.md", root: "/x/other", name: "docs/plan.md", repo: "other", stamp: "1", text: "# Plan", ...over },
  scrollTop: 0,
});
const header = () => document.querySelector(".documents > header")?.textContent ?? "";

test("a document opened by its path takes the pane, with its name and the repo it is from", async () => {
  await change(lane({ loose: loose() }));
  expect(document.querySelector("article.doc h1")?.textContent).toBe("Plan");
  expect(document.querySelectorAll("article.doc")).toHaveLength(1);
  expect(header()).toContain("docs/plan.md");
  expect(header()).toContain("From other");
  expect(header()).not.toContain("worktree");
  looseRepo = "other";
  flushSync();
  expect(header()).not.toContain("From");
});

test("one that is in no repo, in a lane with no documents, has only its name, with nothing to pick from", async () => {
  looseRepo = null;
  await change(lane({ root: null, docRoot: null, docs: [], doc: null, loose: loose({ repo: null, name: "plan.md" }) }));
  expect(header().trim()).toBe("plan.md");
  expect(document.querySelector("header button")).toBeNull();
  expect(text()).not.toContain("No feature documents");
});

test("its links, its images and its place go by its path", async () => {
  await change(lane({ loose: loose({ text: "[b](b.md) [web](https://example.com/x)\n\n![pic](p.png)" }) }));
  for (const link of document.querySelectorAll("article.doc a")) click(link);
  expect(web).toEqual(["https://example.com/x"]);
  expect(opened).toEqual([]);
  near.at(-1)!.fire();
  pane().dispatchEvent(new Event("scroll"));
  await tick();
  expect(looseCalls).toContainEqual(["link", "/x/other/docs/b.md"]);
  expect(looseCalls).toContainEqual(["image", "/x/other/docs/plan.md", "p.png"]);
  expect(looseCalls).toContainEqual(["scroll", "/x/other/docs/plan.md", 0]);
  expect(images).toEqual([]);
  expect(scrolled).toEqual([]);
});

test("one that cannot be read says so in the pane, in the language on screen", async () => {
  await change(lane({ looseProblem: LOOSE_UNREADABLE }));
  expect(document.querySelector("[role=alert]")?.textContent).toBe(LOOSE_UNREADABLE);
  expect(document.querySelector("article.doc")).toBeNull();
  setLanguage("es");
  flushSync();
  expect(document.querySelector("[role=alert]")?.textContent).toContain("No se pudo leer el documento");
});

// @vitest-environment happy-dom
import { flushSync, mount, unmount } from "svelte";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { setLanguage } from "../../i18n/language.svelte";
import type { DocEntry, Evidence } from "../../platform/review";
import DocPane from "./DocPane.svelte";
import type { LaneReview } from "./review";

const item = (name: string, test: string | null = null) => ({ name, path: `/e/${name}`, test });
const entry: DocEntry = { path: "odd/a.md", oldPath: null, source: "worktree", matches: true, changed: false, recentMs: 1, notInMain: false, stamp: "1" };
const found: Evidence = {
  sols: ["1234"],
  runs: [
    {
      name: "qa", place: "overrides", latestMs: 0, videos: [item("video", "The map shows the trace")],
      tests: [{ title: "The map shows the trace", captures: [item("01-card"), item("02-map")] }, { title: null, captures: [item("03-loose")] }],
    },
  ],
};
let roots = 0;
let place = $state<"popover" | "beside" | "sidebar">("popover");
let picked = $state(0);
let review = $state.raw<LaneReview>(null!);
let app: Record<string, unknown>;
let answer: (root: string) => Promise<Evidence>;
let opened: string[];
let played: string[];
let read: string[];
let playing: () => Promise<void>;
let observers: { target: Element; say: (isIntersecting: boolean) => void }[];

const lane = (root: string, docs = [entry]): LaneReview => ({
  open: true, root, docRoot: root, changes: null, file: null, unseen: [], problem: null, loading: false, answered: true, docs,
  doc: docs.length === 0 ? null : { entry, view: { text: "# A" }, scrollTop: 0, chosen: false },
  unseenDocs: [], docsProblem: null, docsAnswered: true, offered: null, whole: false, inMain: null, loose: null, looseProblem: null,
});
const settle = async () => {
  for (let i = 0; i < 5; i++) await Promise.resolve();
  flushSync();
};
const start = async (next = lane(`/r${++roots}`)) => {
  review = next;
  app = mount(DocPane, {
    target: document.body,
    props: {
      get review() {
        return review;
      },
      onOpen: (path: string) => opened.push(path), onScrolled() {}, onWeb() {}, loadImage: async () => null,
      get tree() {
        return place;
      },
      get picked() {
        return picked;
      },
      evidence: {
        list: (root: string) => answer(root),
        image: async (_root: string, path: string) => (read.push(path), path.endsWith("loose") ? null : `data:image/png;base64,${path}`),
        play: (_root: string, path: string) => (played.push(path), playing()),
      },
    },
  });
  flushSync();
  await settle();
};
/** The entries of the tree of documents, which opens over the document: a document by its path. */
function options() {
  const toggle = document.querySelector<HTMLButtonElement>("button.current");
  if (toggle?.getAttribute("aria-expanded") === "false") (toggle.click(), flushSync());
  return [...document.querySelectorAll<HTMLButtonElement>(".tree button.doc")].map((b) => b.dataset.path ?? b.textContent!.trim());
}
async function pick(text: string) {
  options();
  [...document.querySelectorAll<HTMLButtonElement>(".tree button.doc")].find((b) => (b.dataset.path ?? b.textContent!.trim()) === text)!.click();
  await settle();
}
const button = (text: string) => [...document.querySelectorAll("button")].find((b) => (b.getAttribute("aria-label") ?? b.textContent ?? "").includes(text))!;
async function click(text: string) {
  button(text).click();
  await settle();
}
const key = async (key: string) => {
  document.querySelector(".evidence")!.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }));
  await settle();
};
const body = () => document.body.textContent ?? "";

beforeEach(() => {
  [opened, played, read, observers] = [[], [], [], []];
  place = "popover";
  answer = async () => found;
  playing = async () => {};
  vi.stubGlobal(
    "IntersectionObserver",
    class {
      constructor(private callback: (entries: { isIntersecting: boolean }[]) => void) {}
      observe(target: Element) {
        observers.push({ target, say: (isIntersecting) => this.callback([{ isIntersecting }]) });
      }
      disconnect() {}
    },
  );
});
afterEach(() => {
  setLanguage("en");
  unmount(app);
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

test("evidence is one more entry of the list, and the document stays until it is picked", async () => {
  await start();
  expect(options()).toEqual(["Evidence · SOL-1234", "odd/a.md"]);
  expect(document.querySelector("article.doc")).not.toBeNull();
  await pick("Evidence · SOL-1234");
  expect(document.querySelector("article.doc")).toBeNull();
  expect(opened).toEqual([]);
  expect([...document.querySelectorAll(".thumb .name")].map((n) => n.textContent)).toEqual(["01-card", "02-map", "03-loose"]);
  expect(document.querySelector("h3")?.textContent).toBe("The map shows the trace");
  expect(document.querySelector(".mark")?.textContent).toBe("overrides");
  await pick("odd/a.md");
  expect(opened).toEqual(["odd/a.md"]);
  expect(document.querySelector("article.doc")).not.toBeNull();
});

test("without evidence the list says nothing of it, and without documents evidence has the list", async () => {
  answer = async () => ({ sols: ["1234"], runs: [] });
  await start();
  expect(options()).toEqual(["odd/a.md"]);
  unmount(app);
  answer = async () => found;
  await start(lane(`/r${++roots}`, []));
  expect(options()).toContain("Evidence · SOL-1234");
});

test("a capture is read when it comes near, and let go when it leaves", async () => {
  await start();
  await pick("Evidence · SOL-1234");
  expect(read).toEqual([]);
  observers[1].say(true);
  await settle();
  expect(read).toEqual(["/e/02-map"]);
  expect(document.querySelectorAll("img")).toHaveLength(1);
  observers[1].say(false);
  await settle();
  expect(document.querySelectorAll("img")).toHaveLength(0);
  observers[2].say(true);
  await settle();
  expect(body()).toContain("Cannot be shown");
});

test("a click shows a capture large; the arrows go through the run and Escape goes back to it", async () => {
  await start();
  await pick("Evidence · SOL-1234");
  await click("02-map");
  expect(body()).toContain("2 of 3");
  expect(document.querySelector(".large h2")?.textContent).toBe("02-map");
  await key("ArrowRight");
  await key("ArrowRight");
  expect(document.querySelector(".large h2")?.textContent).toBe("03-loose");
  await click("Previous capture");
  await key("ArrowLeft");
  await key("ArrowLeft");
  expect(body()).toContain("1 of 3");
  await key("Escape");
  expect(document.querySelector(".large")).toBeNull();
  expect(document.activeElement?.textContent).toContain("01-card");
});

test("a video is named after its test and opens outside; a failure is told", async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  await start();
  await pick("Evidence · SOL-1234");
  const video = document.querySelector<HTMLButtonElement>("button.video")!;
  expect(video.textContent).toContain("The map shows the trace");
  video.click();
  await settle();
  expect(played).toEqual(["/e/video"]);
  playing = async () => Promise.reject(new Error("no player"));
  video.click();
  await settle();
  expect(document.querySelector("[role=alert]")?.textContent).toBe("Could not open video");
});

test("another checkout never shows the evidence of the one before, however late it answers", async () => {
  const late: (() => void)[] = [];
  answer = () => new Promise((done) => late.push(() => done(found)));
  await start();
  answer = async () => ({ sols: [], runs: [] });
  review = lane(`/r${++roots}`);
  flushSync();
  await settle();
  late.forEach((answer) => answer());
  await settle();
  expect(options()).toEqual(["odd/a.md"]);
});

test("going to another lane and back keeps the capture that was open", async () => {
  const here = lane(`/r${++roots}`);
  await start(here);
  await pick("Evidence · SOL-1234");
  await click("02-map");
  unmount(app);
  await start(here);
  expect(document.querySelector(".large h2")?.textContent).toBe("02-map");
});

test("beside, the tree is always there and the evidence is its first entry", async () => {
  place = "beside";
  await start();
  expect(document.querySelector("button.current")).toBeNull();
  expect(document.querySelector("nav.side .tree")).not.toBeNull();
  expect(options()).toEqual(["Evidence · SOL-1234", "odd/a.md"]);
  await pick("Evidence · SOL-1234");
  expect(document.querySelector("article.doc")).toBeNull();
  expect(document.querySelector("nav.side .tree")).not.toBeNull();
});

test("in the left column the tree is not drawn here, the evidence has its own button, and a pick there closes it", async () => {
  place = "sidebar";
  await start();
  expect(document.querySelector(".tree")).toBeNull();
  await click("Evidence · SOL-1234");
  expect(document.querySelector("article.doc")).toBeNull();
  expect(button("Back to the document")).toBeDefined();
  picked++;
  await settle();
  expect(document.querySelector("article.doc")).not.toBeNull();
  await click("Evidence · SOL-1234");
  await click("Back to the document");
  expect(document.querySelector("article.doc")).not.toBeNull();
  expect(opened).toEqual(["odd/a.md"]);
});

test("the evidence is in Spanish when the language is Spanish", async () => {
  setLanguage("es");
  await start();
  expect(options()).toEqual(["Evidencia · SOL-1234", "odd/a.md"]);
  await pick("Evidencia · SOL-1234");
  expect(document.querySelector(".evidence")?.getAttribute("aria-label")).toBe("Evidencia");
  expect(document.querySelector("section h2 span")?.textContent).toMatch(/3 capturas/);
});

const byPath = { doc: { path: "/p/plan.md", root: "/p", name: "plan.md", repo: null, stamp: "1", text: "# Plan" }, scrollTop: 0 };

test("the evidence gives way to a document opened by its path, and can be picked over it", async () => {
  await start();
  await pick("Evidence · SOL-1234");
  expect(document.querySelector(".evidence")).not.toBeNull();
  review = { ...review, loose: byPath };
  picked++;
  await settle();
  expect(document.querySelector(".evidence")).toBeNull();
  expect(document.querySelector("article.doc h1")?.textContent).toBe("Plan");
  place = "sidebar";
  await settle();
  await click("Evidence · SOL-1234");
  expect(document.querySelector(".evidence")).not.toBeNull();
  await click("Back to the document");
  expect(document.querySelector("article.doc h1")?.textContent).toBe("Plan");
  expect(opened).toEqual([]);
});

test("evidence left open in a hidden review does not cover a document opened by its path", async () => {
  await start();
  await pick("Evidence · SOL-1234");
  unmount(app);
  await start({ ...review, loose: byPath });
  expect(document.querySelector(".evidence")).toBeNull();
  expect(document.querySelector("article.doc h1")?.textContent).toBe("Plan");
});

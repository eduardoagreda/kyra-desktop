// @vitest-environment happy-dom
// ReviewArea in each layout: what is shown, what is reachable, and what the divider says.
import { flushSync, mount, unmount } from "svelte";
import { afterEach, beforeEach, expect, test } from "vitest";
import type { ChangedFile, DocEntry } from "../../platform/review";
import type { LaneReview } from "../review/review";
import ReviewArea from "../review/ReviewArea.svelte";

const file: ChangedFile = { path: "a.txt", oldPath: null, kind: "modified", uncommitted: true, added: 1, removed: 0, stamp: "1" };
const changes = (files: ChangedFile[]) => ({ base: { commit: "c", label: "main", unusual: false }, head: "h", documents: [], files });
const entry: DocEntry = { path: "plan.md", source: "worktree", matches: true, changed: true, notInMain: false } as DocEntry;
const lane = (withCode: boolean): LaneReview => ({
  open: true,
  root: "/r",
  docRoot: "/r",
  changes: changes(withCode ? [file] : []),
  file: withCode
    ? { file, view: { kind: "text", partial: false, lines: [{ kind: "add", old: null, new: 1, text: "x" }] }, stale: false, scrollTop: 0 }
    : null,
  unseen: [],
  problem: null,
  loading: false,
  answered: true,
  docs: [entry],
  doc: null,
  unseenDocs: [],
  docsProblem: null,
  docsAnswered: true,
  offered: null, whole: false, inMain: null, loose: null, looseProblem: null,
});

type Layout = { stacked: boolean; pane: "code" | "docs"; docsShare: number };
let layout = $state<Layout>(null!);
let withCode: boolean;
let shares: number[];
let ended: number;
let app: Record<string, unknown>;
function open(code: boolean) {
  withCode = code;
  shares = [];
  ended = 0;
  layout = { stacked: false, pane: "docs", docsShare: 0.45 };
  app = mount(ReviewArea, {
    target: document.body,
    props: {
      review: lane(code),
      failed: false,
      onOpen() {},
      onScrolled() {},
      onFocusLost() {},
      onMark: async () => {},
      onOpenDoc() {},
      onDocScrolled() {},
      onWeb() {},
      loadImage: async () => null,
      get stacked() {
        return layout.stacked;
      },
      get pane() {
        return layout.pane;
      },
      get docsShare() {
        return layout.docsShare;
      },
      onDocsShare: (share: number) => shares.push(share),
      onDocsShareEnd: () => ended++,
    },
  });
  flushSync();
}
beforeEach(() => void (withCode = true));
afterEach(() => unmount(app));

const code = () => document.querySelector<HTMLElement>(".changes");
const docs = () => document.querySelector<HTMLElement>(".docs")!;
const bar = () => document.querySelector<HTMLElement>("[role=separator]");

test("side by side: code and documents both reachable, with the document's divider between them", () => {
  open(true);
  expect([code()!.hasAttribute("inert"), docs().hasAttribute("inert")]).toEqual([false, false]);
  expect(bar()!.getAttribute("aria-valuenow")).toBe("45");
  expect(document.querySelector<HTMLElement>(".review")!.style.getPropertyValue("--docs")).toBe("0.45fr");
  expect(document.querySelector<HTMLElement>(".review")!.style.getPropertyValue("--code")).toBe("0.55fr");
});

test("the divider's arrows ask for a share 2 % wider or narrower, and the release is reported once", () => {
  open(true);
  bar()!.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowLeft", bubbles: true, cancelable: true }));
  bar()!.dispatchEvent(new KeyboardEvent("keyup", { key: "ArrowLeft", bubbles: true }));
  expect(shares).toHaveLength(1);
  expect(shares[0]).toBeCloseTo(0.47);
  expect(ended).toBe(1);
});

test("one at a time: the pane shown is the only one reachable, and the other stays in the page", () => {
  open(true);
  layout.stacked = true;
  layout.pane = "code";
  flushSync();
  expect([code()!.hasAttribute("inert"), docs().hasAttribute("inert")]).toEqual([false, true]);
  expect(docs().querySelector(".documents")).not.toBeNull();
  expect(bar()).toBeNull();
  layout.pane = "docs";
  flushSync();
  expect([code()!.hasAttribute("inert"), docs().hasAttribute("inert")]).toEqual([true, false]);
  expect(code()!.querySelector(".pane")).not.toBeNull();
});

test("the code and the documents are the same elements after going back and forth between layouts", () => {
  open(true);
  const [pane, documents] = [code()!.querySelector(".pane"), docs().querySelector(".documents")];
  layout.stacked = true;
  layout.pane = "code";
  flushSync();
  layout.pane = "docs";
  flushSync();
  layout.stacked = false;
  flushSync();
  expect([code()!.querySelector(".pane"), docs().querySelector(".documents")]).toEqual([pane, documents]);
});

test("without changes the documents are alone, and one at a time never hides them", () => {
  open(false);
  layout.stacked = true;
  layout.pane = "code";
  flushSync();
  expect(code()).toBeNull();
  expect(bar()).toBeNull();
  expect(docs().hasAttribute("inert")).toBe(false);
});

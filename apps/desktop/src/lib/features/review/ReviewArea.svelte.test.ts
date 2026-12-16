// @vitest-environment happy-dom
import { flushSync, mount, tick, unmount } from "svelte";
import { afterEach, beforeEach, expect, test } from "vitest";
import type { ChangedFile } from "../../platform/review";
import { isHeld, returnsToTerminal } from "./focus";
import type { LaneReview } from "./review";
import ReviewArea from "./ReviewArea.svelte";

// Not a language: no color, so no worker.
const entry = (path: string, uncommitted = true): ChangedFile => ({
  path, oldPath: null, kind: "modified", uncommitted, added: 1, removed: 0, stamp: "1",
});
const changes = (...files: ChangedFile[]) => ({ base: { commit: "c", label: "main", unusual: false }, head: "h", files });
const open = (path: string): LaneReview["file"] => ({
  file: entry(path),
  view: { kind: "text", partial: false, lines: [{ kind: "add", old: null, new: 1, text: path }] },
  stale: false,
  scrollTop: 0,
});

let review = $state.raw<LaneReview>(null!);
let lost = 0;
let mark: () => Promise<void>;
let app: Record<string, unknown>;
beforeEach(() => {
  lost = 0;
  mark = async () => {};
  review = {
    open: true, root: "/r", changes: changes(entry("a.txt"), entry("b.txt")), file: open("a.txt"),
    unseen: [], problem: null, loading: false, answered: true,
    docs: [], doc: null, unseenDocs: [], docsProblem: null, docsAnswered: true,
  };
  app = mount(ReviewArea, {
    target: document.body,
    props: {
      get review() {
        return review;
      },
      failed: false, onOpen() {}, onScrolled() {}, onFocusLost: () => lost++, onMark: () => mark(),
    },
  });
  flushSync();
});
afterEach(() => unmount(app));

async function change(patch: Partial<LaneReview>) {
  review = { ...review, ...patch };
  flushSync();
  await tick();
}
const button = (path: string) => document.querySelector<HTMLElement>(`[data-path="${path}"]`);
const groupOf = (element: Element | null) => element?.closest("ul")?.previousElementSibling?.textContent;

test("a file with the focus keeps it when it moves to the other group", async () => {
  button("b.txt")!.focus();
  const before = document.activeElement;
  await change({ changes: changes(entry("a.txt"), entry("b.txt", false)) });
  expect(document.activeElement).not.toBe(before);
  expect(document.activeElement).toBe(button("b.txt"));
  expect(groupOf(document.activeElement)).toBe("Committed on this branch");
});

test("it keeps it too when its new place is far from what is drawn", async () => {
  const files = Array.from({ length: 2000 }, (_, i) => entry(`f${i}.txt`));
  await change({ changes: changes(...files) });
  expect(document.querySelectorAll("[data-path]").length).toBeLessThan(100);
  button("f5.txt")!.focus();
  const others = files.filter((_, i) => i !== 5).map(({ path }) => entry(path, false));
  await change({ changes: changes(...others, entry("f5.txt", false)) });
  expect(document.activeElement).toBe(button("f5.txt"));
  expect(document.activeElement).not.toBe(document.body);
});

test("the file Tab goes to is still there when the one before was scrolled away", async () => {
  await change({ changes: changes(...Array.from({ length: 2000 }, (_, i) => entry(`f${i}.txt`))) });
  button("f5.txt")!.focus();
  const list = document.querySelector("nav")!;
  list.scrollTop = 30_000;
  list.dispatchEvent(new Event("scroll"));
  flushSync();
  expect([button("f5.txt"), button("f50.txt")]).toEqual([expect.anything(), null]);
  const next = button("f6.txt")!;
  // The browser tells who loses the focus before it gives it to the next one.
  Object.defineProperty(document, "activeElement", { configurable: true, get: () => document.body });
  button("f5.txt")!.dispatchEvent(new FocusEvent("focusout", { bubbles: true, relatedTarget: next }));
  flushSync();
  delete (document as { activeElement?: unknown }).activeElement;
  expect([button("f6.txt"), button("f5.txt"), button("f7.txt")]).toEqual([next, expect.anything(), expect.anything()]);
});

test("the code of the next file takes the focus from the one before", async () => {
  document.querySelector<HTMLElement>(".pane")!.focus();
  await change({ file: open("b.txt") });
  expect(document.activeElement).toBe(document.querySelector('.pane[aria-label="b.txt"]'));
  // A file that is gone has no code to give it to.
  await change({ changes: changes(), file: { ...open("b.txt")!, view: { kind: "gone" } } });
  expect(lost).toBe(1);
});

const markButton = () => [...document.querySelectorAll("header button")].find((b) => b.textContent === "Mark as reviewed") as HTMLButtonElement;

test("the header has a button that marks the review, reachable by keyboard", async () => {
  let marked = 0;
  mark = async () => void marked++;
  expect(markButton().type).toBe("button");
  expect(markButton().tabIndex).toBe(0);
  markButton().click();
  await tick();
  expect(marked).toBe(1);
});

test("the button is off while its own call runs, and on again after it, also when it failed", async () => {
  let finish!: (fail: boolean) => void;
  mark = () => new Promise<void>((resolve, reject) => (finish = (fail) => (fail ? reject(new Error("x")) : resolve())));
  markButton().click();
  await tick();
  expect(markButton().getAttribute("aria-disabled")).toBe("true");
  markButton().click();
  finish(false);
  await tick();
  expect(markButton().getAttribute("aria-disabled")).toBe("false");
  markButton().click();
  await tick();
  finish(true);
  await tick();
  expect(markButton().getAttribute("aria-disabled")).toBe("false");
});

test("the button keeps the keyboard while it marks, and runs one mark at a time", async () => {
  let marks = 0;
  let finish!: () => void;
  mark = () => new Promise<void>((resolve) => (marks++, (finish = resolve)));
  markButton().focus();
  markButton().click();
  await tick();
  // A control that is `disabled` drops the focus, and a mark that failed or left files would not give it back.
  expect(markButton().disabled).toBe(false);
  expect(document.activeElement).toBe(markButton());
  markButton().click();
  expect(marks).toBe(1);
  finish();
  await tick();
  expect(document.activeElement).toBe(markButton());
});

test("the texts say what is left to read when the base is not the usual one", async () => {
  expect(document.querySelector("h1")?.textContent).toBe("Changes vs main");
  await change({ changes: { ...changes(entry("a.txt"), entry("b.txt", false)), base: { commit: "c", label: "main", unusual: true } } });
  expect(document.querySelector("h1")?.textContent).toBe("Changes to review");
  expect(groupOf(button("b.txt"))).toBe("Committed");
});

test("when marking empties the review the button is gone and the keyboard goes back to the terminal", async () => {
  markButton().focus();
  await change({ changes: changes(), file: null });
  expect(lost).toBe(0);
  // After its settling time the workspace takes the area away; what had the focus is then gone.
  unmount(app);
  expect(isHeld(document)).toBe(false);
  expect(returnsToTerminal({ open: false, held: isHeld(document), dialog: false })).toBe(true);
  app = mount(ReviewArea, { target: document.body, props: { review, failed: false, onOpen() {}, onScrolled() {}, onFocusLost() {}, onMark: async () => {} } });
});

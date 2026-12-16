// @vitest-environment happy-dom
import { flushSync, mount, tick, unmount } from "svelte";
import { afterEach, beforeEach, expect, test } from "vitest";
import type { ChangedFile } from "../../platform/review";
import type { LaneReview } from "./review";
import ReviewArea from "./ReviewArea.svelte";

// Not a language: no color, so no worker.
const entry = (path: string, uncommitted = true): ChangedFile => ({
  path, oldPath: null, kind: "modified", uncommitted, added: 1, removed: 0, stamp: "1",
});
const changes = (...files: ChangedFile[]) => ({ base: { commit: "c", label: "main" }, files });
const open = (path: string): LaneReview["file"] => ({
  file: entry(path),
  view: { kind: "text", partial: false, lines: [{ kind: "add", old: null, new: 1, text: path }] },
  stale: false,
  scrollTop: 0,
});

let review = $state.raw<LaneReview>(null!);
let lost = 0;
let app: Record<string, unknown>;
beforeEach(() => {
  lost = 0;
  review = {
    open: true, root: "/r", changes: changes(entry("a.txt"), entry("b.txt")), file: open("a.txt"),
    unseen: [], problem: null, loading: false,
  };
  app = mount(ReviewArea, {
    target: document.body,
    props: {
      get review() {
        return review;
      },
      failed: false, onOpen() {}, onScrolled() {}, onFocusLost: () => lost++,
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
  await change({ changes: null, file: null });
  expect(lost).toBe(1);
});

test("a problem is announced also when there are no changes to list", async () => {
  await change({ changes: changes(), file: null });
  expect(document.querySelector("[role=alert]")).toBeNull();
  await change({ problem: "It broke" });
  expect(document.querySelector("[role=alert]")?.textContent).toBe("It broke");
});

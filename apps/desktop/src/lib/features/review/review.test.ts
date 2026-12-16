import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { ChangedFile, Changes, FileView, Line, ShownFile } from "../../platform/review";
import { createReview, type ReviewState } from "./review";
import { ROW_PX } from "./window";

const PROBLEM = "Could not read the changes. Kyra will try again when something changes.";
const tick = () => new Promise((resolve) => setTimeout(resolve, 0));

function entry(path: string, over: Partial<ChangedFile> = {}): ChangedFile {
  return { path, oldPath: null, kind: "modified", uncommitted: true, added: 1, removed: 0, stamp: "1", ...over };
}
const list = (files: ChangedFile[], commit = "c1", unusual = false): Changes => ({
  base: { commit, label: "main", unusual },
  head: "h1",
  files,
});
/** Lines of a file; a leading `+` marks an added one. */
function text(...rows: string[]): FileView {
  const lines = rows.map((row, i): Line => {
    const added = row.startsWith("+");
    return { kind: added ? "add" : "same", old: added ? null : i + 1, new: i + 1, text: added ? row.slice(1) : row };
  });
  return { kind: "text", lines, partial: false };
}
const body = Array.from({ length: 40 }, (_, i) => `line ${i}`);

type Pending<T> = { root: string; resolve: (value: T) => void; reject: (error: Error) => void };

/** A backend whose every answer the test gives, in the order it wants. */
function harness() {
  const lists: Pending<Changes>[] = [];
  const files: (Pending<FileView> & { base: string; path: string; oldPath: string | null })[] = [];
  const watches: (Pending<void> & { notify: () => void })[] = [];
  const marks: (Pending<void> & { head: string | null; files: ShownFile[] })[] = [];
  const timers: { fn: () => void; ms: number; cleared: boolean }[] = [];
  const states: ReviewState[] = [];
  const hooks: { onState?: () => void } = {};
  const reading = new Map<string, number>();
  let mostAtOnce = 0;
  let unwatches = 0;

  function read<T>(root: string, ask: (pending: Pending<T>) => void): Promise<T> {
    const now = (reading.get(root) ?? 0) + 1;
    reading.set(root, now);
    mostAtOnce = Math.max(mostAtOnce, now);
    const done = () => reading.set(root, reading.get(root)! - 1);
    return new Promise<T>((resolve, reject) =>
      ask({
        root,
        resolve: (value) => (done(), resolve(value)),
        reject: (error) => (done(), reject(error)),
      }),
    );
  }

  const review = createReview(
    {
      changes: (root) => read<Changes>(root, (pending) => lists.push(pending)),
      file: (root, base, path, oldPath) =>
        read<FileView>(root, (pending) => files.push({ ...pending, base, path, oldPath })),
      mark: (root, head, files) =>
        new Promise<void>((resolve, reject) => marks.push({ root, head, files, resolve, reject })),
      watch: (root, notify) =>
        new Promise<void>((resolve, reject) => watches.push({ root, notify, resolve, reject })),
      unwatch: async () => void unwatches++,
    },
    (state) => {
      states.push(state);
      hooks.onState?.();
    },
    {
      setTimer: (fn, ms) => timers.push({ fn, ms, cleared: false }) - 1,
      clearTimer: (handle) => void (timers[handle as number].cleared = true),
    },
  );
  const lane = (id = "a") => review.state().lanes[id];
  async function answerList(changes: Changes) {
    lists.at(-1)!.resolve(changes);
    await tick();
  }
  async function answerFile(view: FileView) {
    files.at(-1)!.resolve(view);
    await tick();
  }
  async function notify() {
    watches.at(-1)!.notify();
    await tick();
  }
  /** Opens lane `a` on `/r` with these files, the first one on screen and nothing pending but the watch. */
  async function opened(entries: ChangedFile[], view: FileView = text(...body)) {
    review.show("a", "/r");
    review.toggle("a");
    await answerList(list(entries));
    await answerFile(view);
  }
  return {
    review, lane, lists, files, watches, marks, timers, states, hooks, answerList, answerFile, notify, opened,
    mostAtOnce: () => mostAtOnce,
    unwatches: () => unwatches,
  };
}

let logged: ReturnType<typeof vi.spyOn>;
beforeEach(() => void (logged = vi.spyOn(console, "error").mockImplementation(() => {})));
afterEach(() => vi.restoreAllMocks());

test("opening reads the changes, opens the first file and starts watching", async () => {
  const h = harness();
  h.review.show("a", "/r");
  expect(h.lists).toHaveLength(0);
  h.review.toggle("a");
  expect(h.watches.map((w) => w.root)).toEqual(["/r"]);
  expect(h.lane()).toMatchObject({ open: true, root: "/r", changes: null, file: null, loading: true });

  const files = [entry("a.ts", { uncommitted: false }), entry("b.ts", { oldPath: "old.ts", kind: "renamed" })];
  await h.answerList(list(files));
  expect(h.lane()).toMatchObject({ changes: { files }, loading: true });
  // The list shows uncommitted files first.
  expect(h.files[0]).toMatchObject({ root: "/r", base: "c1", path: "b.ts", oldPath: "old.ts" });
  await h.answerFile(text("x"));
  expect(h.lane()).toMatchObject({ file: { file: files[1], view: text("x"), stale: false }, unseen: [], problem: null, loading: false });
  expect(h.states.at(-1)).toBe(h.review.state());
});

test("with nothing uncommitted the first file by path opens", async () => {
  const h = harness();
  h.review.show("a", "/r");
  h.review.toggle("a");
  await h.answerList(list([entry("a.ts", { uncommitted: false }), entry("b.ts", { uncommitted: false })]));
  expect(h.files[0].path).toBe("a.ts");
});

test("a checkout without changes opens nothing and is not loading", async () => {
  const h = harness();
  h.review.show("a", "/r");
  h.review.toggle("a");
  await h.answerList(list([]));
  expect(h.files).toHaveLength(0);
  expect(h.lane()).toMatchObject({ file: null, loading: false, problem: null });
});

test("opening on a lane outside a repo shows 'Not a git repository' and reads nothing", async () => {
  const h = harness();
  h.review.show("a", null);
  h.review.toggle("a");
  await tick();
  expect(h.lane()).toMatchObject({ open: true, problem: "Not a git repository", changes: null, loading: false });
  expect([h.lists.length, h.watches.length]).toEqual([0, 0]);
  h.review.show("a", "/r");
  expect(h.lane().problem).toBeNull();
  expect(h.lists).toHaveLength(1);
});

test("a lane that leaves its repo drops what it showed", async () => {
  const h = harness();
  await h.opened([entry("a.ts")]);
  h.review.show("a", null);
  expect(h.lane()).toMatchObject({ changes: null, file: null, problem: "Not a git repository" });
});

test("a change while reading re-reads once more, never two reads at once", async () => {
  const h = harness();
  h.review.show("a", "/r");
  h.review.toggle("a");
  for (let i = 0; i < 5; i++) h.watches[0].notify();
  await h.answerList(list([]));
  expect(h.lists).toHaveLength(2);
  await h.answerList(list([]));
  expect(h.lists).toHaveLength(2);
  expect(h.mostAtOnce()).toBe(1);
});

test("a change told between the list and the file reads both again", async () => {
  const h = harness();
  h.review.show("a", "/r");
  h.review.toggle("a");
  await h.answerList(list([entry("a.ts")]));
  await h.notify();
  expect([h.lists.length, h.files.length]).toEqual([1, 1]);
  await h.answerFile(text("old"));
  expect(h.lists).toHaveLength(2);
  await h.answerList(list([entry("a.ts", { stamp: "2" })], "c2"));
  expect(h.files[1].base).toBe("c2");
  await h.answerFile(text("new"));
  expect(h.lane().file).toMatchObject({ view: text("new"), file: { stamp: "2" } });
  expect(h.mostAtOnce()).toBe(1);
});

test("a change made before the watch began is seen: it reads once more when watch resolves", async () => {
  const h = harness();
  await h.opened([entry("a.ts")]);
  expect(h.lists).toHaveLength(1);
  h.watches[0].resolve();
  await tick();
  expect(h.lists).toHaveLength(2);
});

test("a change in another file marks it unseen and leaves the open file alone", async () => {
  const h = harness();
  await h.opened([entry("a.ts"), entry("b.ts"), entry("c.ts")]);
  const before = h.lane().file;
  await h.notify();
  await h.answerList(list([entry("a.ts"), entry("b.ts", { stamp: "2" }), entry("c.ts"), entry("new.ts")]));
  await h.answerFile(text(...body));
  expect(h.lane().unseen).toEqual(["b.ts", "new.ts"]);
  expect(h.lane().file!.view).toBe(before!.view);
  expect(h.lane().loading).toBe(false);

  void h.review.openFile("b.ts");
  await h.answerFile(text("b"));
  expect(h.lane().unseen).toEqual(["new.ts"]);
  await h.notify();
  await h.answerList(list([entry("a.ts"), entry("b.ts", { stamp: "2" })]));
  expect(h.lane().unseen).toEqual([]);
});

test("any difference but `uncommitted` marks a file unseen, and so does not a base that moved", async () => {
  const h = harness();
  const others = ["added", "kind", "old", "removed", "commit", "same"].map((path) => entry(path));
  await h.opened([entry("a.ts"), ...others]);
  await h.notify();
  const next = [
    entry("a.ts"),
    entry("added", { added: 2 }),
    entry("kind", { kind: "deleted" }),
    entry("old", { oldPath: "x" }),
    entry("removed", { removed: null }),
    entry("commit", { uncommitted: false }),
    entry("same"),
  ];
  await h.answerList(list(next, "c2"));
  expect(h.lane().unseen).toEqual(["added", "kind", "old", "removed"]);
});

test("a change in the open file replaces it and keeps the reading position", async () => {
  const h = harness();
  await h.opened([entry("a.ts")]);
  h.review.scrolled(20 * ROW_PX + 5);
  await h.notify();
  await h.answerList(list([entry("a.ts", { stamp: "2" })]));
  expect(h.lane()).toMatchObject({ unseen: [], loading: false });
  // Still scrolling while the file is read.
  h.review.scrolled(21 * ROW_PX + 5);
  const view = text(...Array.from({ length: 10 }, (_, i) => `+new ${i}`), ...body);
  await h.answerFile(view);
  expect(h.lane().file).toMatchObject({ view, file: { stamp: "2" }, scrollTop: 21 * ROW_PX + 5 + 180 });
});

test("a commit that moves the base re-reads the open file though its stamp is the same", async () => {
  const h = harness();
  await h.opened([entry("a.ts")]);
  await h.notify();
  await h.answerList(list([entry("a.ts")], "c2"));
  expect(h.files[1]).toMatchObject({ path: "a.ts", base: "c2" });
  await h.answerFile(text("other"));
  expect(h.lane().file!.view).toEqual(text("other"));
});

test("an open submodule is always read again", async () => {
  const h = harness();
  await h.opened([entry("sub")], text("+Subproject commit 1"));
  await h.notify();
  await h.answerList(list([entry("sub")]));
  await h.answerFile(text("+Subproject commit 2"));
  expect(h.lane().file!.view).toEqual(text("+Subproject commit 2"));
});

test("the open file stays, stale, when it no longer has changes", async () => {
  const h = harness();
  await h.opened([entry("a.ts"), entry("b.ts")]);
  h.review.scrolled(90);
  await h.notify();
  await h.answerList(list([entry("b.ts")]));
  expect(h.lane()).toMatchObject({ file: { file: { path: "a.ts" }, view: text(...body), stale: true, scrollTop: 90 }, loading: false });
  expect(h.files).toHaveLength(1);

  await h.notify();
  await h.answerList(list([entry("a.ts", { stamp: "2" }), entry("b.ts")]));
  await h.answerFile(text("back"));
  expect(h.lane()).toMatchObject({ file: { view: text("back"), stale: false }, unseen: [] });
});

test("when changes come back, the file that was open is at its place if it is among them", async () => {
  const h = harness();
  await h.opened([entry("a.ts"), entry("b.ts")]);
  void h.review.openFile("b.ts");
  await h.answerFile(text(...body));
  h.review.scrolled(30 * ROW_PX);
  for (let i = 0; i < 2; i++) {
    await h.notify();
    await h.answerList(list([]));
  }
  await h.notify();
  await h.answerList(list([entry("a.ts"), entry("b.ts", { stamp: "2" })]));
  await h.answerFile(text("+new", ...body));
  expect(h.lane()).toMatchObject({ file: { file: { path: "b.ts" }, stale: false, scrollTop: 31 * ROW_PX }, unseen: ["a.ts"] });
});

test("when only other changes come back, the open file stays if it is still on screen, else the first of them opens", async () => {
  const h = harness();
  await h.opened([entry("a.ts")]);
  await h.notify();
  await h.answerList(list([]));
  await h.notify();
  await h.answerList(list([entry("b.ts")]));
  expect(h.lane()).toMatchObject({ file: { file: { path: "a.ts" }, stale: true }, unseen: ["b.ts"] });

  await h.notify();
  await h.answerList(list([]));
  h.review.left("a");
  await h.notify();
  await h.answerList(list([entry("b.ts"), entry("c.ts")]));
  expect(h.lane()).toMatchObject({ file: null, loading: true });
  await h.answerFile(text("x"));
  expect(h.lane()).toMatchObject({ file: { file: { path: "b.ts" }, stale: false }, unseen: ["c.ts"] });
});

test("a lane is answered once git has, or could not, since it came on screen", async () => {
  const h = harness();
  h.review.toggle("a");
  expect(h.lane().answered).toBe(false);
  h.review.show("a", null);
  expect(h.lane().answered).toBe(true);
  h.review.show("a", "/r");
  expect(h.lane().answered).toBe(false);
  await h.answerList(list([]));
  expect(h.lane().answered).toBe(true);
  h.review.toggle("b");
  h.review.show("b", "/x");
  expect(h.states.some(({ lanes }) => lanes.b?.answered)).toBe(false);
  h.review.show("a", "/r");
  expect(h.lane()).toMatchObject({ changes: { files: [] }, answered: false });
  h.lists.at(-1)!.reject(new Error("x"));
  await tick();
  expect(h.lane().answered).toBe(true);
  h.review.toggle("a");
  h.review.show(null, null);
  h.review.toggle("a");
  expect(h.lane().answered).toBe(false);
});

test("a file missing for a moment comes back at the same place", async () => {
  const h = harness();
  await h.opened([entry("a.ts")]);
  h.review.scrolled(30 * ROW_PX);
  await h.notify();
  await h.answerList(list([entry("a.ts", { stamp: "gone" })]));
  await h.answerFile({ kind: "gone" });
  expect(h.lane().file!.view).toEqual({ kind: "gone" });
  // The screen has nothing to scroll now, and may say so.
  h.review.scrolled(0);
  await h.notify();
  await h.answerList(list([entry("a.ts", { stamp: "2" })]));
  await h.answerFile(text("+new", ...body));
  expect(h.lane().file!.scrollTop).toBe(31 * ROW_PX);
});

test("the place in a file that went missing is not used for another file", async () => {
  const h = harness();
  await h.opened([entry("a.ts"), entry("b.ts")]);
  h.review.scrolled(30 * ROW_PX);
  await h.notify();
  await h.answerList(list([entry("a.ts", { stamp: "gone" }), entry("b.ts")]));
  await h.answerFile({ kind: "gone" });
  void h.review.openFile("b.ts");
  await h.answerFile(text(...body));
  expect(h.lane().file!.scrollTop).toBe(0);
});

test("the mark of an open file that could not be read again stays until it is read", async () => {
  const h = harness();
  await h.opened([entry("a.ts"), entry("b.ts")]);
  const next = list([entry("a.ts", { stamp: "2" }), entry("b.ts")]);
  await h.notify();
  await h.answerList(next);
  expect(h.lane().unseen).toEqual([]);
  h.files.at(-1)!.reject(new Error("x"));
  await tick();
  expect(h.lane().unseen).toEqual(["a.ts"]);
  await h.notify();
  h.review.scrolled(50);
  expect(h.lane().unseen).toEqual(["a.ts"]);
  await h.answerList(next);
  expect(h.lane().unseen).toEqual(["a.ts"]);
  await h.answerFile(text(...body));
  expect(h.lane().unseen).toEqual([]);
});

test("the first file opens at its first change", async () => {
  const h = harness();
  await h.opened([entry("a.ts"), entry("b.ts")], text("1", "2", "3", "+4", "+5"));
  expect(h.lane().file!.scrollTop).toBe(3 * ROW_PX);
  void h.review.openFile("b.ts");
  await h.answerFile(text("1", "+2"));
  expect(h.lane().file!.scrollTop).toBe(ROW_PX);
});

test("a file without text opens at the top", async () => {
  const h = harness();
  await h.opened([entry("a.png"), entry("b.ts")], { kind: "binary" });
  expect(h.lane().file).toMatchObject({ view: { kind: "binary" }, scrollTop: 0 });
});

test("opening two files quickly ends on the last one", async () => {
  const h = harness();
  await h.opened([entry("a.ts"), entry("b.ts"), entry("c.ts"), entry("d.ts")]);
  let opened = false;
  void h.review.openFile("b.ts");
  void h.review.openFile("c.ts");
  void h.review.openFile("d.ts").then(() => (opened = true));
  expect(h.lane()).toMatchObject({ file: { file: { path: "a.ts" } }, loading: true });
  await h.answerFile(text("b"));
  expect(h.lane().file!.file.path).toBe("a.ts");
  expect(opened).toBe(false);
  await h.answerFile(text("d"));
  expect(h.files.map((f) => f.path)).toEqual(["a.ts", "b.ts", "d.ts"]);
  expect(h.lane()).toMatchObject({ file: { file: { path: "d.ts" }, view: text("d") }, loading: false });
  expect(opened).toBe(true);
  expect(h.mostAtOnce()).toBe(1);
});

test("going back to the file on screen drops the one asked for before", async () => {
  const h = harness();
  await h.opened([entry("a.ts"), entry("b.ts")]);
  h.review.scrolled(180);
  void h.review.openFile("b.ts");
  void h.review.openFile("a.ts");
  await h.answerFile(text("b"));
  await h.answerFile(text(...body));
  expect(h.lane().file).toMatchObject({ file: { path: "a.ts" }, scrollTop: 180 });
});

test("a file asked for that the new list no longer has is not read", async () => {
  const h = harness();
  await h.opened([entry("a.ts"), entry("b.ts")]);
  await h.notify();
  void h.review.openFile("b.ts");
  await h.answerList(list([entry("a.ts")]));
  expect(h.files.map((f) => f.path)).toEqual(["a.ts", "a.ts"]);
  await h.answerFile(text(...body));
  expect(h.lane()).toMatchObject({ file: { file: { path: "a.ts" } }, loading: false });
});

test("a path that is not among the changes opens nothing", async () => {
  const h = harness();
  await h.opened([entry("a.ts")]);
  await h.review.openFile("nope.ts");
  expect(h.files).toHaveLength(1);
});

test("a changed open file left for another before it was read again is unseen", async () => {
  const h = harness();
  await h.opened([entry("a.ts"), entry("b.ts")]);
  await h.notify();
  await h.answerList(list([entry("a.ts", { stamp: "2" }), entry("b.ts")]));
  void h.review.openFile("b.ts");
  await h.answerFile(text("a2"));
  await h.answerFile(text("b"));
  expect(h.lane()).toMatchObject({ file: { file: { path: "b.ts" } }, unseen: ["a.ts"] });
});

test("closing, hiding or switching lanes stops watching", async () => {
  const h = harness();
  await h.opened([entry("a.ts")]);
  h.review.toggle("a");
  expect([h.unwatches(), h.lane().open]).toEqual([1, false]);
  h.review.toggle("a");
  expect(h.watches).toHaveLength(2);
  h.review.visible(false);
  expect(h.unwatches()).toBe(2);
  h.review.visible(true);
  expect(h.watches).toHaveLength(3);
  h.review.show("b", "/other");
  expect(h.unwatches()).toBe(3);
  expect(h.watches).toHaveLength(3);
  h.review.show(null, null);
  expect(h.unwatches()).toBe(3);
});

test("saying the same again starts nothing again", async () => {
  const h = harness();
  await h.opened([entry("a.ts")]);
  h.review.show("a", "/r");
  h.review.visible(true);
  await tick();
  expect([h.lists.length, h.watches.length, h.unwatches()]).toEqual([1, 1, 0]);
});

test("a notification of a watch that was replaced reads nothing", async () => {
  const h = harness();
  await h.opened([entry("a.ts")]);
  h.review.visible(false);
  h.watches[0].notify();
  h.watches[0].resolve();
  await tick();
  expect(h.lists).toHaveLength(1);
  h.review.visible(true);
  expect(h.lists).toHaveLength(2);
});

test("coming back to a lane restores its file and position, then re-reads", async () => {
  const h = harness();
  await h.opened([entry("a.ts"), entry("b.ts")]);
  h.review.scrolled(180);
  h.review.show("b", "/other");
  h.review.show("a", "/r");
  expect(h.lane()).toMatchObject({ open: true, file: { file: { path: "a.ts" }, view: text(...body), scrollTop: 180 }, loading: false });
  expect(h.lists).toHaveLength(2);
  await h.answerList(list([entry("a.ts"), entry("b.ts", { stamp: "2" })]));
  expect(h.lane().unseen).toEqual(["b.ts"]);
  expect(h.files.at(-1)!.path).toBe("a.ts");
  await h.answerFile(text(...body));
  expect(h.lane().file!.scrollTop).toBe(180);
});

test("the old content stays on screen while the watch switches", async () => {
  const h = harness();
  await h.opened([entry("a.ts")]);
  h.watches[0].resolve();
  h.review.visible(false);
  h.review.visible(true);
  await tick();
  expect(h.lane()).toMatchObject({ changes: { files: [entry("a.ts")] }, file: { view: text(...body) }, problem: null });
});

test("a lane that moves to another checkout starts over there", async () => {
  const h = harness();
  await h.opened([entry("a.ts"), entry("b.ts")]);
  void h.review.openFile("b.ts");
  h.review.show("a", "/wt");
  expect(h.lane()).toMatchObject({ open: true, root: "/wt", changes: null, file: null, loading: true });
  expect(h.watches.at(-1)!.root).toBe("/wt");
  await h.answerList(list([entry("a.ts", { stamp: "9" }), entry("b.ts")]));
  expect(h.lane().unseen).toEqual([]);
  expect(h.files.at(-1)).toMatchObject({ root: "/wt", path: "a.ts" });
});

test("hiding during a read and coming back never reads twice at once, and drops the old answer", async () => {
  const h = harness();
  h.review.show("a", "/r");
  h.review.toggle("a");
  h.review.visible(false);
  expect(h.lane().loading).toBe(false);
  h.review.visible(true);
  expect(h.lists).toHaveLength(1);
  await h.answerList(list([entry("old.ts")]));
  expect(h.lane().changes).toBeNull();
  expect(h.lists).toHaveLength(2);
  await h.answerList(list([entry("new.ts")]));
  expect(h.lane().changes!.files[0].path).toBe("new.ts");
  expect(h.mostAtOnce()).toBe(1);
});

test("hiding during a read stops there", async () => {
  const h = harness();
  h.review.show("a", "/r");
  h.review.toggle("a");
  h.review.visible(false);
  await h.answerList(list([entry("a.ts")]));
  expect([h.lists.length, h.files.length]).toEqual([1, 0]);
});

test("a file asked for before hiding opens on the way back", async () => {
  const h = harness();
  await h.opened([entry("a.ts"), entry("b.ts")]);
  void h.review.openFile("b.ts");
  h.review.visible(false);
  await h.answerFile(text("b, late"));
  expect(h.lane().file!.file.path).toBe("a.ts");
  h.review.visible(true);
  await h.answerFile(text("b"));
  expect(h.lane().file).toMatchObject({ file: { path: "b.ts" }, view: text("b") });
});

test("a late answer for another lane or root is dropped", async () => {
  const h = harness();
  h.review.show("a", "/r");
  h.review.toggle("a");
  h.review.toggle("b");
  h.review.show("b", "/other");
  // Another checkout doesn't wait for the slow one.
  expect(h.lists.map((l) => l.root)).toEqual(["/r", "/other"]);
  h.lists[0].resolve(list([entry("a.ts")]));
  await tick();
  expect([h.lane("a").changes, h.lane("b").changes]).toEqual([null, null]);
  h.review.show("b", "/third");
  h.lists[1].resolve(list([entry("b.ts")]));
  await tick();
  expect(h.lane("b").changes).toBeNull();
  expect(h.files).toHaveLength(0);
});

test("a late file never lands on another lane of the same checkout", async () => {
  const h = harness();
  h.review.show("a", "/r");
  h.review.toggle("a");
  await h.answerList(list([entry("a.ts")]));
  h.review.toggle("b");
  h.review.show("b", "/r");
  expect(h.lists).toHaveLength(1);
  await h.answerFile(text("for a"));
  expect([h.lane("a").file, h.lane("b").file]).toEqual([null, null]);
  expect(h.lists).toHaveLength(2);
  expect(h.mostAtOnce()).toBe(1);
});

test("a failed read keeps the last content and sets a readable problem; the next good read clears it", async () => {
  const h = harness();
  await h.opened([entry("a.ts")]);
  await h.notify();
  const cause = new Error("fatal: index.lock");
  h.lists.at(-1)!.reject(cause);
  await tick();
  expect(h.lane()).toMatchObject({ problem: PROBLEM, changes: { files: [entry("a.ts")] }, file: { view: text(...body) }, loading: false });
  expect(logged).toHaveBeenCalledWith(expect.any(String), cause);
  await h.notify();
  await h.answerList(list([entry("a.ts")]));
  await h.answerFile(text(...body));
  expect(h.lane().problem).toBeNull();
});

test("a first read that fails is not loading any more and opens the first file once it works", async () => {
  const h = harness();
  h.review.show("a", "/r");
  h.review.toggle("a");
  h.lists[0].reject(new Error("x"));
  await tick();
  expect(h.lane()).toMatchObject({ problem: PROBLEM, changes: null, loading: false });
  await h.notify();
  await h.answerList(list([entry("a.ts"), entry("b.ts")]));
  expect(h.files.map((file) => file.path)).toEqual(["a.ts"]);
  await h.answerFile(text("a"));
  expect(h.lane()).toMatchObject({ problem: null, file: { file: { path: "a.ts" }, view: text("a") }, loading: false });
});

test("a file that can't be read keeps the new list and the old file", async () => {
  const h = harness();
  await h.opened([entry("a.ts"), entry("b.ts")]);
  await h.notify();
  const next = list([entry("a.ts", { stamp: "2" }), entry("b.ts")], "c2");
  await h.answerList(next);
  h.files.at(-1)!.reject(new Error("x"));
  await tick();
  expect(h.lane()).toMatchObject({ changes: next, file: { view: text(...body) }, problem: PROBLEM, unseen: ["a.ts"], loading: false });
  await h.notify();
  await h.answerList(next);
  expect(h.lane().problem).toBe(PROBLEM);
  await h.answerFile(text("a2"));
  expect(h.lane()).toMatchObject({ file: { view: text("a2") }, problem: null, unseen: [] });
});

test("a file that could not be opened does not open later by itself", async () => {
  const h = harness();
  await h.opened([entry("a.ts"), entry("b.ts")]);
  void h.review.openFile("b.ts");
  h.files.at(-1)!.reject(new Error("x"));
  await tick();
  expect(h.lane()).toMatchObject({ file: { file: { path: "a.ts" } }, problem: PROBLEM, loading: false });
  await h.notify();
  await h.answerList(list([entry("a.ts"), entry("b.ts")]));
  expect(h.files.at(-1)!.path).toBe("a.ts");
});

test("opening a file doesn't hide that the list could not be read", async () => {
  const h = harness();
  await h.opened([entry("a.ts"), entry("b.ts")]);
  await h.notify();
  h.lists.at(-1)!.reject(new Error("x"));
  await tick();
  void h.review.openFile("b.ts");
  await h.answerFile(text("b"));
  expect(h.lane()).toMatchObject({ file: { file: { path: "b.ts" } }, problem: PROBLEM });
});

test("while the watch fails, each try reads the changes again", async () => {
  const h = harness();
  await h.opened([entry("a.ts"), entry("b.ts")]);
  h.watches[0].reject(new Error("too many files"));
  await tick();
  expect(h.lists).toHaveLength(1);
  h.timers[0].fn();
  expect([h.lists.length, h.watches.length]).toEqual([2, 2]);
  await h.answerList(list([entry("a.ts"), entry("b.ts", { stamp: "2" })]));
  await h.answerFile(text(...body));
  expect(h.lane()).toMatchObject({ unseen: ["b.ts"], problem: null });
  // Many tries during one slow read still give one more read.
  h.watches[1].reject(new Error("too many files"));
  await tick();
  h.timers[1].fn();
  h.watches[2].reject(new Error("too many files"));
  await tick();
  h.timers[2].fn();
  expect(h.lists).toHaveLength(3);
  for (const total of [4, 4]) {
    await h.answerList(list([entry("a.ts"), entry("b.ts", { stamp: "2" })]));
    await h.answerFile(text(...body));
    expect(h.lists).toHaveLength(total);
  }
  expect(h.mostAtOnce()).toBe(1);
});

test("a watch that fails is tried again on its own", async () => {
  const h = harness();
  await h.opened([entry("a.ts")]);
  const waits: number[] = [];
  for (let i = 0; i < 12; i++) {
    h.watches.at(-1)!.reject(new Error("too many files"));
    await tick();
    waits.push(h.timers[i].ms);
    h.timers[i].fn();
  }
  expect(h.watches).toHaveLength(13);
  expect(waits[1]).toBeGreaterThan(waits[0]);
  expect(Math.max(...waits)).toBe(30_000);
  expect(waits.at(-1)).toBe(30_000);
  expect(h.lane().problem).toBeNull();
});

test.each<[string, (h: ReturnType<typeof harness>) => void]>([
  ["closing", (h) => h.review.toggle("a")],
  ["hiding", (h) => h.review.visible(false)],
  ["another lane", (h) => h.review.show("b", "/r")],
  ["another root", (h) => h.review.show("a", "/wt")],
  ["forgetting", (h) => h.review.forget("a")],
])("%s stops trying to watch", async (_, leave) => {
  const h = harness();
  await h.opened([entry("a.ts")]);
  h.watches[0].reject(new Error("x"));
  await tick();
  leave(h);
  const watches = h.watches.length;
  expect(h.timers[0].cleared).toBe(true);
  h.timers[0].fn();
  expect(h.watches).toHaveLength(watches);
});

test("a watch that fails after its lane was left is not tried again", async () => {
  const h = harness();
  await h.opened([entry("a.ts")]);
  h.review.toggle("b");
  h.review.show("b", "/other");
  h.watches[0].reject(new Error("x"));
  await tick();
  expect(h.timers).toHaveLength(0);
  h.watches[0].notify();
  expect(h.lists.map((l) => l.root)).toEqual(["/r", "/other"]);
});

test("a listener that hides the review at once doesn't leave it stuck", async () => {
  const h = harness();
  h.review.show("a", "/r");
  h.hooks.onState = () => {
    if (h.lane().loading) h.review.visible(false);
  };
  h.review.toggle("a");
  h.hooks.onState = undefined;
  expect(h.unwatches()).toBe(h.watches.length);
  await h.answerList(list([]));
  h.review.visible(true);
  await h.answerList(list([entry("a.ts")]));
  expect(h.lane().changes!.files).toHaveLength(1);
});

test("forgetting a lane drops its review", async () => {
  const h = harness();
  await h.opened([entry("a.ts"), entry("b.ts")]);
  void h.review.openFile("b.ts");
  h.review.forget("a");
  expect(h.review.state().lanes).toEqual({});
  expect(h.unwatches()).toBe(1);
  h.watches[0].notify();
  await h.answerFile(text("late"));
  h.review.scrolled(50);
  h.review.visible(false);
  h.review.visible(true);
  await tick();
  expect(h.review.state().lanes).toEqual({});
  h.review.toggle("a");
  expect(h.lists).toHaveLength(1);
});

test("forgetting a lane that isn't on screen leaves the shown one alone", async () => {
  const h = harness();
  h.review.toggle("b");
  await h.opened([entry("a.ts")]);
  h.review.forget("b");
  expect(Object.keys(h.review.state().lanes)).toEqual(["a"]);
  expect(h.unwatches()).toBe(0);
});

test("each state is a new object: an earlier one never changes", async () => {
  const h = harness();
  await h.opened([entry("a.ts")]);
  const before = h.review.state();
  h.review.scrolled(77);
  expect(before.lanes.a.file!.scrollTop).toBe(0);
  expect(h.lane().file!.scrollTop).toBe(77);
  const told = h.states.length;
  h.review.scrolled(77);
  expect(h.states).toHaveLength(told);
});

test("marking sends what is on screen: the head and the uncommitted files with their stamps", async () => {
  const h = harness();
  await h.opened([entry("a.ts", { stamp: "s1" }), entry("b.ts", { uncommitted: false, stamp: "s2" })]);
  const done = h.review.mark();
  expect(h.marks).toHaveLength(1);
  expect(h.marks[0]).toMatchObject({ root: "/r", head: "h1", files: [{ path: "a.ts", stamp: "s1" }] });
  // Not a path or a stamp more than the backend asks for.
  expect(Object.keys(h.marks[0].files[0]).sort()).toEqual(["path", "stamp"]);
  expect(h.lists).toHaveLength(1);
  h.marks[0].resolve();
  await tick();
  // Then the list is read again, through the usual chain.
  expect(h.lists).toHaveLength(2);
  await h.answerList(list([]));
  await done;
  expect(h.lane()).toMatchObject({ changes: { files: [] }, problem: null });
});

test("what is marked is what was on screen at the click, not what arrives while the call runs", async () => {
  const h = harness();
  await h.opened([entry("a.ts", { stamp: "s1" })]);
  void h.review.mark();
  await h.notify();
  await h.answerList(list([entry("a.ts", { stamp: "s1" }), entry("new.ts")]));
  expect(h.marks[0].files.map((file) => file.path)).toEqual(["a.ts"]);
});

test("a mark that fails says so and keeps the list", async () => {
  const h = harness();
  const files = [entry("a.ts")];
  await h.opened(files);
  const done = h.review.mark();
  h.marks[0].reject(new Error("no"));
  await done;
  expect(h.lane()).toMatchObject({ changes: { files }, problem: "Could not mark the changes as reviewed." });
  expect(h.lists).toHaveLength(1);
  expect(logged).toHaveBeenCalled();
});

test("without a review on screen, marking asks for nothing", async () => {
  const h = harness();
  await h.review.mark();
  expect(h.marks).toHaveLength(0);
});

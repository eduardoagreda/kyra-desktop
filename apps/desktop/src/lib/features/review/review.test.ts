import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { ChangedFile, Changes, DocEntry, DocSource, DocView, FileView, InMain, Line, LooseDoc, ShownFile } from "../../platform/review";
import { createReview, type ReviewState } from "./review";
import { LOOSE_UNREADABLE } from "./files";
import { ROW_PX } from "./window";

const PROBLEM = "Could not read the changes. Kyra will try again when something changes.";
const tick = () => new Promise((resolve) => setTimeout(resolve, 0));

function entry(path: string, over: Partial<ChangedFile> = {}): ChangedFile {
  return { path, oldPath: null, kind: "modified", uncommitted: true, added: 1, removed: 0, stamp: "1", ...over };
}
const list = (files: ChangedFile[], commit = "c1", unusual = false): Changes => ({
  base: { commit, label: "main", unusual },
  head: "h1", documents: [],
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

type Pending<T> = { root: string; whole?: boolean; resolve: (value: T) => void; reject: (error: Error) => void };

/** A backend whose every answer the test gives, in the order it wants. */
function harness() {
  const lists: Pending<Changes>[] = [];
  const files: (Pending<FileView> & { base: string; path: string; oldPath: string | null })[] = [];
  const docLists: Pending<DocEntry[]>[] = [];
  const docViews: (Pending<DocView> & { path: string; source: DocSource })[] = [];
  const mains: Pending<InMain | null>[] = [];
  const loose: { path: string; seen: string | null; resolve: (doc: LooseDoc | null) => void; reject: (error: Error) => void }[] = [];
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
      changes: (root, whole) => read<Changes>(root, (pending) => lists.push({ ...pending, whole })),
      file: (root, base, path, oldPath) =>
        read<FileView>(root, (pending) => files.push({ ...pending, base, path, oldPath })),
      inMain: (root) => new Promise<InMain | null>((resolve, reject) => mains.push({ root, resolve, reject })),
      mark: (root, head, files) =>
        new Promise<void>((resolve, reject) => marks.push({ root, head, files, resolve, reject })),
      watch: (root, notify) =>
        new Promise<void>((resolve, reject) => watches.push({ root, notify, resolve, reject })),
      unwatch: async () => void unwatches++,
      docs: (root) => new Promise<DocEntry[]>((resolve, reject) => docLists.push({ root, resolve, reject })),
      doc: (root, path, source) =>
        new Promise<DocView>((resolve, reject) => docViews.push({ root, path, source, resolve, reject })),
      readLoose: (path, seen) => new Promise<LooseDoc | null>((resolve, reject) => loose.push({ path, seen, resolve, reject })),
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
  async function answerDocs(entries: DocEntry[]) {
    docLists.at(-1)!.resolve(entries);
    await tick();
  }
  async function answerDoc(view: DocView) {
    docViews.at(-1)!.resolve(view);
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
    loose,
    review, lane, lists, files, watches, marks, timers, states, hooks, answerList, answerFile, notify, opened,
    docLists, docViews, mains, answerDocs, answerDoc,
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

// ---- documents ----

function docEntry(path: string, over: Partial<DocEntry> = {}): DocEntry {
  return { path, source: "worktree", matches: true, changed: false, recentMs: 1, notInMain: false, stamp: "1", ...over };
}
const docText = (text: string): DocView => ({ text });

/** Lane `a` on `/r` with one changed file, whose documents were listed and the first one read. */
async function withDocs(entries: DocEntry[], text = "first") {
  const h = harness();
  await h.opened([entry("a.ts")]);
  await h.answerDocs(entries);
  if (h.docViews.length > 0) await h.answerDoc(docText(text));
  return h;
}
/** A change is told and its list, which has no new changes, answered: the documents are asked for again. */
async function refreshed(h: Awaited<ReturnType<typeof withDocs>>, entries: DocEntry[]) {
  await h.notify();
  await h.answerList(list([entry("a.ts")]));
  await h.answerFile(text(...body));
  await h.answerDocs(entries);
}

test("the documents are asked for after the changes, and the first one listed opens by default", async () => {
  const h = harness();
  h.review.show("a", "/r");
  h.review.toggle("a");
  expect(h.docLists).toHaveLength(0);
  await h.answerList(list([entry("a.ts")]));
  expect(h.docLists.map(({ root }) => root)).toEqual(["/r"]);
  await h.answerFile(text("x"));
  const [first, second] = [docEntry("odd/a.md"), docEntry("odd/b.md", { source: "main" })];
  await h.answerDocs([first, second]);
  expect(h.docViews.map(({ root, path, source }) => ({ root, path, source }))).toEqual([
    { root: "/r", path: "odd/a.md", source: "worktree" },
  ]);
  await h.answerDoc(docText("# A"));
  expect(h.lane()).toMatchObject({
    docs: [first, second],
    doc: { entry: first, view: docText("# A"), scrollTop: 0, chosen: false },
    unseenDocs: [],
    docsAnswered: true,
    docsProblem: null,
  });
});

test("the first document listed opens by default; a chosen one stays when another becomes first", async () => {
  const h = await withDocs([docEntry("a.md"), docEntry("b.md")]);
  const opening = h.review.openDoc("b.md");
  expect(h.docViews.at(-1)).toMatchObject({ path: "b.md" });
  await h.answerDoc(docText("bee"));
  await opening;
  expect(h.lane().doc).toMatchObject({ entry: { path: "b.md" }, chosen: true });
  const reads = h.docViews.length;
  await refreshed(h, [docEntry("c.md"), docEntry("a.md"), docEntry("b.md")]);
  expect(h.docViews).toHaveLength(reads);
  expect(h.lane().doc).toMatchObject({ entry: { path: "b.md" }, chosen: true });
  expect(h.lane().unseenDocs).toEqual(["c.md"]);
});

test("a default document gives way only when nothing is being read: it is marked unseen instead", async () => {
  const h = await withDocs([docEntry("a.md")]);
  await refreshed(h, [docEntry("b.md"), docEntry("a.md")]);
  // Not chosen, not scrolled: the newer one takes its place.
  expect(h.docViews.at(-1)).toMatchObject({ path: "b.md" });
  await h.answerDoc(docText("bee"));
  expect(h.lane()).toMatchObject({ doc: { entry: { path: "b.md" }, chosen: false }, unseenDocs: [] });

  h.review.docScrolled(120);
  const reads = h.docViews.length;
  await refreshed(h, [docEntry("c.md"), docEntry("b.md"), docEntry("a.md")]);
  expect(h.docViews).toHaveLength(reads);
  expect(h.lane()).toMatchObject({ doc: { entry: { path: "b.md" }, scrollTop: 120 }, unseenDocs: ["c.md"] });
  // Opening it clears the mark.
  const opening = h.review.openDoc("c.md");
  await h.answerDoc(docText("sea"));
  await opening;
  expect(h.lane()).toMatchObject({ doc: { entry: { path: "c.md" }, chosen: true }, unseenDocs: [] });
});

test("another document that changed is marked unseen, and a new one too, but not at the first listing", async () => {
  const h = await withDocs([docEntry("a.md"), docEntry("b.md")]);
  expect(h.lane().unseenDocs).toEqual([]);
  await refreshed(h, [docEntry("a.md"), docEntry("b.md", { stamp: "2" }), docEntry("c.md")]);
  expect(h.lane().unseenDocs).toEqual(["b.md", "c.md"]);
});

test("the open document updates in place and keeps its position", async () => {
  const h = await withDocs([docEntry("a.md")], "one");
  h.review.docScrolled(120);
  const reads = h.docViews.length;
  // The same copy on disk: nothing is read again.
  await refreshed(h, [docEntry("a.md")]);
  expect(h.docViews).toHaveLength(reads);
  await refreshed(h, [docEntry("a.md", { stamp: "2" })]);
  expect(h.docViews).toHaveLength(reads + 1);
  expect(h.lane().doc).toMatchObject({ entry: { stamp: "1" }, view: docText("one"), scrollTop: 120 });
  await h.answerDoc(docText("one and two"));
  expect(h.lane().doc).toMatchObject({ entry: { stamp: "2" }, view: docText("one and two"), scrollTop: 120, chosen: false });
  expect(h.lane().unseenDocs).toEqual([]);
});

test("no matching document shows the first one, which the pane says may belong to another lane", async () => {
  const h = await withDocs([docEntry("odd/x.md", { matches: false }), docEntry("odd/y.md", { matches: false })]);
  expect(h.lane().doc).toMatchObject({ entry: { path: "odd/x.md", matches: false } });
});

test("with no code and no matching document nothing is read: it would not be shown", async () => {
  const h = harness();
  h.review.show("a", "/r");
  h.review.toggle("a");
  await h.answerList(list([]));
  await h.answerDocs([docEntry("odd/x.md", { matches: false })]);
  expect(h.docViews).toHaveLength(0);
  expect(h.lane()).toMatchObject({ docs: [docEntry("odd/x.md", { matches: false })], doc: null });
  // A matching one is read with no code at all.
  await h.notify();
  await h.answerList(list([]));
  await h.answerDocs([docEntry("odd/y.md")]);
  expect(h.docViews.at(-1)).toMatchObject({ path: "odd/y.md" });
});

test("with no code, a document the branch changed is read though it does not match", async () => {
  const h = harness();
  h.review.show("a", "/r");
  h.review.toggle("a");
  await h.answerList(list([]));
  await h.answerDocs([docEntry("odd/x.md", { matches: false, changed: true })]);
  await h.answerDoc(docText("# X"));
  expect(h.lane().doc).toMatchObject({ entry: { path: "odd/x.md" } });
});

test("a document that goes away is let go, and so is every document when none is worth showing", async () => {
  const h = await withDocs([docEntry("a.md"), docEntry("b.md")]);
  const opening = h.review.openDoc("b.md");
  await h.answerDoc(docText("bee"));
  await opening;
  expect(h.lane().doc).toMatchObject({ entry: { path: "b.md" }, chosen: true });
  await refreshed(h, [docEntry("a.md")]);
  expect(h.docViews.at(-1)).toMatchObject({ path: "a.md" });
  await h.answerDoc(docText("one"));
  expect(h.lane().doc).toMatchObject({ entry: { path: "a.md" }, chosen: false });
  // The changes go and nothing matches: what was read is released.
  await h.notify();
  await h.answerList(list([]));
  await h.answerDocs([docEntry("a.md", { matches: false })]);
  expect(h.lane().doc).toBeNull();
});

test("a failed call for documents says so and leaves the code alone; the next good one clears it", async () => {
  const h = await withDocs([docEntry("a.md")]);
  await h.notify();
  await h.answerList(list([entry("a.ts"), entry("b.ts")]));
  h.docLists.at(-1)!.reject(new Error("boom"));
  await tick();
  expect(h.lane()).toMatchObject({
    changes: { files: [entry("a.ts"), entry("b.ts")] },
    problem: null,
    docsProblem: "Could not read the documents. Kyra will try again when something changes.",
    docsAnswered: true,
    doc: { entry: { path: "a.md" } },
  });
  await h.answerFile(text(...body));
  expect(h.lane().file).not.toBeNull();
  await h.notify();
  await h.answerList(list([entry("a.ts"), entry("b.ts")]));
  await h.answerDocs([docEntry("a.md")]);
  expect(h.lane().docsProblem).toBeNull();
});

test("a failed call for changes does not stop the documents", async () => {
  const h = harness();
  h.review.show("a", "/r");
  h.review.toggle("a");
  h.lists.at(-1)!.reject(new Error("git"));
  await tick();
  expect(h.lane().problem).toBe(PROBLEM);
  await h.answerDocs([docEntry("a.md")]);
  await h.answerDoc(docText("# A"));
  expect(h.lane()).toMatchObject({ docs: [docEntry("a.md")], doc: { view: docText("# A") }, docsAnswered: true });
});

test("slow documents never hold back the code", async () => {
  const h = harness();
  h.review.show("a", "/r");
  h.review.toggle("a");
  await h.answerList(list([entry("a.ts")]));
  expect(h.docLists).toHaveLength(1);
  await h.answerFile(text("x"));
  expect(h.lane()).toMatchObject({ file: { file: entry("a.ts") }, loading: false, docsAnswered: false });
  // And another change is read while the documents are still pending.
  await h.notify();
  expect(h.lists).toHaveLength(2);
});

test("a late answer for documents of another lane or root is dropped", async () => {
  const h = harness();
  await h.opened([entry("a.ts")]);
  const late = h.docLists.at(-1)!;
  h.review.show("b", "/s");
  h.review.toggle("b");
  late.resolve([docEntry("old.md")]);
  await tick();
  expect(h.lane("a").docs).toEqual([]);
  expect(h.lane("b").docs).toEqual([]);
  // The lane comes back to a checkout that is not the one asked.
  h.review.show("a", "/other");
  expect(h.lane("a")).toMatchObject({ docs: [], doc: null });
});

test("a late text for a document that is not the one wanted is dropped", async () => {
  const h = await withDocs([docEntry("a.md"), docEntry("b.md")]);
  await refreshed(h, [docEntry("a.md", { stamp: "2" }), docEntry("b.md")]);
  const [slow] = h.docViews.slice(-1);
  const opening = h.review.openDoc("b.md");
  const wanted = h.docViews.at(-1)!;
  expect(wanted.path).toBe("b.md");
  wanted.resolve(docText("bee"));
  await opening;
  slow.resolve(docText("stale a"));
  await tick();
  expect(h.lane().doc).toMatchObject({ entry: { path: "b.md" }, view: docText("bee") });
});

test("hiding the review stops reading documents, and an answer that comes after is dropped", async () => {
  const h = await withDocs([docEntry("a.md")]);
  await h.notify();
  await h.answerList(list([entry("a.ts")]));
  const late = h.docLists.at(-1)!;
  h.review.visible(false);
  late.resolve([docEntry("a.md"), docEntry("z.md")]);
  await tick();
  expect(h.lane().docs.map((d) => d.path)).toEqual(["a.md"]);
});

test("a lane that moves to another checkout starts its documents over", async () => {
  const h = await withDocs([docEntry("a.md")]);
  h.review.show("a", "/s");
  expect(h.lane()).toMatchObject({ docs: [], doc: null, unseenDocs: [], docsAnswered: false, docsProblem: null });
});

test("only the open document's own scroll is kept, and only while it is on screen", async () => {
  const h = await withDocs([docEntry("a.md")]);
  h.review.docScrolled(33);
  expect(h.lane().doc?.scrollTop).toBe(33);
  h.review.docScrolled(33);
  h.review.toggle("a");
  h.review.docScrolled(50);
  expect(h.lane().doc?.scrollTop).toBe(33);
});

test("going back to the document on screen drops the one asked for before", async () => {
  const h = await withDocs([docEntry("a.md"), docEntry("b.md")]);
  const opening = h.review.openDoc("b.md");
  await h.review.openDoc("a.md");
  await h.answerDoc(docText("# B"));
  await opening;
  expect(h.lane()).toMatchObject({ doc: { entry: { path: "a.md" }, chosen: true } });
});

/** Lane `a` comes back on screen, with nothing changed since. */
async function back(h: Awaited<ReturnType<typeof withDocs>>, entries: DocEntry[]) {
  h.review.toggle("a");
  await h.answerList(list([entry("a.ts")]));
  await h.answerFile(text(...body));
  await h.answerDocs(entries);
}

test("a text whose answer was dropped is asked for again when the lane comes back", async () => {
  const h = await withDocs([docEntry("a.md")]);
  await refreshed(h, [docEntry("a.md", { stamp: "2" })]);
  h.review.toggle("a");
  await h.answerDoc(docText("dropped"));
  const reads = h.docViews.length;
  await back(h, [docEntry("a.md", { stamp: "2" })]);
  expect(h.docViews).toHaveLength(reads + 1);
  await h.answerDoc(docText("second"));
  expect(h.lane().doc?.view).toEqual(docText("second"));
});

test("going back to the document on screen asks again for the text that was on its way", async () => {
  const h = await withDocs([docEntry("a.md"), docEntry("b.md")]);
  await refreshed(h, [docEntry("a.md", { stamp: "2" }), docEntry("b.md")]);
  const opening = h.review.openDoc("b.md");
  const returning = h.review.openDoc("a.md");
  expect(h.docViews.at(-1)).toMatchObject({ path: "a.md" });
  await h.answerDoc(docText("second"));
  h.docViews.at(-2)!.resolve(docText("# B"));
  await Promise.all([opening, returning]);
  expect(h.lane().doc).toMatchObject({ entry: { path: "a.md" }, view: docText("second") });
});

test("the text of a document that went away while it was read is dropped", async () => {
  const h = await withDocs([docEntry("a.md"), docEntry("b.md")]);
  const opening = h.review.openDoc("b.md");
  await refreshed(h, [docEntry("a.md")]);
  h.docViews.at(-1)!.resolve(docText("# B"));
  await opening;
  expect(h.lane().doc).toMatchObject({ entry: { path: "a.md" } });
});

test("what is being read in the document is kept with its scroll, also when its text changes", async () => {
  const h = await withDocs([docEntry("a.md"), docEntry("b.md")]);
  const place = { key: "0 two", offset: -5 };
  h.review.docScrolled(80, place);
  expect(h.lane().doc).toMatchObject({ scrollTop: 80, place });
  await refreshed(h, [docEntry("a.md", { stamp: "2" }), docEntry("b.md")]);
  await h.answerDoc(docText("second"));
  expect(h.lane().doc).toMatchObject({ view: docText("second"), scrollTop: 80, place });
  const opening = h.review.openDoc("b.md");
  await h.answerDoc(docText("# B"));
  await opening;
  expect(h.lane().doc).toMatchObject({ scrollTop: 0, place: null });
});

test("a mark takes the documents the branch changed, which are not among the files", async () => {
  const h = harness();
  await h.opened([entry("a.ts")]);
  await h.notify();
  const documents = [entry("odd/a.md", { stamp: "7" }), entry("odd/committed.md", { uncommitted: false })];
  await h.answerList({ ...list([entry("a.ts")]), documents });
  void h.review.mark();
  expect(h.marks.at(-1)!.files).toEqual([{ path: "a.ts", stamp: "1" }, { path: "odd/a.md", stamp: "7" }]);
});

test("the whole branch is asked for and back, and neither way marks a file as unseen", async () => {
  const h = harness();
  await h.opened([entry("a.ts")]);
  expect(h.lists[0].whole).toBe(false);
  h.review.toggleWhole();
  expect(h.lane()).toMatchObject({ whole: true, answered: false });
  expect(h.lists.at(-1)!.whole).toBe(true);
  await h.answerList(list([entry("a.ts"), entry("read.ts", { uncommitted: false })], "c0"));
  await h.answerFile(text(...body));
  expect(h.files.at(-1)).toMatchObject({ path: "a.ts", base: "c0" });
  expect(h.lane()).toMatchObject({ unseen: [], answered: true });
  // A refresh keeps the mode, and what changes there is news.
  await h.notify();
  expect(h.lists.at(-1)!.whole).toBe(true);
  await h.answerList(list([entry("a.ts"), entry("read.ts", { uncommitted: false, stamp: "2" })], "c0"));
  await h.answerFile(text(...body));
  expect(h.lane().unseen).toEqual(["read.ts"]);

  h.review.toggleWhole();
  expect(h.lists.at(-1)!.whole).toBe(false);
  await h.answerList(list([entry("a.ts")]));
  await h.answerFile(text(...body));
  expect(h.lane()).toMatchObject({ whole: false, unseen: [] });
});

test("a list asked for before the switch is not taken for the other one", async () => {
  const h = harness();
  await h.opened([entry("a.ts")]);
  await h.notify();
  const late = h.lists.at(-1)!;
  h.review.toggleWhole();
  late.resolve(list([]));
  await tick();
  expect(h.lane().changes!.files).toHaveLength(1);
  expect(h.lane().answered).toBe(false);
  expect(h.lists.at(-1)).toMatchObject({ whole: true });
  await h.answerList(list([entry("a.ts"), entry("b.ts")]));
  expect(h.lane().changes!.files).toHaveLength(2);
});

test("a late failure from before the switch is not told", async () => {
  const h = harness();
  await h.opened([entry("a.ts")]);
  await h.notify();
  const late = h.lists.at(-1)!;
  h.review.toggleWhole();
  late.reject(new Error("no"));
  await tick();
  expect(h.lane().problem).toBeNull();
  expect(h.lists.at(-1)).toMatchObject({ whole: true });
});

test("a file only the whole branch has gives way to one that is still to be read", async () => {
  const h = harness();
  await h.opened([entry("a.ts")]);
  h.review.toggleWhole();
  await h.answerList(list([entry("a.ts"), entry("read.ts")], "c0"));
  await h.answerFile(text(...body));
  const opening = h.review.openFile("read.ts");
  await h.answerFile(text("+x"));
  await opening;
  expect(h.lane().file!.file.path).toBe("read.ts");
  h.review.toggleWhole();
  await h.answerList(list([entry("a.ts")]));
  await h.answerFile(text(...body));
  expect(h.lane().file).toMatchObject({ file: { path: "a.ts" }, stale: false });
});

test("nothing is marked from the whole branch, and another checkout starts with what is to be read", async () => {
  const h = harness();
  await h.opened([entry("a.ts")]);
  h.review.toggleWhole();
  await h.answerList(list([entry("a.ts")]));
  await h.review.mark();
  expect(h.marks).toHaveLength(0);
  h.review.show("a", "/other");
  expect(h.lane().whole).toBe(false);
  expect(h.lists.at(-1)).toMatchObject({ root: "/other", whole: false });
});

test("without an open review on screen the whole branch is not asked for", () => {
  const h = harness();
  h.review.toggleWhole();
  expect(h.lists).toHaveLength(0);
});

const there = (files: number, total: number): InMain => ({ files, total, asOfMs: 1 });

test("how much of the branch is in main comes after the list, which never waits for it", async () => {
  const h = harness();
  h.review.show("a", "/r");
  h.review.toggle("a");
  expect(h.mains).toHaveLength(0);
  await h.answerList(list([entry("a.ts")]));
  await h.answerFile(text(...body));
  expect(h.lane()).toMatchObject({ inMain: null, loading: false });
  expect(h.mains.map(({ root }) => root)).toEqual(["/r"]);
  h.mains[0].resolve(there(1, 1));
  await tick();
  expect(h.lane().inMain).toEqual(there(1, 1));
});

test("however often the review changes, main is asked about once at a time and once more at the end", async () => {
  const h = harness();
  await h.opened([entry("a.ts")]);
  for (let i = 0; i < 3; i++) {
    await h.notify();
    await h.answerList(list([entry("a.ts")]));
    await h.answerFile(text(...body));
  }
  expect(h.mains).toHaveLength(1);
  h.mains[0].resolve(there(0, 1));
  await tick();
  expect(h.mains).toHaveLength(2);
  h.mains[1].resolve(there(1, 1));
  await tick();
  expect(h.mains).toHaveLength(2);
  expect(h.lane().inMain).toEqual(there(1, 1));
});

test("what could not be compared with main is not told from an older answer", async () => {
  const h = harness();
  await h.opened([entry("a.ts")]);
  h.mains[0].resolve(there(1, 1));
  await tick();
  await h.notify();
  await h.answerList(list([entry("a.ts")]));
  h.mains[1].reject(new Error("no"));
  await tick();
  expect(h.lane()).toMatchObject({ inMain: null, problem: null });
});

test("an answer about another checkout is not shown", async () => {
  const h = harness();
  await h.opened([entry("a.ts")]);
  h.review.show("a", "/other");
  h.mains[0].resolve(there(1, 1));
  await tick();
  expect(h.lane()).toMatchObject({ root: "/other", inMain: null });
});

// ---- documents read from another checkout than the code ----

test("documents of another checkout are listed and read there, without waiting for the code's changes", async () => {
  const h = harness();
  h.review.show("a", "/code", "/docs");
  h.review.toggle("a");
  // The documents do not wait for the changes.
  expect(h.docLists.map(({ root }) => root)).toEqual(["/docs"]);
  expect(h.lists.map(({ root }) => root)).toEqual(["/code"]);
  await h.answerDocs([docEntry("odd/sol-1.md")]);
  expect(h.docViews).toHaveLength(1);
  expect(h.docViews[0]).toMatchObject({ root: "/docs", path: "odd/sol-1.md" });
  await h.answerDoc(docText("# One"));
  expect(h.lane()).toMatchObject({ root: "/code", docRoot: "/docs", changes: null, doc: { entry: { path: "odd/sol-1.md" } } });
  // The code is read from its own checkout.
  await h.answerList(list([entry("a.ts")]));
  expect(h.files.at(-1)).toMatchObject({ root: "/code", path: "a.ts" });
  expect(h.lane().doc).toMatchObject({ entry: { path: "odd/sol-1.md" } });
});

test("the docRoot of a lane is its root unless told otherwise", async () => {
  const h = harness();
  h.review.show("a", "/r");
  h.review.toggle("a");
  expect(h.lane()).toMatchObject({ root: "/r", docRoot: "/r" });
  h.review.show("a", "/r", undefined);
  expect(h.lane()).toMatchObject({ root: "/r", docRoot: "/r" });
});

test("moving the code to another checkout keeps the documents of the same docRoot, and resets the code", async () => {
  const h = harness();
  h.review.show("a", "/code1", "/docs");
  h.review.toggle("a");
  await h.answerList(list([entry("a.ts")]));
  await h.answerFile(text(...body));
  await h.answerDocs([docEntry("odd/x.md"), docEntry("odd/y.md")]);
  await h.answerDoc(docText("# X"));
  h.review.docScrolled(120, { key: "k", offset: 4 });
  h.review.show("a", "/code2", "/docs");
  expect(h.lane()).toMatchObject({
    root: "/code2",
    docRoot: "/docs",
    changes: null,
    file: null,
    docs: [docEntry("odd/x.md"), docEntry("odd/y.md")],
    doc: { entry: { path: "odd/x.md" }, scrollTop: 120, place: { key: "k", offset: 4 } },
    docsAnswered: true,
  });
  await h.answerList(list([entry("b.ts")], "c2"));
  await h.answerFile(text(...body));
  await h.answerDocs([docEntry("odd/x.md"), docEntry("odd/y.md")]);
  // Nothing about the document changed: it is not read again.
  expect(h.docViews).toHaveLength(1);
  expect(h.lane()).toMatchObject({
    root: "/code2",
    changes: { base: { commit: "c2" } },
    file: { file: { path: "b.ts" } },
    doc: { entry: { path: "odd/x.md" }, scrollTop: 120 },
  });
});

test("an answer for a docRoot or a root the lane has left never lands", async () => {
  const h = harness();
  h.review.show("a", "/code1", "/docs1");
  h.review.toggle("a");
  h.review.show("a", "/code2", "/docs2");
  expect(h.docLists.map(({ root }) => root)).toEqual(["/docs1", "/docs2"]);
  // The old ones come late.
  h.docLists[0].resolve([docEntry("odd/old.md")]);
  h.lists[0].resolve(list([entry("old.ts")]));
  await tick();
  expect(h.lane()).toMatchObject({ docs: [], doc: null, changes: null });
  h.docLists[1].resolve([docEntry("odd/new.md")]);
  await tick();
  h.docViews.at(-1)!.resolve(docText("# New"));
  await tick();
  expect(h.lane()).toMatchObject({ docs: [docEntry("odd/new.md")], doc: { entry: { path: "odd/new.md" } }, changes: null });
  // A late text of the old docRoot, too.
  h.review.show("a", "/code2", "/docs3");
  h.docViews[0]?.resolve(docText("# Late"));
  await tick();
  expect(h.lane()).toMatchObject({ docRoot: "/docs3", doc: null, docs: [] });
});

test("without a docRoot, another root resets the documents as before", async () => {
  const h = harness();
  h.review.show("a", "/rootA");
  h.review.toggle("a");
  await h.answerList(list([entry("a.ts")]));
  await h.answerFile(text(...body));
  await h.answerDocs([docEntry("odd/x.md")]);
  await h.answerDoc(docText("# X"));
  expect(h.lane().doc).not.toBeNull();
  h.review.show("a", "/rootB");
  expect(h.lane()).toMatchObject({ root: "/rootB", docRoot: "/rootB", docs: [], doc: null, changes: null, docsAnswered: false });
  expect(h.docViews.at(-1)).toMatchObject({ root: "/rootA" });
});

const looseDoc = (path: string, text = "# Plan", stamp = "1"): LooseDoc => ({
  path, root: "/p", name: path.split("/").at(-1)!, repo: null, stamp, text,
});

/** Lane `a` in a folder without a repository, with the document at `/p/a.md` open. */
async function withLoose() {
  const h = harness();
  h.review.show("a", null);
  h.review.toggle("a");
  void h.review.openLoose("a", "/p/a.md");
  h.loose[0].resolve(looseDoc("/p/a.md"));
  await tick();
  return h;
}

test("a document opened by its path is shown in a lane without a repository", async () => {
  const h = await withLoose();
  expect(h.loose[0]).toMatchObject({ path: "/p/a.md", seen: null });
  expect(h.lane()).toMatchObject({ open: true, looseProblem: null, loose: { doc: { path: "/p/a.md", text: "# Plan" }, scrollTop: 0 } });
});

test("opening a document by its path opens a hidden review", async () => {
  const h = harness();
  h.review.show("a", null);
  h.review.toggle("a");
  h.review.toggle("a");
  void h.review.openLoose("a", "/p/a.md");
  h.loose[0].resolve(looseDoc("/p/a.md"));
  await tick();
  expect(h.lane().open).toBe(true);
});

test("hiding the review and showing it again keeps the document and its place, and so does opening it again", async () => {
  const h = await withLoose();
  h.review.looseScrolled("a", "/p/a.md", 120, { key: "k", offset: -4 });
  h.review.toggle("a");
  h.review.show(null, null);
  h.review.toggle("a");
  h.review.show("a", null);
  const place = { scrollTop: 120, place: { key: "k", offset: -4 } };
  expect(h.lane()).toMatchObject({ open: true, loose: place });
  void h.review.openLoose("a", "/p/a.md");
  h.loose.at(-1)!.resolve(looseDoc("/p/a.md", "# Other", "2"));
  await tick();
  expect(h.lane().loose).toMatchObject({ ...place, doc: { text: "# Other" } });
});

test("a change of folder or checkout keeps the document opened by its path", async () => {
  const h = await withLoose();
  h.review.show("a", "/r");
  h.review.show("a", "/other");
  expect(h.lane()).toMatchObject({ root: "/other", loose: { doc: { path: "/p/a.md" } } });
});

test("of two clicks the last one stays, whichever is read first", async () => {
  for (const order of [[1, 2], [2, 1]]) {
    const h = await withLoose();
    void h.review.openLoose("a", "/p/b.md");
    void h.review.openLoose("a", "/p/c.md");
    for (const i of order) {
      h.loose[i].resolve(looseDoc(h.loose[i].path));
      await tick();
    }
    expect(h.lane().loose!.doc.path).toBe("/p/c.md");
  }
});

test("a document still being looked for keeps the turn of its click, and one that is not there changes nothing", async () => {
  const h = await withLoose();
  let found!: (path: string | null) => void;
  const slow = h.review.openLoose("a", new Promise((done) => (found = done)));
  expect(await h.review.openLoose("a", Promise.resolve(null))).toBe(false);
  const last = h.review.openLoose("a", "/p/c.md");
  h.loose[1].resolve(looseDoc("/p/c.md"));
  expect(await last).toBe(true);
  found("/p/b.md");
  expect(await slow).toBe(false);
  expect(h.loose).toHaveLength(2);
  expect(h.lane().loose!.doc.path).toBe("/p/c.md");
});

test("a document picked in the tree takes the place of the one opened by its path, even of one still being read", async () => {
  const h = harness();
  await h.opened([entry("a.ts")]);
  const picked: DocEntry = { path: "odd/a.md", source: "worktree", matches: true, changed: false, recentMs: 1, notInMain: false, stamp: "1" };
  await h.answerDocs([picked]);
  await h.answerDoc({ text: "# A" });
  void h.review.openLoose("a", "/p/a.md");
  h.loose[0].resolve(looseDoc("/p/a.md"));
  await tick();
  expect(h.lane().loose).not.toBeNull();
  void h.review.openLoose("a", "/p/b.md");
  void h.review.openDoc("odd/a.md");
  h.loose[1].resolve(looseDoc("/p/b.md"));
  await tick();
  expect(h.lane()).toMatchObject({ loose: null, doc: { entry: { path: "odd/a.md" } } });
});

test("a change on disk of a document opened by its path is shown, and keeps the place", async () => {
  const h = await withLoose();
  h.review.looseScrolled("a", "/p/a.md", 80, null);
  void h.review.refreshLoose("a");
  expect(h.loose[1]).toMatchObject({ path: "/p/a.md", seen: "1" });
  h.loose[1].resolve(null);
  await tick();
  expect(h.lane().loose!.doc.text).toBe("# Plan");
  void h.review.refreshLoose("a");
  h.loose[2].resolve(looseDoc("/p/a.md", "# New", "2"));
  await tick();
  expect(h.lane().loose).toMatchObject({ doc: { text: "# New", stamp: "2" }, scrollTop: 80 });
});

test("a refresh that ends after another document was opened changes nothing", async () => {
  const h = await withLoose();
  void h.review.refreshLoose("a");
  void h.review.openLoose("a", "/p/b.md");
  h.loose[2].resolve(looseDoc("/p/b.md"));
  await tick();
  h.loose[1].resolve(looseDoc("/p/a.md", "# New", "2"));
  await tick();
  expect(h.lane().loose!.doc.path).toBe("/p/b.md");
});

test("a document opened by its path that goes away keeps its text", async () => {
  const h = await withLoose();
  void h.review.refreshLoose("a");
  h.loose[1].reject(new Error("gone"));
  await tick();
  expect(h.lane()).toMatchObject({ loose: { doc: { text: "# Plan" } }, looseProblem: null });
});

test("a document that cannot be read says so until the review is hidden or another one opens", async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  const h = await withLoose();
  void h.review.openLoose("a", "/p/big.md");
  h.loose[1].reject(new Error("too large"));
  await tick();
  expect(h.lane()).toMatchObject({ open: true, loose: null, looseProblem: LOOSE_UNREADABLE });
  h.review.toggle("a");
  expect(h.lane().looseProblem).toBeNull();
  void h.review.openLoose("a", "/p/big.md");
  h.loose[2].reject(new Error("too large"));
  await tick();
  void h.review.openLoose("a", "/p/a.md");
  h.loose[3].resolve(looseDoc("/p/a.md"));
  await tick();
  expect(h.lane()).toMatchObject({ loose: { doc: { path: "/p/a.md" } }, looseProblem: null });
});

test("a document opened by its path does not hold back the switch to a new worktree", async () => {
  const h = await withLoose();
  const checkout = { root: "/w", name: null, branch: "b", detached: null, activityMs: 0 };
  expect(h.review.offer("a", checkout)).toBe(false);
});

test("a lane that is gone gets no document", async () => {
  const h = await withLoose();
  void h.review.openLoose("a", "/p/b.md");
  h.review.forget("a");
  h.loose[1].resolve(looseDoc("/p/b.md"));
  await tick();
  expect(h.review.state().lanes).toEqual({});
});

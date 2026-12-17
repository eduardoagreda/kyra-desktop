import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { Changes, DocEntry, FileView, Repo } from "../../platform/review";
import { createOnScreen } from "./onscreen";
import { createReview } from "./review";

const tick = () => new Promise((resolve) => setTimeout(resolve, 0));
const repo = (root: string): Repo => {
  const current = { root, name: null, branch: "main", detached: null, activityMs: 0 };
  return { mainRoot: root, current, checkouts: [current] };
};
const changes: Changes = {
  base: { commit: "c", label: "main", unusual: false },
  head: "h", documents: [],
  files: [{ path: "a.ts", oldPath: null, kind: "modified", uncommitted: true, added: 1, removed: 0, stamp: "1" }],
};
const file: FileView = { kind: "text", lines: [{ kind: "add", old: null, new: 1, text: "a" }], partial: false };

/** The real review over a backend that answers at once; each question about a repo is answered by the test. */
function harness(
  docs: DocEntry[] = [],
  rootOf?: (laneId: string, repo: Repo) => string,
  docRootOf?: (laneId: string, root: string) => string,
) {
  const asked: { folder: string; resolve: (repo: Repo | null) => void; reject: (error: Error) => void }[] = [];
  const failures: (string | null)[] = [];
  const lookings: (string | null)[] = [];
  const watched: string[] = [];
  const review = createReview(
    {
      changes: async () => changes,
      file: async () => file,
      inMain: async () => null,
      mark: async () => {},
      watch: async (root) => void watched.push(root),
      unwatch: async () => void watched.push("-"),
      docs: async () => docs,
      doc: async () => ({ text: "", before: null, against: null }),
      forget: async () => {},
    },
    () => {},
  );
  const show = vi.spyOn(review, "show");
  const onScreen = createOnScreen(
    ([folder]) =>
      new Promise((resolve, reject) => asked.push({ folder, resolve: (found) => resolve([found]), reject })),
    review,
    (laneId) => failures.push(laneId),
    (laneId) => lookings.push(laneId),
    rootOf,
    docRootOf,
  );
  async function answer(found: Repo | null, index = asked.length - 1) {
    asked[index].resolve(found);
    await tick();
  }
  /** Lanes as `id: folder`. */
  const update = (shown: string | null, folders: Record<string, string>) =>
    onScreen.update(Object.entries(folders).map(([id, folder]) => ({ id, folder })), shown);
  return {
    review, onScreen, asked, failures, lookings, watched, show, answer, update,
    lane: (id = "a") => review.state().lanes[id],
    folders: () => asked.map((question) => question.folder),
    saidNoRepo: () => show.mock.calls.filter(([id, root]) => id !== null && root === null).length,
  };
}

beforeEach(() => void vi.spyOn(console, "error").mockImplementation(() => {}));
afterEach(() => vi.restoreAllMocks());

test("the review of the lane on screen is on from the start, and only that lane is asked about", async () => {
  const h = harness();
  h.update("a", { a: "/r/sub", b: "/x" });
  expect(h.folders()).toEqual(["/r/sub"]);
  expect(h.lane()).toMatchObject({ open: true, root: null, problem: null });
  await h.answer(repo("/r"));
  expect(h.lane()).toMatchObject({ root: "/r", changes, file: { view: file } });
  expect([h.watched, h.lane("b")]).toEqual([["/r"], undefined]);
});

test("without a lane on screen nothing opens", () => {
  const h = harness();
  h.update(null, { a: "/r" });
  expect(h.onScreen.toggle(false)).toBe(false);
  expect([h.review.state().lanes, h.asked.length]).toEqual([{}, 0]);
});

test("the same folder is asked about once", async () => {
  const h = harness();
  h.update("a", { a: "/r" });
  for (let i = 0; i < 5; i++) h.update("a", { a: "/r" });
  await h.answer(repo("/r"));
  for (let i = 0; i < 5; i++) h.update("a", { a: "/r" });
  expect(h.asked).toHaveLength(1);
});

test("a lane that moves keeps what it shows until its new checkout is known", async () => {
  const h = harness();
  h.update("a", { a: "/r" });
  await h.answer(repo("/r"));
  h.update("a", { a: "/r/sub" });
  expect(h.folders()).toEqual(["/r", "/r/sub"]);
  await h.answer(repo("/r"));
  expect(h.lane()).toMatchObject({ root: "/r", changes });
  expect(h.watched).toEqual(["/r"]);
  h.update("a", { a: "/other" });
  expect(h.lane().changes).toEqual(changes);
  await h.answer(repo("/other"));
  expect(h.lane().root).toBe("/other");
  expect(h.saidNoRepo()).toBe(0);
});

test("only the answer about the folder the lane is in now counts", async () => {
  const h = harness();
  h.update("a", { a: "/one" });
  h.update("a", { a: "/two" });
  await h.answer(repo("/two"), 1);
  await h.answer(null, 0);
  expect(h.lane()).toMatchObject({ root: "/two", problem: null });
});

test("a folder outside any repo says so, and is asked about again in case it becomes one", async () => {
  const h = harness();
  h.update("a", { a: "/tmp" });
  expect(h.saidNoRepo()).toBe(0);
  await h.answer(null);
  expect(h.lane()).toMatchObject({ root: null, problem: "Not a git repository" });
  h.update("a", { a: "/tmp" });
  h.update("a", { a: "/tmp" });
  expect(h.asked).toHaveLength(2);
  await h.answer(repo("/tmp"));
  expect(h.lane()).toMatchObject({ root: "/tmp", problem: null });
});

test("a question that fails erases nothing, is told and is asked again", async () => {
  const h = harness();
  h.update("a", { a: "/r" });
  h.asked[0].reject(new Error("x"));
  await tick();
  expect([h.failures.at(-1), h.saidNoRepo()]).toEqual(["a", 0]);
  h.update("a", { a: "/r" });
  await h.answer(repo("/r"));
  expect([h.failures.at(-1), h.lane().root]).toEqual([null, "/r"]);
  h.update("a", { a: "/r/sub" });
  h.asked[2].reject(new Error("x"));
  await tick();
  expect(h.lane()).toMatchObject({ root: "/r", changes });
  h.update("a", { a: "/r/sub" });
  expect(h.asked).toHaveLength(4);
});

test("a failed lookup is forgotten when the lane goes back to a folder whose checkout is known", async () => {
  const h = harness();
  h.update("a", { a: "/r" });
  await h.answer(repo("/r"));
  h.update("a", { a: "/r/sub" });
  h.asked[1].reject(new Error("x"));
  await tick();
  expect(h.failures.at(-1)).toBe("a");
  h.update("a", { a: "/r" });
  expect([h.failures.at(-1), h.asked.length]).toEqual([null, 2]);
});

test("going to another lane stops the first, and coming back shows it at once without asking", async () => {
  const h = harness();
  const lanes = { a: "/r", b: "/x" };
  h.update("a", lanes);
  await h.answer(repo("/r"));
  h.update("b", lanes);
  expect(h.watched).toEqual(["/r", "-"]);
  await h.answer(repo("/x"));
  h.update("a", lanes);
  expect(h.watched).toEqual(["/r", "-", "/x", "-", "/r"]);
  expect(h.folders()).toEqual(["/r", "/x"]);
});

test("an answer for a lane that is no longer on screen is not shown on another", async () => {
  const h = harness();
  const lanes = { a: "/r", b: "/x" };
  h.update("a", lanes);
  h.update("b", lanes);
  await h.answer(repo("/r"), 0);
  expect(h.watched).toEqual([]);
  h.update("a", lanes);
  await h.answer(repo("/r"));
  expect(h.lane().root).toBe("/r");
});

test("a hidden review asks and watches nothing until it is shown again, with the same file at its place", async () => {
  const h = harness();
  const lanes = { a: "/r", b: "/x" };
  h.update("a", lanes);
  await h.answer(repo("/r"));
  h.onScreen.scrolled("a", "a.ts", 50);
  expect(h.onScreen.toggle(true)).toBe(false);
  expect([h.lane().open, h.watched]).toEqual([false, ["/r", "-"]]);
  h.update("a", { ...lanes, a: "/r/sub" });
  h.update("b", lanes);
  h.update("a", lanes);
  expect([h.lane().open, h.lane("b").open, h.folders()]).toEqual([false, true, ["/r", "/x"]]);
  expect(h.onScreen.toggle(false)).toBe(true);
  expect(h.lane()).toMatchObject({ open: true, root: "/r", changes, file: { scrollTop: 50 } });
  expect([h.watched.at(-1), h.folders()]).toEqual(["/r", ["/r", "/x", "/r"]]);
});

test("a review with nothing on screen stays on, and looks again where the lane is", async () => {
  const h = harness();
  h.update("a", { a: "/r" });
  await h.answer(repo("/r"));
  expect(h.onScreen.toggle(false)).toBe(true);
  expect([h.lane().open, h.watched, h.asked.length]).toEqual([true, ["/r"], 2]);
});

test("nothing is asked or watched while the window is hidden", async () => {
  const h = harness();
  h.onScreen.visible(false);
  h.update("a", { a: "/r" });
  h.update("a", { a: "/r" });
  expect(h.asked).toHaveLength(0);
  h.onScreen.visible(true);
  await h.answer(repo("/r"));
  expect([h.asked.length, h.watched]).toEqual([1, ["/r"]]);
  h.onScreen.visible(false);
  h.update("a", { a: "/r/sub" });
  expect([h.asked.length, h.watched]).toEqual([1, ["/r", "-"]]);
});

test("the review of a lane that was removed is forgotten", async () => {
  const h = harness();
  h.update("a", { a: "/r", b: "/x" });
  await h.answer(repo("/r"));
  h.update(null, { b: "/x" });
  expect(h.review.state().lanes).toEqual({});
  expect(h.watched.at(-1)).toBe("-");
});

test("a scroll reaches only the lane and the file it was made on", async () => {
  const h = harness();
  const lanes = { a: "/r", b: "/x" };
  h.update("a", lanes);
  await h.answer(repo("/r"));
  h.update("b", lanes);
  await h.answer(repo("/x"));
  h.onScreen.scrolled("a", "a.ts", 50);
  h.onScreen.scrolled("b", "other.ts", 60);
  expect([h.lane("a").file!.scrollTop, h.lane("b").file!.scrollTop]).toEqual([0, 0]);
  h.onScreen.scrolled("b", "a.ts", 70);
  expect(h.lane("b").file!.scrollTop).toBe(70);
});

test("a lane that moves while its old files are on screen is being looked for until the answer", async () => {
  const h = harness();
  h.update("a", { a: "/r" });
  // Nothing was on screen yet: nothing to say.
  expect(h.lookings).toEqual([]);
  await h.answer(repo("/r"));
  h.update("a", { a: "/s" });
  expect(h.lookings).toEqual(["a"]);
  await h.answer(repo("/s"));
  expect(h.lookings).toEqual(["a", null]);
  expect(h.lane()).toMatchObject({ root: "/s" });
});

test("a lookup that fails or is replaced by another is not being waited for any more", async () => {
  const h = harness();
  h.update("a", { a: "/r" });
  await h.answer(repo("/r"));
  h.update("a", { a: "/s" });
  h.asked[1].reject(new Error("no"));
  await tick();
  expect(h.lookings).toEqual(["a", null]);
  h.update("a", { a: "/t" });
  h.update(null, { a: "/t" });
  expect(h.lookings).toEqual(["a", null, "a", null]);
});

test("a lane that comes on screen for the first time is not being looked for", async () => {
  const h = harness();
  h.update("a", { a: "/r", b: "/s" });
  await h.answer(repo("/r"));
  h.update("b", { a: "/r", b: "/s" });
  expect(h.lookings).toEqual([]);
});

test("the scroll of a document is kept for the lane and the document on screen only", async () => {
  const doc: DocEntry = { path: "odd/a.md", oldPath: null, source: "worktree", matches: true, changed: false, recentMs: 1, notInMain: false, stamp: "1" };
  const h = harness([doc]);
  h.update("a", { a: "/r", b: "/s" });
  await h.answer(repo("/r"));
  await tick();
  expect(h.lane().doc).toMatchObject({ entry: { path: "odd/a.md" }, scrollTop: 0 });
  h.onScreen.docScrolled("b", "odd/a.md", 10);
  h.onScreen.docScrolled("a", "odd/other.md", 20);
  expect(h.lane().doc?.scrollTop).toBe(0);
  h.onScreen.docScrolled("a", "odd/a.md", 30);
  expect(h.lane().doc?.scrollTop).toBe(30);
});

test("the checkout a lane reviews is the one rootOf says of the repo around its folder", async () => {
  const choices: Record<string, string> = { a: "/r-wt" };
  const h = harness([], (id, found) => choices[id] ?? found.current.root);
  h.update("a", { a: "/r" });
  await h.answer(repo("/r"));
  expect(h.lane()).toMatchObject({ root: "/r-wt" });
  expect(h.watched).toEqual(["/r-wt"]);
});

test("a new choice moves the lane without asking git again", async () => {
  const choices: Record<string, string> = {};
  const h = harness([], (id, found) => choices[id] ?? found.current.root);
  h.update("a", { a: "/r" });
  await h.answer(repo("/r"));
  choices.a = "/r-wt";
  h.onScreen.refresh();
  await tick();
  expect(h.lane()).toMatchObject({ root: "/r-wt", changes });
  expect(h.asked).toHaveLength(1);
  delete choices.a;
  h.onScreen.refresh();
  await tick();
  expect(h.lane()).toMatchObject({ root: "/r" });
});

test("a repo learned some other way stands for asking, and replaces an older one", async () => {
  const h = harness();
  h.onScreen.seen([{ id: "a", folder: "/r", repo: repo("/r") }]);
  h.update("a", { a: "/r" });
  await tick();
  expect([h.asked.length, h.lane()]).toEqual([0, expect.objectContaining({ root: "/r" })]);
  h.onScreen.seen([{ id: "a", folder: "/r", repo: repo("/moved") }]);
  await tick();
  expect(h.lane()).toMatchObject({ root: "/moved" });
});

test("the documents are read from where the lane says, and from the code's checkout by default", async () => {
  let docRoot: string | null = null;
  const h = harness([], undefined, (_, root) => docRoot ?? root);
  h.update("a", { a: "/r" });
  await h.answer(repo("/r"));
  expect(h.lane()).toMatchObject({ root: "/r", docRoot: "/r" });
  docRoot = "/api";
  h.onScreen.refresh();
  expect(h.show.mock.calls.at(-1)).toEqual(["a", "/r", "/api"]);
  expect(h.lane()).toMatchObject({ root: "/r", docRoot: "/api" });
});

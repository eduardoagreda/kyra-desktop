// @vitest-environment happy-dom
import { flushSync, mount, tick, unmount } from "svelte";
import { afterEach, beforeEach, expect, test } from "vitest";
import type { ChangedFile } from "../../platform/review";
import { setLanguage } from "../../i18n/language.svelte";
import { isHeld, returnsToTerminal } from "./focus";
import type { LaneReview } from "./review";
import ReviewArea from "./ReviewArea.svelte";

// Not a language: no color, so no worker.
const entry = (path: string, uncommitted = true): ChangedFile => ({
  path, oldPath: null, kind: "modified", uncommitted, added: 1, removed: 0, stamp: "1",
});
const changes = (...files: ChangedFile[]) => ({ base: { commit: "c", label: "main", unusual: false }, head: "h", documents: [], files });
const open = (path: string): LaneReview["file"] => ({
  file: entry(path),
  view: { kind: "text", partial: false, lines: [{ kind: "add", old: null, new: 1, text: path }] },
  stale: false,
  scrollTop: 0,
});

const docHandlers = { onOpenDoc() {}, onDocScrolled() {}, onWeb() {}, loadImage: async () => null };
let review = $state.raw<LaneReview>(null!);
let lost = 0;
let mark: () => Promise<void>;
let repo = $state<string | null>(null);
let codeRepo = $state<{ name: string; color: string } | null>(null);
let app: Record<string, unknown>;
beforeEach(() => {
  lost = 0;
  mark = async () => {};
  repo = null;
  codeRepo = null;
  review = {
    open: true, root: "/r", docRoot: "/r", changes: changes(entry("a.txt"), entry("b.txt")), file: open("a.txt"),
    unseen: [], problem: null, loading: false, answered: true,
    docs: [], doc: null, unseenDocs: [], docsProblem: null, docsAnswered: true, offered: null, whole: false, inMain: null, loose: null, looseProblem: null,
  };
  app = mount(ReviewArea, {
    target: document.body,
    props: {
      get review() {
        return review;
      },
      get repo() {
        return repo;
      },
      get codeRepo() {
        return codeRepo;
      },
      failed: false, onOpen() {}, onScrolled() {}, onFocusLost: () => lost++, onMark: () => mark(), ...docHandlers,
    },
  });
  flushSync();
});
afterEach(() => {
  setLanguage("en");
  unmount(app);
});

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
  expect(groupOf(document.activeElement)).toBe("Committed on this branch · 1");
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
  expect(groupOf(button("b.txt"))).toBe("Committed · 1");
});

test("when marking empties the review the button is gone and the keyboard goes back to the terminal", async () => {
  markButton().focus();
  await change({ changes: changes(), file: null });
  expect(lost).toBe(0);
  // After its settling time the workspace takes the area away; what had the focus is then gone.
  unmount(app);
  expect(isHeld(document)).toBe(false);
  expect(returnsToTerminal({ open: false, held: isHeld(document), dialog: false })).toBe(true);
  app = mount(ReviewArea, { target: document.body, props: { review, failed: false, onOpen() {}, onScrolled() {}, onFocusLost() {}, onMark: async () => {}, ...docHandlers } });
});

const matching = { path: "odd/a.md", oldPath: null, source: "worktree", matches: true, changed: false, recentMs: 1, notInMain: false, stamp: "1" } as const;
const markButtons = () => [...document.querySelectorAll("button")].filter((b) => b.textContent === "Mark as reviewed");

test("with code and no documents it says there are none, next to the code", async () => {
  expect(document.body.textContent).toContain("No feature documents in this repo");
  expect(markButtons()).toHaveLength(1);
  expect(document.querySelector(".changes")).not.toBeNull();
  expect(document.querySelector(".review.solo")).toBeNull();
});

test("with documents and no code they have the whole area, and there is nothing to mark", async () => {
  await change({
    changes: changes(), file: null, docs: [matching],
    doc: { entry: matching, view: { text: "# Plan" }, scrollTop: 0, chosen: false },
  });
  expect(document.querySelector(".changes")).toBeNull();
  expect(markButtons()).toHaveLength(0);
  expect(document.querySelector(".review.solo")).not.toBeNull();
  expect(document.querySelector("h1")?.textContent).toBe("Plan");
  expect(document.body.textContent).not.toContain("No feature documents");
});

test("with only documents changed they can be marked, and the keyboard goes to the document once they are", async () => {
  const doc = { entry: matching, view: { text: "# Plan" }, scrollTop: 0, chosen: false };
  await change({ changes: { ...changes(), documents: [entry("odd/a.md")] }, file: null, docs: [matching], doc });
  expect(document.querySelector(".changes")).toBeNull();
  expect(markButtons()).toHaveLength(1);
  markButtons()[0].focus();
  await change({ changes: changes(), file: null, docs: [matching], doc });
  expect(markButtons()).toHaveLength(0);
  expect(document.activeElement).toBe(document.querySelector("article.doc"));
});

test("a git problem is still said when the documents have the whole area", async () => {
  await change({ changes: null, file: null, root: null, problem: "Not a git repository", docs: [matching] });
  expect(document.querySelector("[role=alert]")?.textContent).toBe("Not a git repository");
});

test("the code and the documents come back together when changes arrive again", async () => {
  await change({ changes: changes(), file: null, docs: [matching] });
  await change({ changes: changes(entry("a.txt")), file: open("a.txt") });
  expect(markButtons()).toHaveLength(1);
  expect(document.querySelector("button.current")).not.toBeNull();
});

const docOf = (path: string) => ({
  entry: { ...matching, path }, view: { text: `# ${path}` }, scrollTop: 0, chosen: false,
});
const article = () => document.querySelector<HTMLElement>("article.doc");

test("another document takes the keyboard from the one before, and with none left the terminal does", async () => {
  await change({ docs: [matching, { ...matching, path: "odd/b.md" }], doc: docOf("odd/a.md") });
  article()!.focus();
  await change({ doc: docOf("odd/b.md") });
  expect(document.activeElement).toBe(article());
  expect(lost).toBe(0);
  await change({ docs: [], doc: null });
  expect(lost).toBe(1);
});

test("the whole branch says so and has nothing to mark", async () => {
  expect(document.querySelector("h1")?.textContent).toBe("Changes vs main");
  expect(document.querySelector("button.mark")).not.toBeNull();
  await change({ whole: true });
  expect(document.querySelector("h1")?.textContent).toBe("Whole branch vs main");
  expect(document.querySelector("button.mark")).toBeNull();
});

test("with only documents changed, the whole branch leaves no empty bar where the button was", async () => {
  await change({ changes: { ...changes(), documents: [entry("odd/plan.md")] }, file: null });
  expect(document.querySelector(".solo-mark button.mark")).not.toBeNull();
  await change({ whole: true });
  expect(document.querySelector(".solo-mark")).toBeNull();
});

test("the header says how many files changed, and each group how many of them are its own", async () => {
  const count = () => document.querySelector(".changes header .file-count")?.textContent;
  const titles = () => Array.from(document.querySelectorAll(".files h3"), (title) => title.textContent);
  const { base, files } = changes(entry("a.txt"), entry("b.txt", false), entry("c.txt", false));
  // The documents are in their own pane: they are not among the files listed, nor counted.
  await change({ changes: { base, files, head: "h", documents: [entry("odd/plan.md")] } });
  expect(count()).toBe("3 files");
  expect(titles()).toEqual(["Uncommitted · 1", "Committed on this branch · 2"]);
  await change({ whole: true });
  expect(count()).toBe("3 files");
  // Without a line to count, as with an image, the files still are.
  await change({ whole: false, changes: changes({ ...entry("a.png"), added: null, removed: null }) });
  expect(count()).toBe("1 file");
});

test("the header says whether the branch is in main once it is known", async () => {
  const tag = () => document.querySelector<HTMLElement>(".changes header .in-main");
  expect(tag()).toBeNull();
  await change({ inMain: { files: 1, total: 2, asOfMs: null } });
  expect(tag()?.textContent).toBe("1 of 2 in main");
  expect(tag()?.title).toBe("The whole branch compared with main");
});

test("the header names the repo when it is not the terminal's, with code or with documents alone", async () => {
  const title = () => document.querySelector(".review h1")?.textContent ?? null;
  const own = title()!;
  repo = "jobs";
  await change({});
  expect(title()).toBe(`jobs · ${own}`);
  await change({ changes: changes(), file: null });
  expect(title()).toBe("jobs");
  repo = null;
  await change({});
  expect(title()).toBeNull();
});

test("when the SOL has code in several repos, the header of the code names its repo in its color", async () => {
  const header = () => document.querySelector<HTMLElement>(".code header")!;
  expect(header().querySelector(".repo-name")).toBeNull();
  codeRepo = { name: "web", color: "#4fb3ff" };
  flushSync();
  expect(header().querySelector(".repo-name")?.textContent).toBe("web·");
  expect(header().classList.contains("repo")).toBe(true);
  expect(header().style.getPropertyValue("--repo")).toBe("#4fb3ff");
});

test("the review, its list and its code are in Spanish when the language is, and follow it live", async () => {
  expect(document.querySelector("section.changes")?.getAttribute("aria-label")).toBe("Review");
  setLanguage("es");
  flushSync();
  await tick();
  expect(document.querySelector("section.changes")?.getAttribute("aria-label")).toBe("Revisión");
  expect(document.querySelector(".file-count")?.textContent).toBe("2 archivos");
  expect(document.querySelector("button.mark")?.textContent).toBe("Marcar como revisado");
  expect(document.querySelector("h1")?.textContent).toBe("Cambios vs main");
  expect(document.querySelector("nav.files")?.getAttribute("aria-label")).toBe("Archivos con cambios");
  expect(document.querySelector("section.code")?.getAttribute("aria-label")).toBe("Código");
  expect(document.querySelector("button[aria-label='Cambio anterior']")).not.toBeNull();
  await change({ problem: "Not a git repository" });
  expect(document.querySelector("[role=alert]")?.textContent).toBe("No es un repositorio git");
});

const loose = { doc: { path: "/p/a.md", root: "/p", name: "a.md", repo: null, stamp: "1", text: "# Plan" }, scrollTop: 0 };

test("a document opened by its path in a lane without a repo does not say there is none", async () => {
  await change({ root: null, docRoot: null, changes: null, file: null, problem: "Not a git repository", loose });
  expect(document.body.textContent).toContain("Plan");
  expect(document.body.textContent).not.toContain("Not a git repository");
});

test("a document opened by its path leaves the code where it is", async () => {
  await change({ loose });
  expect(button("a.txt")).not.toBeNull();
  expect(document.querySelector("article.doc h1")?.textContent).toBe("Plan");
});

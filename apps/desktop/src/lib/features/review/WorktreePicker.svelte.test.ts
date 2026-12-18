// @vitest-environment happy-dom
import { flushSync, mount, unmount } from "svelte";
import { afterEach, expect, test } from "vitest";
import { setLanguage } from "../../i18n/language.svelte";
import WorktreePicker from "./WorktreePicker.svelte";

afterEach(() => setLanguage("en"));

const nothing = { picker: null, offered: null, note: null, onPick() {}, onAccept() {} };

test("the switch to the whole branch is there without worktrees to pick, and leaves the focus where it was", () => {
  let asked = 0;
  const app = mount(WorktreePicker, {
    target: document.body,
    props: { ...nothing, whole: "Show whole branch", onWhole: () => asked++ },
  });
  flushSync();
  const button = document.querySelector("button")!;
  expect(button.textContent).toBe("Show whole branch");
  const press = new MouseEvent("mousedown", { bubbles: true, cancelable: true });
  button.dispatchEvent(press);
  expect(press.defaultPrevented).toBe(true);
  button.click();
  expect(asked).toBe(1);
  void unmount(app);
});

test("without a review there is no switch", () => {
  const app = mount(WorktreePicker, { target: document.body, props: { ...nothing, whole: null } });
  flushSync();
  expect(document.querySelector("button")).toBeNull();
  void unmount(app);
});

const at = (root: string, branch: string) => ({ root, name: null, branch, detached: null, activityMs: 0 });

test("work in another repo is told with its repo and branch, to review it or to dismiss it", () => {
  const answers: boolean[] = [];
  const main = at("/w/jobs", "main");
  const elsewhere = { home: "/w/api", repo: { mainRoot: "/w/jobs", current: main, checkouts: [main] }, checkout: at("/w/jobs-wt", "sol-1"), at: "" };
  const app = mount(WorktreePicker, {
    target: document.body,
    props: { ...nothing, elsewhere, onElsewhere: (review: boolean) => answers.push(review) },
  });
  flushSync();
  expect(document.querySelector(".elsewhere span")!.textContent).toBe("Changes in jobs · sol-1");
  for (const button of document.querySelectorAll<HTMLButtonElement>(".elsewhere button")) button.click();
  expect(answers).toEqual([true, false]);
  void unmount(app);
});

test("in another repo there is no button back: a click on the lane on screen brings it back to its terminal", () => {
  const picker = {
    repoName: "jobs", checkouts: [at("/w/jobs", "main")], reviewed: "/w/jobs", terminal: "", fresh: [], chosen: true, home: "api",
  };
  const app = mount(WorktreePicker, { target: document.body, props: { ...nothing, picker } });
  flushSync();
  expect(document.querySelectorAll("option")).toHaveLength(1);
  expect(document.querySelector("button")).toBeNull();
  void unmount(app);
});

test("the offer, the notice of another repo and the picker are in Spanish when the language is", () => {
  setLanguage("es");
  const main = at("/w/jobs", "main");
  const elsewhere = { home: "/w/api", repo: { mainRoot: "/w/jobs", current: main, checkouts: [main] }, checkout: at("/w/jobs-wt", "sol-1"), at: "" };
  const picker = { repoName: "api", checkouts: [main], reviewed: "/w/jobs", terminal: "/w/jobs", fresh: [], chosen: false, home: null };
  const app = mount(WorktreePicker, {
    target: document.body,
    props: { ...nothing, offered: { ...main, name: "wt" }, elsewhere, picker },
  });
  flushSync();
  const text = document.body.textContent!.replace(/\s+/g, " ");
  expect(text).toContain("Nuevo worktree: wt");
  expect(text).toContain("Cambios en jobs · sol-1");
  expect(text).toContain("Revisando en api");
  expect(text).toContain("Seguir la terminal");
  expect(text).toContain("checkout principal · main · terminal");
  expect(document.querySelector("section")?.getAttribute("aria-label")).toBe("Worktree en revisión");
  void unmount(app);
});

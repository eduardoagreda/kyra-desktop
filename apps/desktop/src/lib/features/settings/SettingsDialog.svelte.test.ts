// @vitest-environment happy-dom
import { flushSync, mount, unmount } from "svelte";
import { afterEach, beforeEach, expect, test } from "vitest";
import { DEFAULT_PREFERENCES } from "../../platform/preferences";
import type { Preferences } from "../../platform/protocol";
import SettingsDialog from "./SettingsDialog.svelte";

let preferences = $state.raw<Preferences>(DEFAULT_PREFERENCES);
let patches: Partial<Preferences>[];
let closed: number;
let app: Record<string, unknown>;
beforeEach(() => {
  preferences = DEFAULT_PREFERENCES;
  patches = [];
  closed = 0;
  app = mount(SettingsDialog, {
    target: document.body,
    props: {
      get preferences() {
        return preferences;
      },
      onChange: (patch: Partial<Preferences>) => patches.push(patch),
      onClose: () => closed++,
    },
  });
  flushSync();
});
afterEach(() => unmount(app));

const field = (label: string) =>
  [...document.querySelectorAll("label")].find((l) => l.textContent?.trim() === label)!.querySelector("input")!;

test("it shows the preferences as they are: side by side, and both quit questions on", () => {
  expect(field("Side by side").checked).toBe(true);
  expect(field("One at a time").checked).toBe(false);
  expect(field("Ask before quitting").checked).toBe(true);
  expect(field("Stop agents when quitting").checked).toBe(true);
  expect(document.querySelector("[role=dialog]")?.getAttribute("aria-modal")).toBe("true");
});

test("each choice is applied at once, as only its own field", () => {
  field("One at a time").click();
  field("Ask before quitting").click();
  field("Stop agents when quitting").click();
  expect(patches).toEqual([{ reviewLayout: "one-at-a-time" }, { confirmQuit: false }, { stopAgents: false }]);
  expect(closed).toBe(0);
});

test("a saved 'one at a time' is shown as chosen, and 'ask before quitting' can be turned on again", () => {
  preferences = { ...DEFAULT_PREFERENCES, reviewLayout: "one-at-a-time", confirmQuit: false };
  flushSync();
  expect(field("One at a time").checked).toBe(true);
  expect(field("Ask before quitting").checked).toBe(false);
  field("Ask before quitting").click();
  expect(patches).toEqual([{ confirmQuit: true }]);
});

test("Esc, Enter and Done close it, and keys never reach what is behind", () => {
  const behind: string[] = [];
  const spy = (event: KeyboardEvent) => behind.push(event.key);
  document.addEventListener("keydown", spy);
  const dialog = document.querySelector<HTMLElement>("[role=dialog]")!;
  dialog.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
  dialog.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
  [...document.querySelectorAll("button")].find((b) => b.textContent === "Done")!.click();
  document.removeEventListener("keydown", spy);
  expect(closed).toBe(3);
  expect(behind).toEqual([]);
});

test("it takes the focus when it opens", () => {
  expect(document.activeElement).toBe(document.querySelector("[role=dialog]"));
});

test("the tree of documents is over the document unless another place is chosen", () => {
  expect(field("Over the document, when its name is clicked").checked).toBe(true);
  field("Beside the document").click();
  field("In the left column").click();
  expect(patches).toEqual([{ docTree: "beside" }, { docTree: "sidebar" }]);
  preferences = { ...DEFAULT_PREFERENCES, docTree: "sidebar" };
  flushSync();
  expect(field("In the left column").checked).toBe(true);
});

test("a lane says what it shows with icons unless a line is chosen", () => {
  expect(field("Icons beside its name").checked).toBe(true);
  field("A line with icons and names").click();
  expect(patches).toEqual([{ laneShows: "line" }]);
  preferences = { ...DEFAULT_PREFERENCES, laneShows: "line" };
  flushSync();
  expect(field("A line with icons and names").checked).toBe(true);
});

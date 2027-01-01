// @vitest-environment happy-dom
import { flushSync, mount, unmount } from "svelte";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { setLanguage } from "../../i18n/language.svelte";
import { CommandFailed } from "../../platform/errors";
import { DEFAULT_PREFERENCES } from "../../platform/preferences";
import type { Preferences } from "../../platform/protocol";
import SettingsDialog from "./SettingsDialog.svelte";

// As on a Mac: on Windows there is no review, and its choices are not shown.
vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)");

let preferences = $state.raw<Preferences>(DEFAULT_PREFERENCES);
let patches: Partial<Preferences>[];
let closed: number;
let app: Record<string, unknown>;
/** What "Check for updates" asks: whether there is a version to offer. */
const onCheck = vi.fn<() => Promise<boolean>>();
const onSee = vi.fn();
/** The version found and not installed, if any. */
let pending = $state<string | null>(null);
let installs = $state(false);
const tab = (name: string) => [...document.querySelectorAll<HTMLElement>("[role=tab]")].find((b) => b.textContent!.trim() === name)!;
const panel = () => document.querySelector<HTMLElement>("[role=tabpanel]:not([inert])")!;
beforeEach(() => {
  installs = false;
  onCheck.mockReset().mockResolvedValue(false);
  onSee.mockReset();
  pending = null;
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
      get pending() {
        return pending;
      },
      onCheck,
      onSee,
      get installs() {
        return installs;
      },
    },
  });
  flushSync();
});
afterEach(() => {
  unmount(app);
  setLanguage("en");
});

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

const button = (text: string) => [...document.querySelectorAll("button")].find((b) => b.textContent === text)!;
const said = () => document.querySelector("[role=status]")!.textContent!.trim();
const settled = async () => {
  await new Promise((resolve) => setTimeout(resolve));
  flushSync();
};

test("the check for new versions is on, and turning it off saves only that", () => {
  expect(field("Check for new versions").checked).toBe(true);
  field("Check for new versions").click();
  expect(patches).toEqual([{ checkUpdates: false }]);
});

test("test versions are left out, and including them saves only that", () => {
  expect(field("Include test versions, which may fail").checked).toBe(false);
  field("Include test versions, which may fail").click();
  expect(patches).toEqual([{ prereleases: true }]);
});

test("'Check for updates' asks, and says Kyra is up to date when there is nothing", async () => {
  expect(said()).toBe("");
  button("Check for updates").click();
  flushSync();
  expect(onCheck).toHaveBeenCalledTimes(1);
  // One question at a time.
  expect(button("Check for updates").disabled).toBe(true);
  await settled();
  expect(said()).toBe("Kyra is up to date.");
  expect(button("Check for updates").disabled).toBe(false);
});

test("a version the check finds appears as a line, and Settings stays open", async () => {
  expect(document.body.textContent).not.toContain("is available");
  onCheck.mockImplementation(async () => {
    pending = "0.3.0";
    return true;
  });
  button("Check for updates").click();
  await settled();
  expect(said()).toBe("Kyra 0.3.0 is available");
  // Said once, not repeated under the answer.
  expect(document.body.textContent!.split("Kyra 0.3.0 is available")).toHaveLength(2);
  expect(closed).toBe(0);
  expect(onSee).not.toHaveBeenCalled();
  button("See what changed").click();
  expect(onSee).toHaveBeenCalledTimes(1);
});

test("with a version already pending, a check answers with it again, whether it finds it or fails", async () => {
  pending = "0.3.0";
  flushSync();
  expect(said()).toBe("Kyra 0.3.0 is available");
  // Made when they are asked for: a rejection made earlier would have nobody to hear it yet.
  for (const answer of [async () => false, async () => Promise.reject(new CommandFailed("update_check", "no network"))]) {
    onCheck.mockImplementation(answer);
    button("Check for updates").click();
    flushSync();
    expect(said()).toBe("");
    expect(button("See what changed")).toBeDefined();
    await settled();
    expect(said()).toBe("Kyra 0.3.0 is available");
  }
});

test("the line of a pending version is in Spanish too", () => {
  setLanguage("es");
  pending = "0.3.0";
  flushSync();
  expect(said()).toBe("Kyra 0.3.0 está disponible");
  expect(button("Ver los cambios")).toBeDefined();
});

test("it says why the check failed", async () => {
  onCheck.mockRejectedValue(new CommandFailed("update_check", "no network"));
  button("Check for updates").click();
  await settled();
  expect(said()).toBe("Could not check: no network");
});

test("the check and its answers are in Spanish too", async () => {
  setLanguage("es");
  flushSync();
  expect(field("Buscar versiones nuevas").checked).toBe(true);
  button("Buscar actualizaciones").click();
  await settled();
  expect(said()).toBe("Kyra está al día.");
  onCheck.mockRejectedValue(new CommandFailed("update_check", "sin red"));
  button("Buscar actualizaciones").click();
  await settled();
  expect(said()).toBe("No se pudo consultar: sin red");
});

const request = () => document.querySelector("textarea")!;
const DEFAULT_REQUEST = "Kyra is about to update. Save now what you learned in this session, with whatever memory you have, and reply when it is saved.";
const withField = () => {
  installs = true;
  flushSync();
};

test("what agents are asked is there only where Kyra can reach the step that asks", () => {
  expect(document.querySelector("textarea")).toBeNull();
  withField();
  expect(request().value).toBe(DEFAULT_REQUEST);
  expect(request().maxLength).toBe(1024);
  expect(document.querySelector("label[for=save-request]")!.textContent).toBe("What each agent is asked before an update");
});

test("typing saves the text, even emptied, and Restore default saves none", () => {
  withField();
  request().value = "Write it down.";
  request().dispatchEvent(new Event("input", { bubbles: true }));
  request().value = "";
  request().dispatchEvent(new Event("input", { bubbles: true }));
  button("Restore default").click();
  expect(patches).toEqual([{ saveRequest: "Write it down." }, { saveRequest: "" }, { saveRequest: null }]);
  preferences = { ...DEFAULT_PREFERENCES, saveRequest: "Mine." };
  flushSync();
  expect(request().value).toBe("Mine.");
});

test("Enter in the text is its own, and Esc still closes", () => {
  withField();
  const enter = new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true });
  request().dispatchEvent(enter);
  expect([enter.defaultPrevented, closed]).toEqual([false, 0]);
  request().dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
  expect(closed).toBe(1);
});

test("the field is in Spanish too", () => {
  withField();
  setLanguage("es");
  flushSync();
  expect(document.querySelector("label[for=save-request]")!.textContent).toBe("Lo que se le pide a cada agente antes de actualizar");
  expect(request().value).toContain("Kyra está por actualizarse.");
  expect(button("Restaurar el texto predeterminado")).toBeDefined();
});

test("it opens at Appearance, and each tab shows only what is its own", () => {
  const texts = () => [...panel().querySelectorAll("legend, label")].map((l) => l.textContent!.trim());
  expect([...document.querySelectorAll("[role=tab]")].map((b) => b.textContent!.trim())).toEqual(["Appearance", "Quitting", "Updates"]);
  expect(tab("Appearance").getAttribute("aria-selected")).toBe("true");
  expect(texts()).toContain("Language");
  expect(texts()).not.toContain("Ask before quitting");
  tab("Quitting").click();
  flushSync();
  expect(texts()).toEqual(["Ask before quitting", "Stop agents when quitting"]);
  tab("Updates").click();
  flushSync();
  expect(texts()).toEqual(["Check for new versions", "Include test versions, which may fail"]);
  expect(document.querySelectorAll("[role=tabpanel]:not([inert])")).toHaveLength(1);
  expect(tab("Appearance").getAttribute("aria-selected")).toBe("false");
});

test("the arrows go from tab to tab, around the ends, and only the chosen one is reached with Tab", () => {
  const press = (key: string) => {
    document.activeElement!.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }));
    flushSync();
    return document.activeElement!.textContent!.trim();
  };
  tab("Appearance").focus();
  expect([press("ArrowRight"), press("ArrowRight"), press("ArrowRight"), press("ArrowLeft")]).toEqual(["Quitting", "Updates", "Appearance", "Updates"]);
  expect(tab("Updates").getAttribute("aria-selected")).toBe("true");
  expect([...document.querySelectorAll<HTMLElement>("[role=tab]")].map((b) => b.tabIndex)).toEqual([-1, -1, 0]);
});

test("the tabs are in Spanish too", () => {
  setLanguage("es");
  flushSync();
  expect([...document.querySelectorAll("[role=tab]")].map((b) => b.textContent!.trim())).toEqual(["Apariencia", "Al salir", "Actualizaciones"]);
});

test("it can open at the updates, for who comes from the mark of a pending version", () => {
  unmount(app);
  app = mount(SettingsDialog, {
    target: document.body,
    props: { preferences, onChange: () => {}, onClose: () => {}, pending: "0.3.0", onCheck, onSee, start: "updates" },
  });
  flushSync();
  expect(tab("Updates").getAttribute("aria-selected")).toBe("true");
  expect(panel().textContent).toContain("Kyra 0.3.0 is available");
});

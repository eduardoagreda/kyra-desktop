// @vitest-environment happy-dom
import { flushSync, mount, unmount } from "svelte";
import { afterEach, expect, test, vi } from "vitest";
import { setLanguage } from "../../i18n/language.svelte";
import type { Lang } from "../../i18n/i18n";
import type { Pause } from "./pause";
import PauseDialog from "./PauseDialog.svelte";

let app: Record<string, unknown> | undefined;
afterEach(() => {
  if (app) unmount(app);
  app = undefined;
  setLanguage("en");
});

function open(over: Partial<Pause> = {}, lang: Lang = "en") {
  if (app) unmount(app);
  setLanguage(lang);
  const onNow = vi.fn();
  const onLater = vi.fn();
  app = mount(PauseDialog, { target: document.body, props: { view: { version: "0.3.1", seconds: 10, terminals: 3, working: [], ...over }, onNow, onLater } });
  flushSync();
  const dialog = document.querySelector<HTMLElement>("[role=dialog]")!;
  return { dialog, onNow, onLater, buttons: [...dialog.querySelectorAll("button")] };
}
const press = (dialog: HTMLElement, key: string) => dialog.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }));

test("it says when it restarts, what that closes and what Later does, in both languages", () => {
  const { dialog, buttons } = open();
  for (const text of ["Kyra 0.3.1 is ready", "Kyra will restart in 10 seconds.", "Your 3 terminals will be closed", "the next time you open Kyra and your terminals close then"]) expect(dialog.textContent).toContain(text);
  expect(buttons.map((b) => b.textContent)).toEqual(["Later", "Restart now"]);
  const es = open({ seconds: 1, terminals: 1 }, "es");
  for (const text of ["Kyra 0.3.1 está lista", "Kyra se reiniciará en 1 segundo.", "Tu terminal se cerrará"]) expect(es.dialog.textContent).toContain(text);
  expect(es.buttons.map((b) => b.textContent)).toEqual(["Más tarde", "Reiniciar ahora"]);
});

test("without a count it says what it waits for", () => {
  expect(open({ seconds: null, working: ["build"] }).dialog.textContent).toContain("Something is running in build");
  expect(open({ seconds: null }).dialog.textContent).toContain("Kyra will not restart by itself.");
});

test("Esc is Later, and Enter does not restart", () => {
  const { dialog, onNow, onLater, buttons } = open();
  press(dialog, "Enter");
  expect(onNow).not.toHaveBeenCalled();
  expect(onLater).not.toHaveBeenCalled();
  press(dialog, "Escape");
  expect(onLater).toHaveBeenCalledOnce();
  buttons[1].click();
  expect(onNow).toHaveBeenCalledOnce();
});

// @vitest-environment happy-dom
import { flushSync, mount, unmount } from "svelte";
import { afterEach, expect, test, vi } from "vitest";
import { setLanguage } from "../../i18n/language.svelte";
import RestartDialog from "./RestartDialog.svelte";

let app: Record<string, unknown> | undefined;
afterEach(() => {
  if (app) unmount(app);
  app = undefined;
  setLanguage("en");
});

function open() {
  const onConfirm = vi.fn();
  const onCancel = vi.fn();
  app = mount(RestartDialog, { target: document.body, props: { onConfirm, onCancel } });
  flushSync();
  return { onConfirm, onCancel, buttons: [...document.querySelectorAll("button")] };
}

test("it asks before restarting, and each button answers", () => {
  const { onConfirm, onCancel, buttons } = open();
  expect(document.querySelector('[role="alertdialog"]')!.textContent).toContain(
    "Restarting the session service closes every terminal. Restart?",
  );
  expect(buttons.map((b) => b.textContent)).toEqual(["Cancel", "Restart it (closes the terminals)"]);
  buttons[0].click();
  expect(onCancel).toHaveBeenCalledTimes(1);
  expect(onConfirm).not.toHaveBeenCalled();
  buttons[1].click();
  expect(onConfirm).toHaveBeenCalledTimes(1);
});

test("it asks in Spanish", () => {
  setLanguage("es");
  open();
  expect(document.querySelector('[role="alertdialog"]')!.textContent).toContain(
    "Reiniciar el servicio de sesiones cierra todas las terminales. ¿Reiniciar?",
  );
});

test("Esc answers no", () => {
  const { onConfirm, onCancel } = open();
  window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
  expect(onCancel).toHaveBeenCalledTimes(1);
  expect(onConfirm).not.toHaveBeenCalled();
});

test("Enter answers yes, once", () => {
  const { onConfirm, onCancel } = open();
  const dialog = document.querySelector('[role="alertdialog"]')!;
  expect(document.activeElement).toBe(dialog);
  dialog.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
  expect(onConfirm).toHaveBeenCalledTimes(1);
  expect(onCancel).not.toHaveBeenCalled();
});

// @vitest-environment happy-dom
// The notification list in Spanish.
import { flushSync, mount, unmount } from "svelte";
import { afterEach, expect, test } from "vitest";
import { setLanguage } from "../../i18n/language.svelte";
import Toasts from "./Toasts.svelte";

let app: Record<string, unknown> | undefined;
afterEach(() => {
  if (app) unmount(app);
  app = undefined;
  setLanguage("en");
});

test("the list and its dismiss button speak Spanish; the message is shown as it came", () => {
  setLanguage("es");
  app = mount(Toasts, { target: document.body, props: { toasts: [{ id: 1, message: "listando: boom" }], onDismiss() {}, onHover() {} } });
  flushSync();
  expect(document.querySelector("ol")!.getAttribute("aria-label")).toBe("Notificaciones");
  expect(document.querySelector("button")!.getAttribute("aria-label")).toBe("Descartar");
  expect(document.querySelector(".message")!.textContent).toBe("listando: boom");
});

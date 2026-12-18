// @vitest-environment happy-dom
// The workspace's switch and folder field in Spanish.
import { flushSync, mount, unmount } from "svelte";
import { afterEach, expect, test, vi } from "vitest";
import { setLanguage } from "../../i18n/language.svelte";
import FolderInput from "./FolderInput.svelte";
import StageFixture from "./StageFixture.svelte";

let app: Record<string, unknown> | undefined;
afterEach(() => {
  if (app) unmount(app);
  app = undefined;
  setLanguage("en");
  vi.unstubAllGlobals();
});

test("the stage's switch and divider speak Spanish", () => {
  vi.stubGlobal("ResizeObserver", class { observe() {} disconnect() {} });
  setLanguage("es");
  app = mount(StageFixture, {
    target: document.body,
    props: {
      layout: "one-at-a-time", reviewing: true, hasCode: true, chosen: undefined,
      sizes: { docsShare: 0.5, terminalStripPx: 200 }, onPane() {}, onSizes() {},
    },
  });
  flushSync();
  expect(document.querySelector(".switch")!.getAttribute("aria-label")).toBe("Mostrar");
  expect([...document.querySelectorAll(".switch button")].map((b) => b.textContent)).toEqual(["Terminal", "Código", "Docs"]);
});

test("the folder field's suggestions list is named in Spanish", () => {
  setLanguage("es");
  app = mount(FolderInput, { target: document.body, props: { fetch: async () => [], label: "Carpeta de la nueva terminal" } });
  flushSync();
  expect(document.querySelector("ul")!.getAttribute("aria-label")).toBe("Sugerencias de carpetas");
});

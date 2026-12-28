// @vitest-environment happy-dom
import { flushSync, mount, unmount } from "svelte";
import { afterEach, expect, test, vi } from "vitest";
import { setLanguage } from "../../i18n/language.svelte";
import UpdateMark from "./UpdateMark.svelte";

let app: Record<string, unknown> | undefined;
afterEach(() => {
  if (app) unmount(app);
  app = undefined;
  setLanguage("en");
});

let version = $state<string | null>(null);

function open() {
  const onOpen = vi.fn();
  app = mount(UpdateMark, {
    target: document.body,
    props: {
      get version() {
        return version;
      },
      onOpen,
    },
  });
  flushSync();
  return { onOpen, said: document.querySelector("[role=status]")! };
}

test("with nothing pending there is no button, and the place that speaks is already there", () => {
  version = null;
  const { said } = open();
  expect(said.textContent).toBe("");
  expect(document.querySelector("button")).toBeNull();
});

test("a pending version appears as a button in that place, which opens on press", () => {
  version = null;
  const { said, onOpen } = open();
  version = "0.3.0";
  flushSync();
  const button = said.querySelector("button")!;
  expect(button.textContent).toBe("Kyra 0.3.0 available");
  expect(button.type).toBe("button");
  button.click();
  expect(onOpen).toHaveBeenCalledTimes(1);
});

test("it is in Spanish too", () => {
  setLanguage("es");
  version = "0.3.0";
  open();
  expect(document.querySelector("button")!.textContent).toBe("Kyra 0.3.0 disponible");
});

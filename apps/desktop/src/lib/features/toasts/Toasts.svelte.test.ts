// @vitest-environment happy-dom
import { flushSync, mount, unmount } from "svelte";
import { afterEach, expect, test, vi } from "vitest";
import Toasts from "./Toasts.svelte";

let app: Record<string, unknown> | undefined;
afterEach(() => {
  if (app) unmount(app);
  app = undefined;
});

test("a toast with an action renders a button that runs it once per click; a plain one has only the ×", () => {
  const run = vi.fn();
  const onDismiss = vi.fn();
  app = mount(Toasts, {
    target: document.body,
    props: {
      toasts: [
        { id: 1, message: "plain" },
        { id: 2, message: "with action", action: { label: "Do it", run } },
      ],
      onDismiss,
      onHover() {},
    },
  });
  flushSync();
  const [plain, acting] = [...document.querySelectorAll("li")];
  expect(plain.querySelectorAll("button")).toHaveLength(1);
  const action = [...acting.querySelectorAll("button")].find((b) => b.textContent === "Do it")!;
  action.click();
  expect(run).toHaveBeenCalledTimes(1);
  expect(onDismiss).not.toHaveBeenCalled();
});

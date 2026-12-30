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

test("a toast with an action is a status, a plain one stays an alert", () => {
  app = mount(Toasts, {
    target: document.body,
    props: {
      toasts: [
        { id: 1, message: "plain" },
        { id: 2, message: "with action", action: { label: "Do it", run() {} } },
      ],
      onDismiss() {},
      onHover() {},
    },
  });
  flushSync();
  const items = [...document.querySelectorAll("li")];
  expect(items.map((li) => li.getAttribute("role"))).toEqual(["alert", "status"]);
  expect(items.map((li) => li.classList.contains("info"))).toEqual([false, true]);
});

test("a busy action is a disabled button", () => {
  const run = vi.fn();
  app = mount(Toasts, {
    target: document.body,
    props: { toasts: [{ id: 1, message: "m", action: { label: "Do it", run, disabled: true } }], onDismiss() {}, onHover() {} },
  });
  flushSync();
  const action = document.querySelector<HTMLButtonElement>(".action")!;
  expect(action.disabled).toBe(true);
  action.click();
  expect(run).not.toHaveBeenCalled();
});

test("good news is a status with its own mark, not an alert", () => {
  app = mount(Toasts, {
    target: document.body,
    props: { toasts: [{ id: 1, message: "plain" }, { id: 2, message: "it went well", good: true }], onDismiss() {}, onHover() {} },
  });
  flushSync();
  const items = [...document.querySelectorAll("li")];
  expect(items.map((li) => li.getAttribute("role"))).toEqual(["alert", "status"]);
  expect(items.map((li) => li.classList.contains("good"))).toEqual([false, true]);
});

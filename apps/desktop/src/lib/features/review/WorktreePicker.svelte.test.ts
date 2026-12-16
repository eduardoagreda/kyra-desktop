// @vitest-environment happy-dom
import { flushSync, mount, unmount } from "svelte";
import { expect, test } from "vitest";
import WorktreePicker from "./WorktreePicker.svelte";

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

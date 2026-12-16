// @vitest-environment happy-dom
import { flushSync, mount, unmount } from "svelte";
import { expect, test } from "vitest";
import LostPane from "./LostPane.svelte";

test("it says what happened and shows the folder, with nothing to type into", () => {
  const app = mount(LostPane, { target: document.body, props: { folder: "~/Documents/kyra" } });
  flushSync();
  const paragraphs = [...document.querySelectorAll("p")].map((p) => p.textContent);
  expect(paragraphs).toEqual([
    "This terminal was lost when its session service stopped. Its screen was not saved.",
    "~/Documents/kyra",
  ]);
  expect(document.querySelector("textarea, input, button")).toBeNull();
  unmount(app);
});

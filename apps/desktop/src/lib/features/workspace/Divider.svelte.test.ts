// @vitest-environment happy-dom
import { flushSync, mount, unmount } from "svelte";
import { afterEach, beforeEach, expect, test } from "vitest";
import Divider from "./Divider.svelte";

let calls: string[];
let handled: string[];
let app: Record<string, unknown>;
beforeEach(() => {
  calls = [];
  handled = ["ArrowLeft", "ArrowRight"];
  app = mount(Divider, {
    target: document.body,
    props: {
      orientation: "vertical",
      label: "Resize the document",
      now: 45,
      min: 20,
      max: 80,
      onMove: (x: number, y: number) => calls.push(`move ${x},${y}`),
      onKey: (key: string) => (calls.push(`key ${key}`), handled.includes(key)),
      onRelease: () => calls.push("release"),
    },
  });
  flushSync();
});
afterEach(() => unmount(app));

const bar = () => document.querySelector<HTMLElement>("[role=separator]")!;
const key = (type: "keydown" | "keyup", name: string) => {
  const event = new KeyboardEvent(type, { key: name, bubbles: true, cancelable: true });
  bar().dispatchEvent(event);
  return event;
};

test("it is a separator the keyboard can reach, with its value and limits", () => {
  expect(bar().getAttribute("aria-orientation")).toBe("vertical");
  expect(bar().getAttribute("aria-label")).toBe("Resize the document");
  expect([bar().getAttribute("aria-valuenow"), bar().getAttribute("aria-valuemin"), bar().getAttribute("aria-valuemax")]).toEqual([
    "45",
    "20",
    "80",
  ]);
  expect(bar().tabIndex).toBe(0);
});

test("an arrow it handles moves it and is kept from scrolling; one it does not handle is left alone", () => {
  expect(key("keydown", "ArrowLeft").defaultPrevented).toBe(true);
  expect(key("keydown", "ArrowUp").defaultPrevented).toBe(false);
  expect(calls).toEqual(["key ArrowLeft", "key ArrowUp"]);
});

test("the choice is saved when the key is released, not on every repeat", () => {
  key("keydown", "ArrowLeft");
  key("keydown", "ArrowLeft");
  expect(calls.filter((c) => c === "release")).toHaveLength(0);
  key("keyup", "ArrowLeft");
  key("keyup", "Tab");
  expect(calls.filter((c) => c === "release")).toHaveLength(1);
});

test("dragging follows the pointer and is saved on release, once", () => {
  const pointer = (type: string, x: number, y: number) =>
    bar().dispatchEvent(new MouseEvent(type, { clientX: x, clientY: y, bubbles: true, cancelable: true }));
  pointer("pointermove", 1, 1);
  pointer("pointerdown", 10, 20);
  pointer("pointermove", 30, 40);
  pointer("pointerup", 30, 40);
  pointer("pointermove", 50, 60);
  pointer("pointerup", 50, 60);
  expect(calls).toEqual(["move 30,40", "release"]);
});

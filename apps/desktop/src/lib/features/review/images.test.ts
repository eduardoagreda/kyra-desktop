// @vitest-environment happy-dom
import { beforeEach, expect, test } from "vitest";
import { watchImages, type Near, shiftAbove } from "./images";

const URL = "data:image/png;base64,AAAA";
let root: HTMLElement;
let near: Near & { onNear: (el: Element) => void; watched: Element[]; stopped: boolean };
let asked: { href: string; resolve: (url: string | null) => void; reject: (error: Error) => void }[];

const images = () => [...root.querySelectorAll("img")];
function start() {
  return watchImages(
    root,
    (href) => new Promise((resolve, reject) => asked.push({ href, resolve, reject })),
    (onNear) => (near = { onNear, watched: [], stopped: false, watch: (el) => void near.watched.push(el), stop: () => void (near.stopped = true) }),
  );
}
const flush = () => new Promise((resolve) => setTimeout(resolve, 0));

beforeEach(() => {
  asked = [];
  root = document.createElement("div");
  root.innerHTML = '<p>text <img data-src="a.png" alt="first"> and <img data-src="dir/b.png" alt="second"></p>';
  document.body.replaceChildren(root);
});

test("an image is not asked for until it is near the screen", () => {
  start().scan();
  expect(near.watched).toHaveLength(2);
  expect(asked).toEqual([]);
  near.onNear(images()[1]);
  expect(asked.map((a) => a.href)).toEqual(["dir/b.png"]);
});

test("an image that came is shown through its src and nothing else is asked", async () => {
  start().scan();
  near.onNear(images()[0]);
  asked[0].resolve(URL);
  await flush();
  expect(images()[0].getAttribute("src")).toBe(URL);
  expect(images()[0].hasAttribute("data-src")).toBe(false);
  expect(asked).toHaveLength(1);
});

test("an image that is missing, too big or outside becomes its alt text", async () => {
  start().scan();
  near.onNear(images()[0]);
  asked[0].resolve(null);
  await flush();
  expect(root.querySelectorAll("img")).toHaveLength(1);
  expect(root.querySelector("p")?.textContent).toBe("text first and ");
  expect(root.querySelector(".alt")?.textContent).toBe("first");
});

test("an image that could not be read becomes its alt text too", async () => {
  start().scan();
  near.onNear(images()[0]);
  asked[0].reject(new Error("io"));
  await flush();
  expect(root.querySelector(".alt")?.textContent).toBe("first");
});

test("scanning again watches only what is new", () => {
  const watching = start();
  watching.scan();
  root.querySelector("p")!.insertAdjacentHTML("beforeend", '<img data-src="c.png" alt="third">');
  watching.scan();
  watching.scan();
  expect(near.watched).toHaveLength(3);
});

test("an answer for an image that is gone, or after stopping, changes nothing", async () => {
  const watching = start();
  watching.scan();
  near.onNear(images()[0]);
  near.onNear(images()[1]);
  const [gone] = images();
  gone.remove();
  asked[0].resolve(URL);
  watching.stop();
  asked[1].resolve(URL);
  await flush();
  expect(gone.hasAttribute("src")).toBe(false);
  expect(images()[0].hasAttribute("src")).toBe(false);
  expect(near.stopped).toBe(true);
});

test("what grows above the top of the pane moves the place by as much, and nothing else does", () => {
  // Two above, the second pushed down by the first; one that crosses the top; one below.
  expect(shiftAbove([{ top: -300, before: 20, after: 60 }, { top: -200, before: 100, after: 80 }], 0)).toBe(20);
  expect(shiftAbove([{ top: -10, before: 50, after: 90 }], 0)).toBe(0);
  expect(shiftAbove([{ top: 40, before: 50, after: 90 }], 0)).toBe(0);
  // Above before the first one grew, though now it crosses the top.
  expect(shiftAbove([{ top: -200, before: 10, after: 110 }, { top: -30, before: 40, after: 50 }], 0)).toBe(110);
});

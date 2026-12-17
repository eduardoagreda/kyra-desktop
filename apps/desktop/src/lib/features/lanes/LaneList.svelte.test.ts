// @vitest-environment happy-dom
import { flushSync, mount, unmount } from "svelte";
import { afterEach, beforeEach, expect, test } from "vitest";
import type { LaneShows } from "../../platform/protocol";
import type { Lane } from "./lanes";
import LaneList from "./LaneList.svelte";
import type { LaneShow } from "./shows";

const lane = (id: string): Lane => ({
  id, command: ["/bin/zsh", "-l"], cwd: `/x/${id}`, createdAt: "2026-12-14T00:00:00Z", status: "running",
  exitCode: null, liveCwd: null, foreground: null, git: null, agent: null,
});
let shows = $state<Record<string, LaneShow>>({});
let showsAs = $state<LaneShows>("icons");
let clicked: string[] = [];
let app: Record<string, unknown>;
beforeEach(() => {
  shows = { a: { code: { name: "web", color: "#f27ec8" }, doc: true }, b: { code: null, doc: false } };
  showsAs = "icons";
  clicked = [];
  app = mount(LaneList, {
    target: document.body,
    props: {
      lanes: [lane("a"), lane("b")], home: "/x", shownId: "a",
      get shows() {
        return shows;
      },
      get showsAs() {
        return showsAs;
      },
      onSelect: (id: string) => clicked.push(id), onClose() {},
    },
  });
  flushSync();
});
afterEach(() => unmount(app));

const item = (index: number) => document.querySelectorAll("ul.lanes > li")[index];

test("each lane says with icons what it shows: its terminal, the code of a repo in that repo's color, and a document", () => {
  const icons = item(0).querySelector(".shows.icons")!;
  expect(icons.getAttribute("aria-label")).toBe("Shows the terminal, the code of web, a document");
  expect(icons.querySelectorAll("svg")).toHaveLength(3);
  expect(icons.querySelector<HTMLElement>(".code")!.style.color).toBe("#f27ec8");
  expect(item(1).querySelector(".shows.icons")!.querySelectorAll("svg")).toHaveLength(1);
  expect(document.querySelector(".shows.line")).toBeNull();
});

test("with a line chosen, the icons come with their names", () => {
  showsAs = "line";
  flushSync();
  expect(item(0).querySelector(".shows.line")!.textContent).toMatch(/^terminal\s*web\s*doc$/);
  expect(item(1).querySelector(".shows.line")!.textContent!.trim()).toBe("terminal");
  expect(document.querySelector(".shows.icons")).toBeNull();
});

test("a click on a lane still selects it", () => {
  item(1).querySelector<HTMLElement>("button")!.click();
  expect(clicked).toEqual(["b"]);
});

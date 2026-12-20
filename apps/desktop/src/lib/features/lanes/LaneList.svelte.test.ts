// @vitest-environment happy-dom
import { flushSync, mount, unmount } from "svelte";
import { afterEach, beforeEach, expect, test } from "vitest";
import type { LaneShows } from "../../platform/protocol";
import type { Lane } from "./lanes";
import LaneList from "./LaneList.svelte";
import type { LaneShow } from "./shows";

const lane = (id: string, foreground: string | null = null): Lane => ({
  id, command: ["/bin/zsh", "-l"], cwd: `/x/${id}`, createdAt: "2026-12-14T00:00:00Z", status: "running",
  exitCode: null, liveCwd: null, foreground, git: null, agent: null, title: null,
});
let shows = $state<Record<string, LaneShow>>({});
let showsAs = $state<LaneShows>("icons");
let clicked: string[] = [];
let app: Record<string, unknown>;
beforeEach(() => {
  shows = {
    a: { code: { name: "web", color: "#f27ec8" }, doc: true },
    b: { code: null, doc: false },
    c: { code: null, doc: true },
  };
  showsAs = "icons";
  clicked = [];
  app = mount(LaneList, {
    target: document.body,
    props: {
      lanes: [lane("a", "claude"), lane("b", "vim"), lane("c", "codex")], home: "/x", shownId: "a",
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

test("each lane says with icons what it shows: its agent, the code of a repo in that repo's color, and a document", () => {
  const icons = item(0).querySelector(".shows.icons")!;
  expect(icons.getAttribute("aria-label")).toBe("Shows claude, the code of web, a document");
  expect(icons.querySelectorAll("svg")).toHaveLength(3);
  expect(icons.querySelector(".agent.claude")).not.toBeNull();
  expect(icons.querySelector<HTMLElement>(".code")!.style.color).toBe("#f27ec8");
  expect(item(2).querySelector(".shows.icons")!.getAttribute("aria-label")).toBe("Shows codex, a document");
  expect(item(2).querySelector(".agent.codex")).not.toBeNull();
  expect(document.querySelector(".shows.line")).toBeNull();
});

test("a lane without an agent, code or document shows no icon: its own icon already says it is a terminal", () => {
  expect(item(1).querySelector(".shows")).toBeNull();
});

test("with a line chosen, the icons come with their names", () => {
  showsAs = "line";
  flushSync();
  expect(item(0).querySelector(".shows.line")!.textContent).toMatch(/^claude\s*web\s*doc$/);
  expect(item(1).querySelector(".shows.line")).toBeNull();
  expect(item(2).querySelector(".shows.line")!.textContent).toMatch(/^codex\s*doc$/);
  expect(document.querySelector(".shows.icons")).toBeNull();
});

test("a click on a lane still selects it", () => {
  item(1).querySelector<HTMLElement>("button")!.click();
  expect(clicked).toEqual(["b"]);
});

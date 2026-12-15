import { describe, expect, it } from "vitest";
import { initialTabs, tabsReducer, type TabsState } from "./tabs";

const restored = (ids: string[]): TabsState => tabsReducer(initialTabs, { kind: "restored", sessionIds: ids });
const mountedPanes = (s: TabsState) => s.tabs.filter((t) => s.mounted.includes(t.id)).flatMap((t) => t.panes);

describe("tabsReducer", () => {
  it("restoring 3 running lanes opens 3 tabs but mounts only the newest", () => {
    const s = restored(["a", "b", "c"]);
    expect(s.tabs.map((t) => t.panes)).toEqual([["a"], ["b"], ["c"]]);
    expect(s.active).toBe(s.tabs[2].id);
    expect(mountedPanes(s)).toEqual(["c"]);
    expect(s.mounted).toHaveLength(1);
  });

  it("activating another tab mounts it and keeps the first mounted", () => {
    const s0 = restored(["a", "b", "c"]);
    const s1 = tabsReducer(s0, { kind: "activate", id: s0.tabs[0].id });
    expect(s1.active).toBe(s0.tabs[0].id);
    expect(mountedPanes(s1).sort()).toEqual(["a", "c"]);
    const s2 = tabsReducer(s1, { kind: "activate", id: s0.tabs[2].id });
    expect(mountedPanes(s2).sort()).toEqual(["a", "c"]);
  });

  it("closing a tab unmounts it and activates a neighbour that is mounted", () => {
    const s0 = restored(["a", "b", "c"]);
    const s1 = tabsReducer(s0, { kind: "close", id: s0.tabs[2].id });
    expect(s1.tabs.map((t) => t.panes[0])).toEqual(["a", "b"]);
    expect(s1.mounted).toEqual([s0.tabs[1].id]);
    expect(s1.active).toBe(s0.tabs[1].id);
  });

  it("opening a tab mounts and activates it; adding a pane keeps the tab mounted", () => {
    const s0 = restored(["a", "b"]);
    const s1 = tabsReducer(s0, { kind: "open", panes: ["x"] });
    expect(mountedPanes(s1).sort()).toEqual(["b", "x"]);
    const s2 = tabsReducer(s1, { kind: "addPane", id: s1.active!, sessionId: "y" });
    expect(mountedPanes(s2).sort()).toEqual(["b", "x", "y"]);
  });

  it("restoring nothing leaves no tab active", () => {
    const s = restored([]);
    expect(s.tabs).toEqual([]);
    expect(s.active).toBeNull();
  });
  it("forgetting a session closes its single-pane tab and activates a neighbour", () => {
    const s0 = restored(["a", "b", "c"]);
    const s1 = tabsReducer(s0, { kind: "forgotten", sessionId: "c" });
    expect(s1.tabs).toHaveLength(2);
    expect(s1.tabs.map((t) => t.panes[0])).toEqual(["a", "b"]);
    expect(s1.active).toBe(s0.tabs[1].id);
    expect(s1.mounted).toEqual([s0.tabs[1].id]);
  });

  it("forgetting one pane of a split keeps the tab with the other pane", () => {
    const s0 = restored(["a", "b"]);
    const split = tabsReducer(s0, { kind: "addPane", id: s0.tabs[1].id, sessionId: "x" });
    const s1 = tabsReducer(split, { kind: "forgotten", sessionId: "x" });
    expect(s1.tabs).toHaveLength(2);
    expect(s1.tabs[1].panes).toEqual(["b"]);
    expect(s1.active).toBe(s0.tabs[1].id);
  });

  it("forgetting a session without a tab changes nothing", () => {
    const s0 = restored(["a"]);
    expect(tabsReducer(s0, { kind: "forgotten", sessionId: "z" })).toEqual(s0);
  });
});

// Tab state: which tabs exist, which is active, and which have their terminals mounted. Pure, so
// it is testable without Svelte or Tauri.

export type Tab = { id: number; panes: string[] };

export type TabsState = {
  tabs: Tab[];
  active: number | null;
  /** Tab ids whose terminals are mounted; a tab joins on first activation and leaves only when closed. */
  mounted: number[];
  nextId: number;
};

export type TabsEvent =
  | { kind: "restored"; sessionIds: string[] }
  | { kind: "open"; panes: string[] }
  | { kind: "activate"; id: number }
  | { kind: "addPane"; id: number; sessionId: string }
  | { kind: "close"; id: number }
  | { kind: "forgotten"; sessionId: string };

export const initialTabs: TabsState = { tabs: [], active: null, mounted: [], nextId: 1 };

function withActive(state: TabsState, id: number | null): TabsState {
  const mounted = id === null || state.mounted.includes(id) ? state.mounted : [...state.mounted, id];
  return { ...state, active: id, mounted };
}

export function tabsReducer(state: TabsState, ev: TabsEvent): TabsState {
  switch (ev.kind) {
    case "restored": {
      // One tab per lane; only the last (newest, the daemon lists oldest first) is activated and mounted.
      const tabs = ev.sessionIds.map((id, i) => ({ id: state.nextId + i, panes: [id] }));
      const next = {
        ...state,
        tabs: [...state.tabs, ...tabs],
        nextId: state.nextId + tabs.length,
      };
      return tabs.length === 0 ? next : withActive(next, tabs[tabs.length - 1].id);
    }
    case "open": {
      const tab = { id: state.nextId, panes: ev.panes };
      return withActive({ ...state, tabs: [...state.tabs, tab], nextId: state.nextId + 1 }, tab.id);
    }
    case "activate":
      return state.tabs.some((t) => t.id === ev.id) ? withActive(state, ev.id) : state;
    case "addPane":
      return {
        ...state,
        tabs: state.tabs.map((t) => (t.id === ev.id ? { ...t, panes: [...t.panes, ev.sessionId] } : t)),
      };
    case "close": {
      const index = state.tabs.findIndex((t) => t.id === ev.id);
      if (index < 0) return state;
      const tabs = state.tabs.filter((t) => t.id !== ev.id);
      const closed = { ...state, tabs, mounted: state.mounted.filter((id) => id !== ev.id) };
      return state.active === ev.id ? withActive(closed, tabs[Math.max(0, index - 1)]?.id ?? null) : closed;
    }
    case "forgotten": {
      // The pane leaves its tab; a tab left with no pane closes like the × on the tab would.
      const tab = state.tabs.find((t) => t.panes.includes(ev.sessionId));
      if (!tab) return state;
      if (tab.panes.length === 1) return tabsReducer(state, { kind: "close", id: tab.id });
      const panes = tab.panes.filter((id) => id !== ev.sessionId);
      return { ...state, tabs: state.tabs.map((t) => (t.id === tab.id ? { ...t, panes } : t)) };
    }
  }
}

<script lang="ts">
  import { onMount } from "svelte";
  import { appDefaults, sessionCreate, sessionForget, sessionList, sessionRestore } from "../../platform/tauri";
  import LaneList from "../lanes/LaneList.svelte";
  import { initialLanes, lanesReducer, type LaneEvent } from "../lanes/lanes";
  import Terminal from "../terminal/Terminal.svelte";
  import { initialTabs, tabsReducer, type TabsEvent } from "./tabs";

  let laneState = $state(initialLanes);
  const lanes = $derived(laneState.lanes);
  let tabState = $state(initialTabs);
  let folder = $state("");
  let shell = $state("");
  let error = $state<string | null>(null);

  const tabs = $derived(tabState.tabs);
  const activeTab = $derived(tabState.active);
  const active = $derived(tabs.find((t) => t.id === activeTab) ?? null);

  const fail = (what: string) => (cause: unknown) => {
    error = `${what}: ${cause instanceof Error ? cause.message : String(cause)}`;
  };

  function dispatch(ev: LaneEvent) {
    laneState = lanesReducer(laneState, ev);
  }

  function dispatchTab(ev: TabsEvent) {
    tabState = tabsReducer(tabState, ev);
  }

  async function refresh() {
    try {
      dispatch({ kind: "listed", sessions: await sessionList() });
    } catch (cause) {
      fail("listing sessions")(cause);
    }
  }

  // On startup: every lane comes back and each running one gets a tab, but only the active (newest)
  // tab mounts its Terminal; the others mount on first activation. Exited lanes stay in the list.
  async function restore() {
    try {
      const sessions = await sessionRestore();
      dispatch({ kind: "listed", sessions });
      const running = sessions.filter((info) => info.status === "Running").map((info) => info.id);
      dispatchTab({ kind: "restored", sessionIds: running });
    } catch (cause) {
      fail("restoring sessions")(cause);
    }
  }

  async function spawn(cwd: string): Promise<string | null> {
    try {
      const info = await sessionCreate({
        command: [shell, "-l"],
        cwd,
        env: { TERM: "xterm-256color", COLORTERM: "truecolor" },
        cols: 80,
        rows: 24,
      });
      dispatch({ kind: "created", info });
      error = null;
      return info.id;
    } catch (cause) {
      fail("creating the terminal")(cause);
      return null;
    }
  }

  async function newTerminal() {
    const id = await spawn(folder);
    if (id) dispatchTab({ kind: "open", panes: [id] });
  }

  async function split() {
    if (!active || active.panes.length >= 2) return;
    const tab = active;
    const cwd = lanes.find((l) => l.id === tab.panes[0])?.cwd ?? folder;
    const id = await spawn(cwd);
    if (id) dispatchTab({ kind: "addPane", id: tab.id, sessionId: id });
  }

  // Closing a tab only unmounts its terminals; their sessions keep running.
  function closeTab(id: number) {
    dispatchTab({ kind: "close", id });
  }

  function select(sessionId: string) {
    const tab = tabs.find((t) => t.panes.includes(sessionId));
    if (tab) dispatchTab({ kind: "activate", id: tab.id });
    else dispatchTab({ kind: "open", panes: [sessionId] });
  }

  // The × of an exited lane: the daemon forgets it first, so a refusal leaves the lane and its tab alone.
  async function forget(sessionId: string) {
    try {
      await sessionForget(sessionId);
      dispatchTab({ kind: "forgotten", sessionId });
      dispatch({ kind: "forgotten", id: sessionId });
      error = null;
    } catch (cause) {
      fail("removing the session")(cause);
    }
  }

  function exited(id: string, code: number | null) {
    dispatch({ kind: "exited", id, code });
  }

  onMount(() => {
    appDefaults()
      .then((defaults) => {
        shell = defaults.shell;
        folder = defaults.home;
      })
      .catch(fail("reading the shell and home folder"));
    restore();
    window.addEventListener("focus", refresh);
    return () => window.removeEventListener("focus", refresh);
  });
</script>

<div class="workspace">
  <aside>
    <form
      onsubmit={(event) => {
        event.preventDefault();
        newTerminal();
      }}
    >
      <input bind:value={folder} aria-label="Folder for the new terminal" spellcheck="false" />
      <button type="submit" disabled={!shell || !folder}>New terminal</button>
    </form>
    <LaneList {lanes} activeId={active?.panes[0] ?? null} onSelect={select} onForget={forget} />
  </aside>

  <section>
    <header>
      <div class="tabs" role="tablist">
        {#each tabs as tab (tab.id)}
          <span class="tab" class:current={tab.id === activeTab}>
            <button role="tab" aria-selected={tab.id === activeTab} onclick={() => dispatchTab({ kind: "activate", id: tab.id })}>
              {lanes.find((l) => l.id === tab.panes[0])?.command.join(" ") ?? "terminal"}{tab.panes.length > 1 ? " | split" : ""}
            </button>
            <button aria-label="Close tab" onclick={() => closeTab(tab.id)}>×</button>
          </span>
        {/each}
      </div>
      <button onclick={split} disabled={!active || active.panes.length >= 2}>Split</button>
    </header>

    {#if error}
      <p class="error" role="alert">{error}</p>
    {/if}

    <div class="panes">
      {#each tabs as tab (tab.id)}
        <div class="tabbody" hidden={tab.id !== activeTab}>
          {#if tabState.mounted.includes(tab.id)}
            {#each tab.panes as sessionId (sessionId)}
              <Terminal
                {sessionId}
                exited={lanes.find((l) => l.id === sessionId)?.status === "exited"}
                onExited={(code) => exited(sessionId, code)}
              />
            {/each}
          {/if}
        </div>
      {/each}
      {#if tabs.length === 0}
        <p class="empty">Open a terminal, or pick a session from the list.</p>
      {/if}
    </div>
  </section>
</div>

<style>
  .workspace {
    display: grid;
    grid-template-columns: 260px 1fr;
    height: 100vh;
    background: #111;
    color: #ddd;
    font: 13px system-ui, sans-serif;
  }
  aside {
    display: flex;
    flex-direction: column;
    min-height: 0;
    overflow-y: auto;
    border-right: 1px solid #2a2a2a;
  }
  aside form {
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 8px;
  }
  section {
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
  }
  header {
    display: flex;
    justify-content: space-between;
    border-bottom: 1px solid #2a2a2a;
  }
  .tabs {
    display: flex;
    overflow-x: auto;
  }
  .tab {
    display: flex;
    border-right: 1px solid #2a2a2a;
  }
  .tab.current {
    background: #26303d;
  }
  .error {
    margin: 0;
    padding: 6px 8px;
    background: #7a1f1f;
    color: #fff;
  }
  .panes {
    flex: 1;
    min-height: 0;
  }
  .tabbody {
    display: flex;
    height: 100%;
  }
  .tabbody[hidden] {
    display: none;
  }
  .tabbody > :global(*) {
    flex: 1;
  }
  .empty {
    padding: 16px;
    opacity: 0.6;
  }
</style>

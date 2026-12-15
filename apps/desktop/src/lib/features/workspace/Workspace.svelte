<script lang="ts">
  import { onMount } from "svelte";
  import { appDefaults, sessionCreate, sessionList, sessionRestore } from "../../platform/tauri";
  import LaneList from "../lanes/LaneList.svelte";
  import { lanesReducer, type Lane, type LaneEvent } from "../lanes/lanes";
  import Terminal from "../terminal/Terminal.svelte";

  type Tab = { id: number; panes: string[] };

  let lanes = $state<Lane[]>([]);
  let tabs = $state<Tab[]>([]);
  let activeTab = $state<number | null>(null);
  let folder = $state("");
  let shell = $state("");
  let error = $state<string | null>(null);
  let nextTab = 1;

  const active = $derived(tabs.find((t) => t.id === activeTab) ?? null);

  const fail = (what: string) => (cause: unknown) => {
    error = `${what}: ${cause instanceof Error ? cause.message : String(cause)}`;
  };

  function dispatch(ev: LaneEvent) {
    lanes = lanesReducer(lanes, ev);
  }

  async function refresh() {
    try {
      dispatch({ kind: "listed", sessions: await sessionList() });
    } catch (cause) {
      fail("listing sessions")(cause);
    }
  }

  // On startup: every lane comes back; each running one gets a tab, whose Terminal re-attaches
  // and replays its output. Exited lanes stay in the list.
  async function restore() {
    try {
      const sessions = await sessionRestore();
      dispatch({ kind: "listed", sessions });
      for (const info of sessions) if (info.status === "Running") openTab([info.id]);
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

  function openTab(panes: string[]) {
    const tab = { id: nextTab++, panes };
    tabs = [...tabs, tab];
    activeTab = tab.id;
  }

  async function newTerminal() {
    const id = await spawn(folder);
    if (id) openTab([id]);
  }

  async function split() {
    if (!active || active.panes.length >= 2) return;
    const tab = active;
    const cwd = lanes.find((l) => l.id === tab.panes[0])?.cwd ?? folder;
    const id = await spawn(cwd);
    if (id) tabs = tabs.map((t) => (t.id === tab.id ? { ...t, panes: [...t.panes, id] } : t));
  }

  // Closing a tab only unmounts its terminals; their sessions keep running.
  function closeTab(id: number) {
    const index = tabs.findIndex((t) => t.id === id);
    tabs = tabs.filter((t) => t.id !== id);
    if (activeTab === id) activeTab = tabs[Math.max(0, index - 1)]?.id ?? null;
  }

  function select(sessionId: string) {
    const tab = tabs.find((t) => t.panes.includes(sessionId));
    if (tab) activeTab = tab.id;
    else openTab([sessionId]);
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
    <LaneList {lanes} activeId={active?.panes[0] ?? null} onSelect={select} />
  </aside>

  <section>
    <header>
      <div class="tabs" role="tablist">
        {#each tabs as tab (tab.id)}
          <span class="tab" class:current={tab.id === activeTab}>
            <button role="tab" aria-selected={tab.id === activeTab} onclick={() => (activeTab = tab.id)}>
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
          {#each tab.panes as sessionId (sessionId)}
            <Terminal {sessionId} onExited={(code) => exited(sessionId, code)} />
          {/each}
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

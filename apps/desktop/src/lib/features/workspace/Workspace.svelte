<script lang="ts">
  import { onMount } from "svelte";
  import {
    appDefaults,
    onCloseView,
    sessionCreate,
    sessionForget,
    sessionList,
    sessionRestore,
  } from "../../platform/tauri";
  import LaneList from "../lanes/LaneList.svelte";
  import Terminal from "../terminal/Terminal.svelte";
  import Toasts from "../toasts/Toasts.svelte";
  import { createToasts, type Toast } from "../toasts/toasts";
  import { mountedSessions } from "./view";
  import { createWorkspace } from "./workspace";

  let toastList = $state<Toast[]>([]);
  const toasts = createToasts({
    setTimer: (fn, ms) => setTimeout(fn, ms),
    clearTimer: (handle) => clearTimeout(handle as ReturnType<typeof setTimeout>),
    onChange: (list) => (toastList = list),
  });
  const workspace = createWorkspace(
    {
      restore: sessionRestore,
      list: sessionList,
      create: sessionCreate,
      forget: sessionForget,
      defaults: appDefaults,
    },
    (next) => (current = next),
    toasts.push,
  );
  let current = $state(workspace.state());
  let folder = $state("");
  let shell = $state("");

  const lanes = $derived(current.lanes.lanes);
  const shown = $derived(current.view.shown);

  onMount(() => {
    workspace.defaults().then((defaults) => {
      if (!defaults) return;
      shell = defaults.shell;
      folder = defaults.home;
    });
    workspace.restore();
    const refresh = () => workspace.refresh();
    window.addEventListener("focus", refresh);
    const stopListening = workspace.listenForClose(onCloseView);
    return () => {
      window.removeEventListener("focus", refresh);
      stopListening.then((stop) => stop());
    };
  });
</script>

<div class="workspace">
  <aside>
    <form
      onsubmit={(event) => {
        event.preventDefault();
        workspace.newTerminal(shell, folder);
      }}
    >
      <input bind:value={folder} aria-label="Folder for the new terminal" spellcheck="false" />
      <button type="submit" disabled={!shell || !folder}>New terminal</button>
    </form>
    <LaneList {lanes} shownId={shown} onSelect={workspace.select} onForget={workspace.forget} />
  </aside>

  <section>
    {#each mountedSessions(current.view) as sessionId (sessionId)}
      <Terminal
        {sessionId}
        exited={lanes.find((l) => l.id === sessionId)?.status === "exited"}
        onExited={(code) => workspace.exited(sessionId, code)}
      />
    {:else}
      <p class="empty">Open a terminal, or pick a session from the list.</p>
    {/each}
  </section>
</div>

<Toasts toasts={toastList} onDismiss={toasts.dismiss} onHover={toasts.hover} />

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
    min-width: 0;
    min-height: 0;
  }
  section > :global(*) {
    flex: 1;
  }
  .empty {
    padding: 16px;
    opacity: 0.6;
  }
</style>

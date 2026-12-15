<script lang="ts">
  import { onMount } from "svelte";
  import {
    agentStop,
    agentSummary,
    appDefaults,
    appQuit,
    folderSuggestions,
    onCloseView,
    onQuitRequested,
    preferencesLoad,
    preferencesSave,
    sessionCreate,
    sessionForget,
    sessionList,
    sessionRestore,
  } from "../../platform/tauri";
  import LaneList from "../lanes/LaneList.svelte";
  import { laneTitle } from "../lanes/place";
  import QuitDialog from "../quit/QuitDialog.svelte";
  import { createQuitFlow, type QuitDialogState } from "../quit/quit";
  import Terminal from "../terminal/Terminal.svelte";
  import Toasts from "../toasts/Toasts.svelte";
  import FolderInput from "./FolderInput.svelte";
  import { startAutoRefresh, type Visibility } from "./autorefresh";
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
  let home = $state("");

  const pageVisibility: Visibility = {
    isVisible: () => document.visibilityState === "visible",
    onChange: (handler) => {
      document.addEventListener("visibilitychange", handler);
      return () => document.removeEventListener("visibilitychange", handler);
    },
  };

  const lanes = $derived(current.lanes.lanes);

  let quitDialog = $state<QuitDialogState | null>(null);
  const quit = createQuitFlow({
    agents: agentSummary,
    stop: agentStop,
    exit: appQuit,
    load: preferencesLoad,
    save: preferencesSave,
    show: (dialog) => (quitDialog = dialog),
    notify: toasts.push,
  });
  const titleOf = (sessionId: string) => {
    const lane = lanes.find((l) => l.id === sessionId);
    return lane ? laneTitle(lane, home) : "terminal";
  };
  const shown = $derived(current.view.shown);

  onMount(() => {
    workspace.defaults().then((defaults) => {
      if (!defaults) return;
      shell = defaults.shell;
      folder = defaults.home;
      home = defaults.home;
    });
    workspace.restore();
    const refresh = () => workspace.refresh();
    window.addEventListener("focus", refresh);
    const stopAutoRefresh = startAutoRefresh(workspace.poll, pageVisibility, {
      every: (fn, ms) => setInterval(fn, ms),
      stop: (handle) => clearInterval(handle as ReturnType<typeof setInterval>),
    });
    const stopListening = workspace.listenForClose(onCloseView);
    const stopQuitListening = onQuitRequested(() => void quit.requested()).catch((cause) => {
      toasts.push(`listening for Cmd+Q: ${cause instanceof Error ? cause.message : String(cause)}`);
      return () => {};
    });
    return () => {
      window.removeEventListener("focus", refresh);
      stopAutoRefresh();
      stopListening.then((stop) => stop());
      stopQuitListening.then((stop) => stop());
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
      <FolderInput bind:value={folder} fetch={folderSuggestions} label="Folder for the new terminal" />
      <button type="submit" disabled={!shell || !folder}>New terminal</button>
    </form>
    <LaneList {lanes} {home} shownId={shown} onSelect={workspace.select} onForget={workspace.forget} />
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

{#if quitDialog}
  <QuitDialog
    agents={quitDialog.agents}
    {titleOf}
    onConfirm={(choice) => void quit.confirm(choice)}
    onCancel={quit.cancel}
  />
{/if}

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

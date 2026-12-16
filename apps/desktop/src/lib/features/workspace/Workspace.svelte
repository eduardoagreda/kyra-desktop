<script lang="ts">
  import { onMount, tick } from "svelte";
  import {
    agentStop,
    agentSummary,
    appDefaults,
    appQuit,
    folderSuggestions,
    onCloseView,
    onNewTerminal,
    onFocusFolder,
    onDaemonRestarted,
    onQuitRequested,
    onToggleReview,
    preferencesLoad,
    preferencesSave,
    reviewChanges,
    reviewFile,
    reviewRepos,
    reviewUnwatch,
    reviewWatch,
    sessionCreate,
    sessionForget,
    sessionKill,
    sessionList,
    sessionRestore,
  } from "../../platform/tauri";
  import CloseDialog from "../lanes/CloseDialog.svelte";
  import LaneList from "../lanes/LaneList.svelte";
  import { laneTitle } from "../lanes/place";
  import QuitDialog from "../quit/QuitDialog.svelte";
  import { createQuitFlow, type QuitDialogState } from "../quit/quit";
  import { hasCode } from "../review/files";
  import { isHeld, returnsToTerminal } from "../review/focus";
  import { createOnScreen } from "../review/onscreen";
  import { createReview } from "../review/review";
  import ReviewArea from "../review/ReviewArea.svelte";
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
  const review = createReview(
    { changes: reviewChanges, file: reviewFile, watch: reviewWatch, unwatch: reviewUnwatch },
    (next) => (reviews = next),
  );
  // Raw: a file can have 50,000 lines, and every state is a new object.
  let reviews = $state.raw(review.state());
  let failedLaneId = $state<string | null>(null);
  const onScreen = createOnScreen(reviewRepos, review, (laneId) => (failedLaneId = laneId));
  const workspace = createWorkspace(
    {
      restore: sessionRestore,
      list: sessionList,
      create: sessionCreate,
      forget: sessionForget,
      kill: sessionKill,
      agents: agentSummary,
      defaults: appDefaults,
    },
    (next) => {
      current = next;
      const places = next.lanes.lanes.map((lane) => ({ id: lane.id, folder: lane.liveCwd ?? lane.cwd }));
      onScreen.update(places, next.view.shown);
    },
    toasts.push,
  );
  let current = $state(workspace.state());
  let folder = $state("");
  let shell = $state("");
  let home = $state("");
  let folderInput: FolderInput;

  const pageVisibility: Visibility = {
    isVisible: () => document.visibilityState === "visible",
    onChange: (handler) => {
      document.addEventListener("visibilitychange", handler);
      return () => document.removeEventListener("visibilitychange", handler);
    },
  };

  const lanes = $derived(current.lanes.lanes);

  // A running lane whose × needs a confirmation first.
  let closeDialog = $state<{ id: string; agent: string | null } | null>(null);
  async function closeLane(id: string) {
    const outcome = await workspace.close(id);
    if (outcome.kind === "confirm") closeDialog = { id, agent: outcome.agent };
  }
  // Reads the id before clearing the dialog: the dialog's markup derives from `closeDialog`.
  function confirmCloseDialog() {
    const id = closeDialog?.id;
    closeDialog = null;
    if (id !== undefined) void workspace.confirmClose(id);
  }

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

  const laneReview = $derived(shown === null ? undefined : reviews.lanes[shown]);
  // One is enough: `mountedSessions` gives the lane on screen or nothing.
  let terminal = $state<Terminal>();
  /** The terminal keeps the focus; if nothing has it when the review closes, it goes back there. */
  async function toggleReview() {
    onScreen.toggle();
    await tick();
    const dialog = closeDialog !== null || quitDialog !== null;
    if (returnsToTerminal({ open: laneReview?.open ?? false, held: isHeld(document), dialog })) terminal?.focus();
  }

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
    const followVisibility = () => review.visible(pageVisibility.isVisible());
    followVisibility();
    const stopFollowingVisibility = pageVisibility.onChange(followVisibility);
    const stopListening = workspace.listenForClose(onCloseView, (id) => void closeLane(id));
    const stopQuitListening = onQuitRequested(() => void quit.requested()).catch((cause) => {
      toasts.push(`listening for Cmd+Q: ${cause instanceof Error ? cause.message : String(cause)}`);
      return () => {};
    });
    const stopNewTerminalListening = onNewTerminal(() => {
      if (shell) void workspace.newTerminalHere(shell, folder);
    }).catch((cause) => {
      toasts.push(`listening for Cmd+T: ${cause instanceof Error ? cause.message : String(cause)}`);
      return () => {};
    });
    const stopFocusFolderListening = onFocusFolder(() => folderInput.focusField()).catch((cause) => {
      toasts.push(`listening for Cmd+L: ${cause instanceof Error ? cause.message : String(cause)}`);
      return () => {};
    });
    const stopReviewListening = onToggleReview(() => void toggleReview()).catch((cause) => {
      toasts.push(`listening for Cmd+R: ${cause instanceof Error ? cause.message : String(cause)}`);
      return () => {};
    });
    const stopRestartListening = onDaemonRestarted(() => void workspace.daemonRestarted()).catch((cause) => {
      toasts.push(`listening for session service restarts: ${cause instanceof Error ? cause.message : String(cause)}`);
      return () => {};
    });
    return () => {
      window.removeEventListener("focus", refresh);
      stopRestartListening.then((stop) => stop());
      stopNewTerminalListening.then((stop) => stop());
      stopFocusFolderListening.then((stop) => stop());
      stopReviewListening.then((stop) => stop());
      stopFollowingVisibility();
      review.visible(false);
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
      <FolderInput bind:this={folderInput} bind:value={folder} fetch={folderSuggestions} label="Folder for the new terminal" {home} />
      <button type="submit" disabled={!shell || !folder}>New terminal</button>
    </form>
    <LaneList {lanes} {home} shownId={shown} onSelect={workspace.select} onClose={closeLane} />
  </aside>

  <section class:plain={laneReview?.open && !hasCode(laneReview)}>
    {#if shown !== null && laneReview?.open}
      <div class="review">
        {#key shown}
          <ReviewArea
            review={laneReview}
            failed={failedLaneId === shown}
            onOpen={(path) => void review.openFile(path)}
            onScrolled={(path, top) => onScreen.scrolled(shown, path, top)}
            onFocusLost={() => terminal?.focus()}
          />
        {/key}
      </div>
    {/if}
    {#each mountedSessions(current.view) as sessionId (sessionId)}
      <Terminal
        bind:this={terminal}
        {sessionId}
        exited={lanes.find((l) => l.id === sessionId)?.status !== "running"}
        onExited={(code) => workspace.exited(sessionId, code)}
      />
    {:else}
      <p class="empty">Open a terminal, or pick a session from the list.</p>
    {/each}
  </section>
</div>

{#if closeDialog}
  {@const pending = closeDialog}
  <CloseDialog
    title={titleOf(pending.id)}
    agent={pending.agent}
    onConfirm={confirmCloseDialog}
    onCancel={() => (closeDialog = null)}
  />
{/if}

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
    background: var(--k-surface);
    color: var(--k-text);
    font: 13px system-ui, sans-serif;
  }
  aside {
    display: flex;
    flex-direction: column;
    min-height: 0;
    overflow-y: auto;
    border-right: 1px solid var(--k-border);
  }
  aside form {
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 8px;
  }
  aside form :global(input) {
    padding: 6px 8px;
    border: 1px solid var(--k-border);
    border-radius: 6px;
    background: var(--k-canvas);
    color: var(--k-text);
  }
  aside form :global(input:focus) {
    outline: none;
    border-color: var(--k-accent);
  }
  aside form button {
    padding: 6px;
    border: 0;
    border-radius: 6px;
    background: var(--k-accent-strong);
    color: var(--k-text);
    cursor: pointer;
  }
  aside form button:hover:not(:disabled) {
    background: var(--k-accent);
  }
  aside form button:disabled {
    opacity: 0.45;
    cursor: default;
  }
  section {
    --divider: var(--k-border);
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
  }
  /* Nothing to divide: the review and the terminal look like one area. The lines keep their place, so nothing moves. */
  .plain {
    --divider: transparent;
    background: var(--k-canvas);
  }
  section > :global(*) {
    flex: 1;
    min-height: 0;
  }
  .review {
    display: grid;
  }
  /* 136 px of rows (8 of 17 px, or 9 of the 15 px they have now) and the 4 px around them in Terminal.svelte.
     Only its height changes: it is the same terminal, still connected. */
  .review + :global(.terminal) {
    flex: none;
    height: calc(136px + 2 * 4px);
    border-top: 1px solid var(--divider);
  }
  .empty {
    padding: 16px;
    opacity: 0.6;
  }
</style>

<script lang="ts">
  import type { Lane } from "./lanes";
  import LaneIcon from "./LaneIcon.svelte";
  import { gitLine, laneHeading, laneLook, lanePath, laneStatus } from "./place";
  import { formatStarted } from "./started";

  let {
    lanes,
    home,
    shownId,
    reviewing = {},
    onSelect,
    onClose,
  }: {
    lanes: Lane[];
    /** The user's home folder, shown as `~`; empty while unknown. */
    home: string;
    /** The lane whose terminal the pane shows; highlighted. */
    shownId: string | null;
    /** The checkout a lane reviews, by lane, when it is not the terminal's. */
    reviewing?: Record<string, string>;
    onSelect: (id: string) => void;
    onClose: (id: string) => void;
  } = $props();

  // Re-render once a minute so "Started N days ago" advances without a reload.
  let now = $state(new Date());
  $effect(() => {
    const timer = setInterval(() => (now = new Date()), 60_000);
    return () => clearInterval(timer);
  });
</script>

<ul class="lanes" aria-label="Sessions">
  {#each lanes as lane (lane.id)}
    {@const started = formatStarted(lane.createdAt, now)}
    {@const git = gitLine(lane)}
    {@const path = lanePath(lane, home)}
    {@const look = laneLook(lane)}
    <li class={look}>
      <button class:active={lane.id === shownId}
        aria-current={lane.id === shownId ? "true" : undefined} onclick={() => onSelect(lane.id)}
        title={lane.liveCwd ?? lane.cwd}>
        <LaneIcon {look} />
        <span class="title">{laneHeading(lane, home)}</span>
        {#if git}
          <span class="git">{git}</span>
        {/if}
        {#if reviewing[lane.id]}
          <span class="reviewing">reviewing {reviewing[lane.id]}</span>
        {/if}
        <span class="status">{laneStatus(lane)}</span>
        <span class="cwd">{path}</span>
        {#if started}
          <span class="started" title={lane.createdAt}>{started}</span>
        {/if}
      </button>
      <button class="forget" aria-label="Close session" title="Close session" onclick={() => onClose(lane.id)}>
        <svg viewBox="0 0 10 10" width="10" height="10" aria-hidden="true">
          <path d="M2 2 8 8M8 2 2 8" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
        </svg>
      </button>
    </li>
  {:else}
    <li class="empty">No sessions yet</li>
  {/each}
</ul>

<style>
  .lanes {
    list-style: none;
    margin: 0;
    padding: 0;
    font: 12px ui-monospace, monospace;
  }
  li {
    position: relative;
    display: flex;
    border-bottom: 1px solid var(--k-border);
  }
  button {
    display: grid;
    grid-template-columns: 14px 1fr;
    gap: 0 6px;
    width: 100%;
    padding: 6px 28px 6px 8px;
    border: 0;
    background: transparent;
    color: inherit;
    text-align: left;
    cursor: pointer;
  }
  /* Small, top-right and red on hover: it removes something, so it must not look like the lane itself. */
  button.forget {
    position: absolute;
    top: 4px;
    right: 4px;
    grid-template-columns: 1fr;
    place-items: center;
    width: 18px;
    height: 18px;
    padding: 0;
    border-radius: 4px;
    color: var(--k-muted);
  }
  button.forget:hover,
  button.forget:focus-visible {
    background: var(--k-danger);
    color: var(--k-text);
  }
  /* The lane on screen: a bar on its edge, drawn inside so nothing moves, and the others dimmed. */
  button.active {
    background: var(--k-selection);
    box-shadow: inset 3px 0 0 var(--k-accent-soft);
  }
  button:not(.active, .forget) {
    opacity: 0.6;
  }
  button:not(.active, .forget):hover,
  button:not(.active, .forget):focus-visible {
    opacity: 1;
  }
  .title,
  .git,
  .reviewing,
  .cwd,
  .status,
  .started {
    grid-column: 2;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .cwd,
  .status,
  .started {
    opacity: 0.65;
  }
  .git,
  .reviewing {
    color: var(--k-accent-soft);
  }
  .terminal .title {
    color: var(--k-muted);
  }
  .done .title,
  .needs .title {
    font-weight: 700;
  }
  .working .status,
  .done .status,
  .needs .status,
  .error .status {
    opacity: 1;
  }
  .working .status {
    color: var(--k-accent-soft);
  }
  .done .status {
    color: var(--k-success);
  }
  .error .status {
    color: var(--k-removed-text);
  }
  .needs .status {
    color: var(--k-attention);
  }
  .needs {
    background: var(--k-attention-wash);
  }
  .needs::before {
    content: "";
    position: absolute;
    inset: 0 auto 0 0;
    width: 3px;
    background: var(--k-attention);
  }
  .empty {
    padding: 8px;
    opacity: 0.6;
  }
</style>

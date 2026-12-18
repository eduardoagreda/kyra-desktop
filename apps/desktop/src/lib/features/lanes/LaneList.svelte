<script lang="ts">
  import type { Lane } from "./lanes";
  import LaneIcon from "./LaneIcon.svelte";
  import { gitLine, isAgent, laneHeading, laneLook, lanePath, laneStatus } from "./place";
  import type { LaneShows } from "../../platform/protocol";
  import type { LaneShow } from "./shows";
  import { formatStarted } from "./started";
  import { language, t } from "../../i18n/language.svelte";

  let {
    lanes,
    home,
    shownId,
    reviewing = {},
    shows = {},
    showsAs = "icons",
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
    /** What each lane shows besides its terminal, by lane. */
    shows?: Record<string, LaneShow>;
    showsAs?: LaneShows;
    onSelect: (id: string) => void;
    onClose: (id: string) => void;
  } = $props();

  /** For a screen reader: the icons say nothing by themselves. */
  const said = (agent: string | null, show: LaneShow) =>
    t("lanes.shows", {
      things: [agent, show.code && t("lanes.shows.code", { name: show.code.name }), show.doc && t("lanes.shows.doc")]
        .filter(Boolean)
        .join(", "),
    });
  /** The agent in front of the lane's terminal; a plain terminal is already said by the lane's own icon. */
  const agentOf = (lane: Lane) => (isAgent(lane.foreground) ? lane.foreground : null);

  // Re-render once a minute so "Started N days ago" advances without a reload.
  let now = $state(new Date());
  $effect(() => {
    const timer = setInterval(() => (now = new Date()), 60_000);
    return () => clearInterval(timer);
  });
</script>

<!-- Kyra's own marks for the agents, not their makers' logos. -->
{#snippet agentMark(agent: string)}
  <svg class="agent {agent}" viewBox="0 0 14 14" aria-hidden="true">
    {#if agent === "claude"}
      <path d="M7 1.2v11.6M1.2 7h11.6M2.9 2.9l8.2 8.2M11.1 2.9l-8.2 8.2" />
    {:else}
      <path d="M7 1.4l4.8 2.8v5.6L7 12.6 2.2 9.8V4.2z" /><path d="M5.1 5.8 6.6 7 5.1 8.2M7.5 8.6H9" />
    {/if}
  </svg>
{/snippet}
{#snippet code()}<svg viewBox="0 0 14 14" aria-hidden="true"><path d="M4.5 3.5 1 7 4.5 10.5M9.5 3.5 13 7 9.5 10.5" /></svg>{/snippet}
{#snippet doc()}<svg viewBox="0 0 14 14" aria-hidden="true"><path d="M3 1.5h5.5L11 4v8.5H3zM8.5 1.5V4H11M5 7h4M5 9.5h4" /></svg>{/snippet}

<ul class="lanes" aria-label={t("lanes.list.label")}>
  {#each lanes as lane (lane.id)}
    {@const started = formatStarted(lane.createdAt, now, { locale: language(), label: (when) => t("lanes.started", { when }) })}
    {@const git = gitLine(lane)}
    {@const path = lanePath(lane, home)}
    {@const look = laneLook(lane)}
    {@const show = shows[lane.id] ?? { code: null, doc: false }}
    {@const agent = agentOf(lane)}
    {@const showsAny = agent !== null || show.code !== null || show.doc}
    <li class={look}>
      <button class:active={lane.id === shownId}
        aria-current={lane.id === shownId ? "true" : undefined} onclick={() => onSelect(lane.id)}
        title={lane.liveCwd ?? lane.cwd}>
        <LaneIcon {look} />
        <span class="head">
        <span class="title">{laneHeading(lane, home)}</span>
        {#if showsAs === "icons" && showsAny}
          <span class="shows icons" aria-label={said(agent, show)}>
            {#if agent}<span title={agent}>{@render agentMark(agent)}</span>{/if}
            {#if show.code}<span class="code" style:color={show.code.color} title={t("lanes.shows.codeTitle", { name: show.code.name })}>{@render code()}</span>{/if}
            {#if show.doc}<span title={t("lanes.shows.docTitle")}>{@render doc()}</span>{/if}
          </span>
        {/if}
        </span>
        {#if git}
          <span class="git">{git}</span>
        {/if}
        {#if reviewing[lane.id]}
          <span class="reviewing">{t("lanes.reviewing", { folder: reviewing[lane.id] })}</span>
        {/if}
        <span class="status">{laneStatus(lane)}</span>
        <span class="cwd">{path}</span>
        {#if started}
          <span class="started" title={lane.createdAt}>{started}</span>
        {/if}
        {#if showsAs === "line" && showsAny}
          <span class="shows line">
            {#if agent}<span>{@render agentMark(agent)}{agent}</span>{/if}
            {#if show.code}<span class="code" style:color={show.code.color}>{@render code()}{show.code.name}</span>{/if}
            {#if show.doc}<span>{@render doc()}{t("lanes.shows.docShort")}</span>{/if}
          </span>
        {/if}
      </button>
      <button class="forget" aria-label={t("lanes.close.label")} title={t("lanes.close.label")} onclick={() => onClose(lane.id)}>
        <svg viewBox="0 0 10 10" width="10" height="10" aria-hidden="true">
          <path d="M2 2 8 8M8 2 2 8" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
        </svg>
      </button>
    </li>
  {:else}
    <li class="empty">{t("lanes.list.empty")}</li>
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
    font-weight: 700;
  }
  /* Its icons drawn thicker too, each in its own color. */
  button.active :global(svg) {
    stroke-width: 2.2;
  }
  button.active .shows svg {
    stroke-width: 2.2;
  }
  /* Its name always in full white, even for a terminal without an agent, whose name is muted elsewhere. */
  li button.active .title {
    color: var(--k-text);
  }
  button:not(.active, .forget) {
    opacity: 0.6;
  }
  button:not(.active, .forget):hover,
  button:not(.active, .forget):focus-visible {
    opacity: 1;
  }
  .shows {
    display: flex;
    align-items: center;
    gap: 5px;
    color: var(--k-muted);
  }
  .shows svg {
    width: 13px;
    height: 13px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.5;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
  .head {
    display: flex;
    grid-column: 2;
    gap: 6px;
    align-items: center;
    min-width: 0;
  }
  .head .title {
    flex: 1;
    min-width: 0;
  }
  /* Each agent in a color of its own; the others take the lane's muted one. */
  .shows .agent.claude {
    stroke: var(--k-claude);
  }
  .shows .agent.codex {
    stroke: var(--k-text);
  }
  .shows.icons {
    flex: none;
  }
  .shows.line {
    grid-column: 2;
    gap: 9px;
    margin-top: 2px;
    font-size: 11.5px;
  }
  .shows.line > span {
    display: inline-flex;
    align-items: center;
    gap: 3px;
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

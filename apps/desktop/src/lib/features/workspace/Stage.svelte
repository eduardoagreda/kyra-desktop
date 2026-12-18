<!-- Where the review and the terminal go. "Side by side": the review above, the terminal in a strip below. "One at a
     time": one of Terminal, Code and Docs fills the space and the others wait, hidden but whole, so that nothing is lost
     and the terminal is never made smaller than it was. The terminal's element stays in the same place of the tree in every
     layout: it is the same live session. -->
<script lang="ts">
  import { onMount, type Snippet } from "svelte";
  import type { ReviewLayout } from "../../platform/protocol";
  import {
    clampSizes,
    effectiveLayout,
    MIN_STRIP_PX,
    panesOf,
    shownPane,
    stepStrip,
    stripAt,
    type Pane,
  } from "../review/layout";
  import Divider from "./Divider.svelte";
  import { t } from "../../i18n/language.svelte";

  type Sizes = { docsShare: number; terminalStripPx: number };
  /** What the review is told about its place. `pane` only counts when `stacked`. */
  export type ReviewView = {
    stacked: boolean;
    pane: "code" | "docs";
    docsShare: number;
    /** The document's divider is being dragged to this share. */
    onDocsShare: (share: number) => void;
    onDocsShareEnd: () => void;
  };

  let {
    layout,
    sizes,
    reviewing,
    hasCode,
    chosen,
    onPane,
    onSizes,
    reviewArea,
    terminals,
  }: {
    /** What the user prefers; a narrow window may use the other one for a while. */
    layout: ReviewLayout;
    sizes: Sizes;
    /** There is a review to show above or beside the terminal. */
    reviewing: boolean;
    hasCode: boolean;
    /** The pane the user picked in "One at a time", if any. */
    chosen: Pane | undefined;
    onPane: (pane: Pane) => void;
    /** A divider was let go: these sizes are the new ones. */
    onSizes: (patch: Partial<Sizes>) => void;
    reviewArea: Snippet<[ReviewView]>;
    terminals: Snippet;
  } = $props();

  let stage: HTMLElement;
  let body: HTMLElement;
  let width = $state(0);
  let height = $state(0);
  onMount(() => {
    const measure = () => {
      width = stage.clientWidth;
      height = stage.clientHeight;
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(stage);
    return () => observer.disconnect();
  });

  const stacked = $derived(effectiveLayout(layout, width) === "one-at-a-time");
  const panes = $derived(panesOf({ hasCode }));
  const pane = $derived(shownPane(chosen, panes));

  /** What a divider being dragged says it is, until it is let go. */
  let drag = $state<Partial<Sizes>>({});
  const live = $derived(
    clampSizes(
      { docsShare: drag.docsShare ?? sizes.docsShare, terminalStripPx: drag.terminalStripPx ?? sizes.terminalStripPx },
      height,
    ),
  );

  const stripMove = (_x: number, y: number) => {
    const { top, height: tall } = body.getBoundingClientRect();
    drag.terminalStripPx = stripAt(y, { top, height: tall });
  };
  const stripKey = (key: string) => {
    const next = stepStrip(live.terminalStripPx, key, height);
    if (next === null) return false;
    drag.terminalStripPx = next;
    return true;
  };
  function stripRelease() {
    const terminalStripPx = Math.round(live.terminalStripPx);
    drag.terminalStripPx = undefined;
    onSizes({ terminalStripPx });
  }

  const view: ReviewView = {
    get stacked() {
      return stacked;
    },
    get pane() {
      return pane === "code" ? "code" : "docs";
    },
    get docsShare() {
      return live.docsShare;
    },
    onDocsShare: (share) => (drag.docsShare = share),
    onDocsShareEnd() {
      const docsShare = Math.round(live.docsShare * 1000) / 1000;
      drag.docsShare = undefined;
      onSizes({ docsShare });
    },
  };

  const labels = (): Record<Pane, string> => ({
    terminal: t("workspace.stage.terminal"),
    code: t("workspace.stage.code"),
    docs: t("workspace.stage.docs"),
  });
  const waiting = $derived(stacked && reviewing);
</script>

<div class="stage" bind:this={stage}>
  {#if waiting}
    <div class="switch" role="group" aria-label={t("workspace.stage.show")}>
      {#each panes as option (option)}
        <button type="button" aria-pressed={option === pane} onclick={() => onPane(option)}>{labels()[option]}</button>
      {/each}
    </div>
  {/if}
  <div class="body" class:stacked bind:this={body}>
    {#if reviewing}
      <div class="area" class:hidden={waiting && pane === "terminal"} inert={waiting && pane === "terminal"}>
        {@render reviewArea(view)}
      </div>
      {#if !stacked}
        <Divider
          orientation="horizontal"
          label={t("workspace.stage.resize")}
          now={Math.round(live.terminalStripPx)}
          min={MIN_STRIP_PX}
          max={Math.max(MIN_STRIP_PX, Math.floor(height / 2))}
          onMove={stripMove}
          onKey={stripKey}
          onRelease={stripRelease}
        />
      {/if}
    {/if}
    <div
      class="slot"
      class:strip={reviewing && !stacked}
      class:hidden={waiting && pane !== "terminal"}
      inert={waiting && pane !== "terminal"}
      style:--strip="{live.terminalStripPx}px"
    >
      {@render terminals()}
    </div>
  </div>
</div>

<style>
  .stage {
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
  }
  .switch {
    display: flex;
    flex: none;
    gap: 4px;
    padding: 4px 8px;
    border-bottom: 1px solid var(--k-border);
  }
  .switch button {
    padding: 2px 12px;
    border: 1px solid var(--k-border);
    border-radius: 4px;
    background: var(--k-raised);
    color: inherit;
    font: inherit;
    cursor: pointer;
  }
  .switch button[aria-pressed="true"] {
    border-color: var(--k-accent);
    background: var(--k-accent-strong);
  }
  .body {
    display: flex;
    flex: 1;
    flex-direction: column;
    min-height: 0;
  }
  .area {
    display: grid;
    flex: 1;
    min-width: 0;
    min-height: 0;
  }
  .slot {
    display: grid;
    flex: 1;
    min-width: 0;
    min-height: 0;
  }
  /* The strip's rows and the 4 px around them are in `terminalStripPx`; only its height changes: it is the same terminal. */
  .slot.strip {
    flex: none;
    height: var(--strip);
  }
  /* Every pane in the same place and of the same size; the ones that are not shown only stop being seen. */
  .body.stacked {
    display: grid;
    grid-template: minmax(0, 1fr) / minmax(0, 1fr);
  }
  .body.stacked > .area,
  .body.stacked > .slot {
    grid-area: 1 / 1;
  }
  .hidden {
    visibility: hidden;
  }
</style>

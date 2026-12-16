<!-- Only for Stage's tests: a stand-in for the review and the terminal, and a count of how often the terminal's
     element was made and thrown away. -->
<script module lang="ts">
  export const counts = { made: 0, thrown: 0 };
</script>

<script lang="ts">
  import type { Pane } from "../review/layout";
  import type { ReviewLayout } from "../../platform/protocol";
  import Stage from "./Stage.svelte";

  let {
    layout,
    reviewing,
    hasCode = true,
    chosen,
    sizes = { docsShare: 0.45, terminalStripPx: 200 },
    onPane,
    onSizes,
  }: {
    layout: ReviewLayout;
    reviewing: boolean;
    hasCode?: boolean;
    chosen?: Pane;
    sizes?: { docsShare: number; terminalStripPx: number };
    onPane: (pane: Pane) => void;
    onSizes: (patch: Partial<{ docsShare: number; terminalStripPx: number }>) => void;
  } = $props();

  function track(_node: HTMLElement) {
    counts.made++;
    return { destroy: () => counts.thrown++ };
  }
</script>

<Stage {layout} {sizes} {reviewing} {hasCode} {chosen} {onPane} {onSizes}>
  {#snippet reviewArea(view)}
    <p class="review-probe" data-stacked={view.stacked} data-pane={view.pane} data-share={view.docsShare}>review</p>
  {/snippet}
  {#snippet terminals()}
    <p class="terminal-probe" use:track>terminal</p>
  {/snippet}
</Stage>

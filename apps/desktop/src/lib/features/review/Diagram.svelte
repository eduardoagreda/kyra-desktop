<!-- A mermaid fence: its diagram, or its source and why it could not be drawn. Mermaid is loaded when one is first drawn. -->
<script module lang="ts">
  let drawn = 0;
</script>

<script lang="ts">
  import { untrack } from "svelte";
  import { t } from "../../i18n/language.svelte";
  import { terminalFont } from "../../platform/theme";
  import { renderMermaid } from "./mermaid";

  let {
    source,
    changed,
    onBusy,
  }: {
    source: string;
    changed: boolean;
    /** 1 when it starts to be drawn, and -1 once it is, or is not needed any more. */
    onBusy: (by: 1 | -1) => void;
  } = $props();

  // By value: another version of the document gives the same source again, which is not to be drawn again.
  const wanted = $derived(source);
  /** What the last source gave; the diagram stays while a new one is drawn. */
  let result = $state.raw<{ svg: string } | { error: string } | null>(null);

  $effect(() => {
    const mine = wanted;
    let current = true;
    let busy = true;
    untrack(() => onBusy(1));
    const rest = () => {
      if (busy) untrack(() => onBusy(-1));
      busy = false;
    };
    void renderMermaid(`kyra-diagram-${++drawn}`, mine).then((answer) => {
      if (current) result = answer;
      rest();
    });
    return () => {
      current = false;
      rest();
    };
  });
</script>

<div class="block diagram" class:changed>
  {#if result && "svg" in result}
    <!-- Mermaid sanitises its own output in strict mode. -->
    <div class="svg" role="img" aria-label={t("docs.diagram")}>{@html result.svg}</div>
  {:else}
    <pre style:font-family={terminalFont.fontFamily}><code>{source}</code></pre>
    {#if result}<p class="problem" role="alert">{t("docs.diagramFailed", { error: result.error })}</p>{/if}
  {/if}
</div>

<style>
  .svg {
    overflow-x: auto;
  }
  .svg :global(svg) {
    max-width: 100%;
    height: auto;
  }
  pre {
    margin: 0;
    padding: 8px 10px;
    overflow-x: auto;
    background: var(--k-surface);
    white-space: pre;
  }
  .problem {
    margin: 6px 0 0;
    padding: 6px 10px;
    background: var(--k-removed-line);
  }
</style>

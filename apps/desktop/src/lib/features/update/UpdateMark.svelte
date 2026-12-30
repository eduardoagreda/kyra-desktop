<!-- The line at the foot of the lane list while a newer version is pending. -->
<script lang="ts">
  import { t } from "../../i18n/language.svelte";

  let {
    version,
    ready = false,
    onOpen,
  }: {
    version: string | null;
    /** It only waits for the restart. */
    ready?: boolean;
    onOpen: () => void;
  } = $props();
</script>

<!-- Always there: a screen reader only tells what changes in it. -->
<div role="status">
  {#if version !== null}
    <button type="button" onclick={onOpen}>{t(ready ? "update.mark.ready" : "update.mark", { version })}</button>
  {/if}
</div>

<style>
  button {
    width: 100%;
    padding: 6px 10px;
    border: 0;
    border-bottom: 1px solid var(--k-border);
    background: transparent;
    color: var(--k-accent-soft);
    font: 12px ui-monospace, monospace;
    text-align: left;
    cursor: pointer;
  }
</style>

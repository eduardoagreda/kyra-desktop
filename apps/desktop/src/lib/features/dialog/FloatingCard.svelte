<!-- A card at the bottom right that says how something goes. It blocks nothing: it takes no focus and no key. -->
<script module lang="ts">
  /** The room the card takes at the corner, which the toasts leave free. */
  export const CARD_ROOM = "--k-card-room";
</script>

<script lang="ts">
  import type { Snippet } from "svelte";

  let { id, title, children, buttons }: { id: string; title: string; children: Snippet; buttons: Snippet } = $props();

  let height = $state(0);
  $effect(() => {
    document.documentElement.style.setProperty(CARD_ROOM, `${height + 8}px`);
    return () => document.documentElement.style.removeProperty(CARD_ROOM);
  });
</script>

<div class="card" role="region" aria-labelledby={id} bind:offsetHeight={height}>
  <h2 {id}>{title}</h2>
  <div class="content">{@render children()}</div>
  <div class="buttons">{@render buttons()}</div>
</div>

<style>
  .card {
    /* Solid whatever the window's opacity: the terminal behind must not show through the text. */
    --k-canvas: var(--k-solid-canvas);
    --k-surface: var(--k-solid-surface);
    --k-raised: var(--k-solid-raised);
    position: fixed;
    right: 16px;
    bottom: 16px;
    z-index: 10;
    display: flex;
    flex-direction: column;
    box-sizing: border-box;
    width: min(360px, calc(100vw - 32px));
    max-height: 60vh;
    padding: 14px 16px;
    border: 1px solid var(--k-border);
    border-radius: 8px;
    background: var(--k-surface);
    color: var(--k-text);
    font: 13px system-ui, sans-serif;
    box-shadow: 0 6px 20px var(--k-shadow);
  }
  h2 {
    margin: 0 0 6px;
    font-size: 14px;
  }
  .content {
    min-height: 0;
    overflow-y: auto;
  }
  .buttons {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 10px;
  }
  /* The buttons are the caller's. */
  .buttons :global(button) {
    padding: 4px 14px;
    border: 1px solid var(--k-border);
    border-radius: 4px;
    background: var(--k-raised);
    color: inherit;
  }
  .buttons :global(button.primary) {
    background: var(--k-accent-strong);
    border-color: var(--k-accent);
  }
</style>

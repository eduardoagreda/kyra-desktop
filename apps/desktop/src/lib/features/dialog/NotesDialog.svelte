<!-- A dialog that shows what versions of Kyra brought: "What's new" and the offer of a new one. -->
<script lang="ts">
  import { onMount, type Snippet } from "svelte";
  import { dialogKeydown } from "./keys";
  import { renderBlocks } from "../review/markdown";

  let {
    id,
    title,
    notes,
    onConfirm,
    onCancel,
    intro,
    outro,
    buttons,
  }: {
    /** Names the dialog's heading, for its label. */
    id: string;
    title: string;
    /** Newest first. */
    notes: { version: string; body: string }[];
    onConfirm: () => void;
    onCancel: () => void;
    intro?: Snippet;
    outro?: Snippet;
    buttons: Snippet;
  } = $props();

  let dialog: HTMLDivElement;
  const onkeydown = dialogKeydown(() => dialog, () => onConfirm(), () => onCancel());
  // The notes of an offer come from the release, so they are untrusted: the renderer of documents is made for that
  // (no embedded HTML, no image that loads by itself, no link that goes anywhere without a handler).
  const sections = $derived(notes.map((note) => ({ version: note.version, html: renderBlocks(note.body, null).map((b) => b.html).join("") })));

  onMount(() => dialog.focus());
</script>

<svelte:window onkeydowncapture={onkeydown} />

<div class="backdrop">
  <div class="dialog" role="dialog" aria-modal="true" aria-labelledby={id} tabindex="-1" bind:this={dialog}>
    <h2 {id}>{title}</h2>
    {@render intro?.()}
    <div class="notes">
      <!-- Not keyed by version: one that came twice must not break the dialog. -->
      {#each sections as section}
        <section>
          {#if sections.length > 1}<div class="version">{section.version}</div>{/if}
          <!-- eslint-disable-next-line svelte/no-at-html-tags -->
          {@html section.html}
        </section>
      {/each}
    </div>
    {@render outro?.()}
    <div class="buttons">{@render buttons()}</div>
  </div>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    display: grid;
    place-items: center;
    background: var(--k-shadow);
    z-index: 20;
  }
  .dialog {
    /* Solid whatever the window's opacity: the terminal behind must not show through the text. */
    --k-canvas: var(--k-solid-canvas);
    --k-surface: var(--k-solid-surface);
    --k-raised: var(--k-solid-raised);
    display: flex;
    flex-direction: column;
    width: min(560px, 90vw);
    max-height: 80vh;
    padding: 16px 18px;
    border: 1px solid var(--k-border);
    border-radius: 8px;
    background: var(--k-surface);
    color: var(--k-text);
    font: 13px system-ui, sans-serif;
    outline: none;
  }
  h2 {
    margin: 0 0 8px;
    font-size: 15px;
  }
  .notes {
    overflow-y: auto;
    line-height: 1.5;
  }
  .version {
    margin: 16px 0 0;
    font-size: 14px;
    font-weight: 600;
    color: var(--k-accent-soft);
  }
  .notes :global(h3) {
    margin: 12px 0 2px;
    font-size: 13px;
  }
  .notes :global(ul) {
    margin: 4px 0;
    padding-left: 18px;
  }
  .notes :global(li) {
    margin: 3px 0;
  }
  .notes :global(code) {
    padding: 0 3px;
    border-radius: 3px;
    background: var(--k-raised);
    font: 12px "SF Mono", Menlo, monospace;
  }
  .notes :global(p) {
    margin: 4px 0;
    color: var(--k-muted);
  }
  .buttons {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 14px;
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

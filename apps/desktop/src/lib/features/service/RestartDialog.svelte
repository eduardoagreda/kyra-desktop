<script lang="ts">
  import { onMount } from "svelte";
  import { dialogKeydown } from "../dialog/keys";
  import { t } from "../../i18n/language.svelte";

  let { onConfirm, onCancel }: { onConfirm: () => void; onCancel: () => void } = $props();

  let dialog: HTMLDivElement;

  const onkeydown = dialogKeydown(() => dialog, () => onConfirm(), () => onCancel());

  onMount(() => dialog.focus());
</script>

<svelte:window onkeydowncapture={onkeydown} />

<div class="backdrop">
  <div class="dialog" role="alertdialog" aria-modal="true" aria-labelledby="restart-title" tabindex="-1" bind:this={dialog}>
    <h2 id="restart-title">{t("service.restartConfirm")}</h2>
    <div class="buttons">
      <button type="button" onclick={onCancel}>{t("lanes.closeDialog.cancel")}</button>
      <button type="button" class="danger" onclick={onConfirm}>{t("service.restart")}</button>
    </div>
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
    width: min(420px, 90vw);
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
  .buttons {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 14px;
  }
  button {
    padding: 4px 14px;
    border: 1px solid var(--k-border);
    border-radius: 4px;
    background: var(--k-raised);
    color: inherit;
  }
  button.danger {
    background: var(--k-danger);
    border-color: var(--k-danger);
  }
</style>

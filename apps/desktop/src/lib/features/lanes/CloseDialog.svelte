<script lang="ts">
  import { onMount } from "svelte";
  import { dialogKeydown } from "../dialog/keys";
  import { t } from "../../i18n/language.svelte";

  let {
    title,
    agent,
    onConfirm,
    onCancel,
  }: {
    /** The lane's title, e.g. `kyra`. */
    title: string;
    /** The agent in front of the terminal, or null when Kyra could not tell. */
    agent: string | null;
    onConfirm: () => void;
    onCancel: () => void;
  } = $props();

  let dialog: HTMLDivElement;

  const onkeydown = dialogKeydown(() => dialog, () => onConfirm(), () => onCancel());

  onMount(() => dialog.focus());
</script>

<svelte:window onkeydowncapture={onkeydown} />

<div class="backdrop">
  <div
    class="dialog"
    role="alertdialog"
    aria-modal="true"
    aria-labelledby="close-title"
    aria-describedby="close-text"
    tabindex="-1"
    bind:this={dialog}
  >
    <h2 id="close-title">{t("lanes.closeDialog.title", { title })}</h2>
    <p id="close-text">
      {#if agent}
        <strong>{agent}</strong> {t("lanes.closeDialog.running", { agent })}
      {:else}
        {t("lanes.closeDialog.unknown")}
      {/if}
    </p>
    <div class="buttons">
      <button type="button" onclick={onCancel}>{t("lanes.closeDialog.cancel")}</button>
      <button type="button" class="danger" onclick={onConfirm}>{t("lanes.closeDialog.confirm")}</button>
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
  p {
    margin: 0 0 12px;
    line-height: 1.4;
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

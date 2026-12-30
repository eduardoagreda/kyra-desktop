<script lang="ts">
  import type { Toast } from "./toasts";
  import { t } from "../../i18n/language.svelte";

  let {
    toasts,
    onDismiss,
    onHover,
  }: { toasts: Toast[]; onDismiss: (id: number) => void; onHover: (id: number, on: boolean) => void } = $props();
</script>

<ol class="toasts" aria-label={t("toasts.label")}>
  {#each toasts as toast (toast.id)}
    <li
      role={toast.action || toast.good ? "status" : "alert"}
      class:info={toast.action}
      class:good={toast.good}
      onmouseenter={() => onHover(toast.id, true)} onmouseleave={() => onHover(toast.id, false)}
    >
      <div class="body">
        <span class="message">{toast.message}</span>
        {#if toast.action}
          <button class="action" disabled={toast.action.disabled} onclick={toast.action.run}>{toast.action.label}</button>
        {/if}
      </div>
      <button class="dismiss" aria-label={t("toasts.dismiss")} title={t("toasts.dismiss")} onclick={() => onDismiss(toast.id)}>×</button>
    </li>
  {/each}
</ol>

<style>
  .toasts {
    position: fixed;
    right: 16px;
    /* Above the card of an update, when there is one: FloatingCard.svelte sets its room. */
    bottom: calc(16px + var(--k-card-room, 0px));
    z-index: 10;
    display: flex;
    flex-direction: column;
    gap: 8px;
    max-width: 380px;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  li {
    display: flex;
    align-items: flex-start;
    gap: 8px;
    padding: 10px 12px;
    border: 1px solid var(--k-border);
    border-left: 3px solid var(--k-danger);
    border-radius: 6px;
    background: var(--k-raised);
    color: var(--k-text);
    font: 13px system-ui, sans-serif;
    box-shadow: 0 6px 20px var(--k-shadow);
  }
  /* An offer to do something, not an error. */
  li.info {
    border-left-color: var(--k-border);
  }
  li.good {
    border-left-color: var(--k-success);
  }
  .body {
    flex: 1;
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 6px;
  }
  .message {
    overflow-wrap: anywhere;
  }
  .action {
    padding: 4px 10px;
    border: 1px solid var(--k-border);
    border-radius: 4px;
    background: transparent;
    color: inherit;
    font: inherit;
    cursor: pointer;
  }
  .action:disabled {
    opacity: 0.45;
    cursor: default;
  }
  .dismiss {
    padding: 0 4px;
    border: 0;
    background: transparent;
    color: inherit;
    font-size: 16px;
    line-height: 1;
    opacity: 0.65;
    cursor: pointer;
  }
  .dismiss:hover {
    opacity: 1;
  }
</style>

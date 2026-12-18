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
    <li role="alert" onmouseenter={() => onHover(toast.id, true)} onmouseleave={() => onHover(toast.id, false)}>
      <span class="message">{toast.message}</span>
      <button aria-label={t("toasts.dismiss")} title={t("toasts.dismiss")} onclick={() => onDismiss(toast.id)}>×</button>
    </li>
  {/each}
</ol>

<style>
  .toasts {
    position: fixed;
    right: 16px;
    bottom: 16px;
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
  .message {
    flex: 1;
    overflow-wrap: anywhere;
  }
  button {
    padding: 0 4px;
    border: 0;
    background: transparent;
    color: inherit;
    font-size: 16px;
    line-height: 1;
    opacity: 0.65;
    cursor: pointer;
  }
  button:hover {
    opacity: 1;
  }
</style>

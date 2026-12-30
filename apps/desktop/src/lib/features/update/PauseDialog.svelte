<!-- The new version is ready: Kyra restarts when the count ends, now, or later. -->
<script lang="ts">
  import NotesDialog from "../dialog/NotesDialog.svelte";
  import { t } from "../../i18n/language.svelte";
  import type { Pause } from "./pause";

  let { view, onNow, onLater }: { view: Pause; onNow: () => void; onLater: () => void } = $props();

  // Not Enter: the pause comes up by itself, maybe while the person types.
  const confirm = () => {};
  const count = $derived(view.seconds);
</script>

<NotesDialog id="pause-title" title={t("update.pause.title", { version: view.version })} notes={[]} onConfirm={confirm} onCancel={onLater}>
  {#snippet intro()}
    {#if count !== null}
      <p class="count" role="timer">{count === 1 ? t("update.pause.countOne") : t("update.pause.count", { seconds: count })}</p>
    {:else if view.working.length > 0}
      <p class="count" role="status">{t("update.pause.working", { lanes: view.working.join(", ") })}</p>
    {:else}
      <p class="count" role="status">{t("update.pause.waits")}</p>
    {/if}
    {#if view.terminals === 1}
      <p>{t("update.pause.terminal")}</p>
    {:else if view.terminals !== null && view.terminals > 1}
      <p>{t("update.pause.terminals", { count: view.terminals })}</p>
    {/if}
    <p class="hint">{t("update.pause.later")}</p>
  {/snippet}
  {#snippet buttons()}
    <button type="button" onclick={onLater}>{t("update.later")}</button>
    <button type="button" class="primary" onclick={onNow}>{t("update.pause.now")}</button>
  {/snippet}
</NotesDialog>

<style>
  p {
    margin: 4px 0;
  }
  .count {
    margin: 8px 0;
    font-weight: 600;
    font-variant-numeric: tabular-nums;
  }
  .hint {
    margin-top: 12px;
    color: var(--k-text-muted);
  }
</style>

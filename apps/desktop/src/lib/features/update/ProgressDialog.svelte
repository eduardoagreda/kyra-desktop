<!-- How an update goes: its steps, and why it ended when it failed. Hiding it decides nothing: the update goes on. -->
<script lang="ts">
  import NotesDialog from "../dialog/NotesDialog.svelte";
  import { language, t } from "../../i18n/language.svelte";
  import { steps, type Progress } from "./progress";

  let {
    view,
    onHide,
    onClose,
    onReport,
  }: {
    view: Progress;
    onHide: () => void;
    onClose: () => void;
    /** Opens the issue of the failure, already written, in the browser. Without it a failure only closes. */
    onReport?: () => Promise<void>;
  } = $props();

  let notOpened = $state(false);
  /** A press while the issue is being opened opens no second one. */
  let opening = false;
  async function report() {
    if (opening) return;
    opening = true;
    notOpened = false;
    try {
      await onReport?.();
    } catch {
      notOpened = true;
    } finally {
      opening = false;
    }
  }

  const title = $derived(view.failure ? t("update.progress.failedTitle") : t("update.progress.title", { version: view.version }));
  const megabytes = (bytes: number) =>
    (bytes / (1024 * 1024)).toLocaleString(language(), { minimumFractionDigits: 1, maximumFractionDigits: 1 });
  const leave = () => (view.failure ? onClose() : onHide());
</script>

<NotesDialog id="progress-title" {title} notes={[]} onConfirm={leave} onCancel={leave}>
  {#snippet intro()}
    <ul>
      {#each steps(view) as { step, state } (step)}
        <li class={state}>
          <span>{t(`update.step.${step}`)} · {t(`update.stepState.${state}`)}</span>
          {#if step === "download" && state === "running"}
            <progress max={view.total || undefined} value={view.total ? view.done : undefined}></progress>
            {#if view.total}<span class="bytes">{t("update.progress.bytes", { done: megabytes(view.done), total: megabytes(view.total) })}</span>{/if}
          {/if}
        </li>
      {/each}
    </ul>
    {#if view.failure}
      <p class="why" role="alert">{t(view.failure.message)}</p>
      <p>{t("update.failed.unchanged")}</p>
      {#if onReport}<p class="hint">{t("update.report.hint")}</p>{/if}
      {#if notOpened}<p class="not-opened" role="alert">{t("update.report.failed")}</p>{/if}
    {/if}
  {/snippet}
  {#snippet buttons()}
    {#if view.failure && onReport}<button type="button" onclick={report}>{t("update.report.button")}</button>{/if}
    <button type="button" class="primary" onclick={leave}>{view.failure ? t("update.progress.close") : t("update.progress.hide")}</button>
  {/snippet}
</NotesDialog>

<style>
  ul {
    margin: 4px 0;
    padding: 0;
    list-style: none;
  }
  li {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    margin: 6px 0;
  }
  li.pending {
    color: var(--k-muted);
  }
  li.failed {
    color: var(--k-danger);
  }
  progress {
    flex: 1;
    min-width: 120px;
  }
  p {
    margin: 4px 0;
  }
  .why {
    margin-top: 12px;
    font-weight: 600;
  }
  .bytes,
  .hint {
    color: var(--k-muted);
  }
  .not-opened {
    color: var(--k-danger);
  }
</style>

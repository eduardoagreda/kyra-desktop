<!-- How an update goes: a card with its steps, which leaves Kyra free, and a dialog with why when it failed. Hiding the
     card decides nothing: the update goes on. -->
<script module lang="ts">
  /** The longest a press holds the button while the issue is being opened: long enough that a slow opening has ended,
   * so no second issue is opened, and one that never ends does not leave the button dead. */
  export const REPORT_HOLD_MS = 30_000;
</script>

<script lang="ts">
  import FloatingCard from "../dialog/FloatingCard.svelte";
  import NotesDialog from "../dialog/NotesDialog.svelte";
  import StateIcon from "./StateIcon.svelte";
  import { language, t } from "../../i18n/language.svelte";
  import { rows, type Progress } from "./progress";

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
  let held = false;
  /** Only the latest press holds the button and says how it went. */
  let presses = 0;
  async function report() {
    if (held) return;
    held = true;
    notOpened = false;
    const press = ++presses;
    const release = () => {
      if (press === presses) held = false;
    };
    const hold = setTimeout(release, REPORT_HOLD_MS);
    try {
      await onReport?.();
    } catch {
      if (press === presses) notOpened = true;
    } finally {
      clearTimeout(hold);
      release();
    }
  }

  const megabytes = (bytes: number) =>
    (bytes / (1024 * 1024)).toLocaleString(language(), { minimumFractionDigits: 1, maximumFractionDigits: 1 });
  // Not Enter: a failure can come up while the person types, and must be read.
  const confirm = () => {};
</script>

{#snippet list()}
  <ul>
    {#each rows(view) as { row, state } (row)}
      <li class={state}>
        <StateIcon {state} />
        <span>{t(`update.step.${row}`)}</span>
        <span class="state">{t(`update.stepState.${state}`)}</span>
        {#if row === "download" && state === "running"}
          <progress max={view.total || undefined} value={view.total ? view.done : undefined}></progress>
          {#if view.total}<span class="bytes">{t("update.progress.bytes", { done: megabytes(view.done), total: megabytes(view.total) })}</span>{/if}
        {:else if row === "download" && state === "done" && view.total}
          <span class="bytes">{t("update.progress.size", { total: megabytes(view.total) })}</span>
        {/if}
      </li>
    {/each}
  </ul>
{/snippet}

{#if view.failure}
  {@const failure = view.failure}
  <NotesDialog id="progress-title" title={t("update.progress.failedTitle")} notes={[]} onConfirm={confirm} onCancel={onClose}>
    {#snippet intro()}
      {@render list()}
      <p class="why" role="alert">{t(failure.message)}</p>
      <p>{t("update.failed.unchanged")}</p>
      {#if onReport}<p class="hint">{t("update.report.hint")}</p>{/if}
      {#if notOpened}<p class="not-opened" role="alert">{t("update.report.failed")}</p>{/if}
    {/snippet}
    {#snippet buttons()}
      {#if onReport}<button type="button" onclick={report}>{t("update.report.button")}</button>{/if}
      <button type="button" class="primary" onclick={onClose}>{t("update.progress.close")}</button>
    {/snippet}
  </NotesDialog>
{:else}
  <FloatingCard id="progress-title" title={t("update.progress.title", { version: view.version })}>
    {@render list()}
    {#snippet buttons()}
      <button type="button" onclick={onHide}>{t("update.progress.hide")}</button>
    {/snippet}
  </FloatingCard>
{/if}

<style>
  ul {
    margin: 4px 0;
    padding: 0;
    list-style: none;
  }
  li {
    position: relative;
    display: flex;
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
  /* The mark says it on screen; the words are for a screen reader. */
  .state {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip-path: inset(50%);
    white-space: nowrap;
  }
  progress {
    flex: 1;
    min-width: 60px;
    height: 6px;
    border: 0;
    border-radius: 3px;
    background: var(--k-raised);
    overflow: hidden;
    appearance: none;
    accent-color: var(--k-accent);
  }
  progress::-webkit-progress-bar {
    background: var(--k-raised);
  }
  progress::-webkit-progress-value {
    border-radius: 3px;
    background: var(--k-accent);
  }
  /* Its size is not known: a bar at work with no end. */
  progress:indeterminate {
    background: color-mix(in srgb, var(--k-accent) 45%, var(--k-raised));
  }
  p {
    margin: 4px 0;
  }
  .why {
    margin-top: 12px;
    font-weight: 600;
  }
  .bytes {
    margin-left: auto;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }
  .bytes,
  .hint {
    color: var(--k-muted);
  }
  .not-opened {
    color: var(--k-danger);
  }
</style>

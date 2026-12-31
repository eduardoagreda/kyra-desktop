<!-- Git Bash is missing: a dialog asks what to do; a card says how the install goes, and leaves the terminals free. -->
<script lang="ts">
  import { dialogKeydown } from "../dialog/keys";
  import FloatingCard from "../dialog/FloatingCard.svelte";
  import { t } from "../../i18n/language.svelte";
  import type { GitBashStep } from "../../platform/protocol";

  let {
    step,
    onInstall,
    onUsePowerShell,
    onClose,
  }: {
    /** null: the question, before anything is downloaded. */
    step: GitBashStep | null;
    onInstall: () => void;
    onUsePowerShell: () => void;
    onClose: () => void;
  } = $props();

  /** The keys of the question, while it is up. Enter on the dialog accepts nothing: what it would accept downloads a
   * program and runs it. */
  function asks(dialog: HTMLElement, close: () => void) {
    const keys = dialogKeydown(() => dialog, () => {}, close);
    window.addEventListener("keydown", keys, true);
    dialog.focus();
    return { destroy: () => window.removeEventListener("keydown", keys, true) };
  }

  const mb = (bytes: number) => Math.round(bytes / (1024 * 1024));
  const title = $derived.by(() => {
    if (step?.state === "ready") return t("gitBash.ready.title");
    return step?.state === "failed" ? t("gitBash.failed.title") : t("gitBash.installing.title");
  });
  /** What is read out: it changes when the step does, and not with each part downloaded. */
  const said = $derived.by(() => {
    if (step?.state === "ready") return t("gitBash.ready.body");
    if (step?.state === "failed") return t(`gitBash.failed.${step.reason}`);
    if (step?.state === "downloading") return t("gitBash.downloading");
    return step?.state === "installing" ? t("gitBash.running") : t("gitBash.looking");
  });
</script>

{#if step === null}
  <div class="backdrop">
    <div class="dialog" role="alertdialog" aria-modal="true" aria-labelledby="git-bash-title" aria-describedby="git-bash-body" tabindex="-1" use:asks={onClose}>
      <button type="button" class="close" aria-label={t("gitBash.close")} onclick={onClose}>×</button>
      <h2 id="git-bash-title">{t("gitBash.title")}</h2>
      <p id="git-bash-body">{t("gitBash.body")}</p>
      <div class="buttons">
        <button type="button" onclick={onUsePowerShell}>{t("gitBash.skip")}</button>
        <button type="button" class="primary" onclick={onInstall}>{t("gitBash.install")}</button>
      </div>
    </div>
  </div>
{:else}
  <!-- One card for every step: a screen reader tells only what changes in a region that was there. -->
  <FloatingCard id="git-bash-card" {title}>
    <span role="status">{said}</span>
    {#if step.state === "downloading"}
      <progress max={step.total} value={step.done} aria-label={said}></progress>
      <span>{t("gitBash.size", { done: mb(step.done), total: mb(step.total) })}</span>
    {/if}
    {#snippet buttons()}
      {#if step?.state === "ready"}
        <button type="button" onclick={onClose}>{t("dialog.done")}</button>
      {:else if step?.state === "failed"}
        <button type="button" onclick={onClose}>{t("gitBash.close")}</button>
        <button type="button" onclick={onUsePowerShell}>{t("gitBash.usePowerShell")}</button>
        <button type="button" class="primary" onclick={onInstall}>{t("gitBash.retry")}</button>
      {/if}
    {/snippet}
  </FloatingCard>
{/if}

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
    position: relative;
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
    margin: 0 24px 8px 0;
    font-size: 15px;
  }
  p {
    margin: 0;
  }
  progress {
    display: block;
    width: 100%;
    margin-top: 8px;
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
  button.primary {
    background: var(--k-accent-strong);
    border-color: var(--k-accent);
  }
  .close {
    position: absolute;
    top: 8px;
    right: 8px;
    padding: 0 7px;
    border-color: transparent;
    background: transparent;
  }
</style>

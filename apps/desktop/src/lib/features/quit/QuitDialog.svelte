<script lang="ts">
  import { onMount, untrack } from "svelte";
  import type { AgentInfo } from "../../platform/protocol";
  import { dialogKeydown } from "../dialog/keys";
  import { t } from "../../i18n/language.svelte";
  import { agentLine, stopLabel, type QuitChoice } from "./quit";

  let {
    agents,
    titleOf,
    onConfirm,
    onCancel,
    stopAtFirst = true,
    git = null,
  }: {
    agents: AgentInfo[];
    /** The lane title of a session, for the per-agent lines. */
    titleOf: (sessionId: string) => string;
    onConfirm: (choice: QuitChoice) => void;
    onCancel: () => void;
    stopAtFirst?: boolean;
    /** What Kyra is doing with Git, which quitting touches. */
    git?: "downloading" | "installing" | null;
  } = $props();

  let stopAgents = $state(untrack(() => stopAtFirst));
  let dontAsk = $state(false);
  let dialog: HTMLDivElement;

  const confirm = () => onConfirm({ stopAgents, dontAsk });

  const onkeydown = dialogKeydown(() => dialog, confirm, () => onCancel());

  onMount(() => dialog.focus());
</script>

<svelte:window onkeydowncapture={onkeydown} />

<div class="backdrop">
  <div
    class="dialog"
    role="alertdialog"
    aria-modal="true"
    aria-labelledby="quit-title"
    aria-describedby={git === null ? "quit-text" : "quit-text quit-git"}
    tabindex="-1"
    bind:this={dialog}
  >
    <h2 id="quit-title">{t("quit.title")}</h2>
    <p id="quit-text">
      {t("quit.text")}
    </p>
    {#if git !== null}
      <p id="quit-git">{t(`quit.git.${git}`)}</p>
    {/if}
    {#if agents.length > 0}
      <label><input type="checkbox" bind:checked={stopAgents} /> {stopLabel(agents)}</label>
      <ul>
        {#each agents as agent (agent.session_id)}
          <li>{agentLine(agent, titleOf(agent.session_id))}</li>
        {/each}
      </ul>
    {/if}
    <label><input type="checkbox" bind:checked={dontAsk} /> {t("quit.dontAsk")}</label>
    <div class="buttons">
      <button type="button" onclick={onCancel}>{t("quit.cancel")}</button>
      <button type="button" class="primary" onclick={confirm}>{t("quit.confirm")}</button>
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
    width: min(440px, 90vw);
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
  label {
    display: block;
    margin: 6px 0;
  }
  ul {
    margin: 0 0 8px 22px;
    padding: 0;
    font: 12px ui-monospace, monospace;
    opacity: 0.75;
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
</style>

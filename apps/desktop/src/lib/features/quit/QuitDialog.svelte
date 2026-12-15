<script lang="ts">
  import { onMount } from "svelte";
  import type { AgentInfo } from "../../platform/protocol";
  import { agentLine, dialogKey, stopLabel, type QuitChoice } from "./quit";

  let {
    agents,
    titleOf,
    onConfirm,
    onCancel,
  }: {
    agents: AgentInfo[];
    /** The lane title of a session, for the per-agent lines. */
    titleOf: (sessionId: string) => string;
    onConfirm: (choice: QuitChoice) => void;
    onCancel: () => void;
  } = $props();

  let stopAgents = $state(true);
  let dontAsk = $state(false);
  let dialog: HTMLDivElement;

  const confirm = () => onConfirm({ stopAgents, dontAsk });

  // The terminal behind never sees Esc or Enter; a focused button keeps its own Enter.
  function onkeydown(event: KeyboardEvent) {
    const action = dialogKey(event.key, (event.target as HTMLElement).tagName);
    if (action === "pass") return;
    event.preventDefault();
    if (action === "cancel") onCancel();
    else confirm();
  }

  onMount(() => dialog.focus());
</script>

<div class="backdrop">
  <div
    class="dialog"
    role="alertdialog"
    aria-modal="true"
    aria-labelledby="quit-title"
    aria-describedby="quit-text"
    tabindex="-1"
    bind:this={dialog}
    {onkeydown}
  >
    <h2 id="quit-title">Quit Kyra?</h2>
    <p id="quit-text">
      The window closes. Your terminals keep running in the background and will be here when you reopen Kyra.
    </p>
    {#if agents.length > 0}
      <label><input type="checkbox" bind:checked={stopAgents} /> {stopLabel(agents)}</label>
      <ul>
        {#each agents as agent (agent.session_id)}
          <li>{agentLine(agent, titleOf(agent.session_id))}</li>
        {/each}
      </ul>
    {/if}
    <label><input type="checkbox" bind:checked={dontAsk} /> Don't ask again</label>
    <div class="buttons">
      <button type="button" onclick={onCancel}>Cancel</button>
      <button type="button" class="primary" onclick={confirm}>Quit</button>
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

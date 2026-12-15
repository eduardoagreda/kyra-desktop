<script lang="ts">
  import { onMount } from "svelte";
  import { dialogKey } from "../quit/quit";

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

  // Listens on the window before anything else, so Enter works wherever focus was left (the ×, the terminal):
  // only a button inside the dialog keeps its own Enter.
  function onkeydown(event: KeyboardEvent) {
    const target = event.target as HTMLElement;
    const action = dialogKey(event.key, dialog.contains(target) ? target.tagName : "DIV");
    if (action === "pass") return;
    event.preventDefault();
    event.stopPropagation();
    if (action === "cancel") onCancel();
    else onConfirm();
  }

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
    <h2 id="close-title">Close {title}?</h2>
    <p id="close-text">
      {#if agent}
        <strong>{agent}</strong> is running in this terminal. Closing it stops {agent} and anything it was doing.
      {:else}
        Kyra could not check whether an agent is running in this terminal. Closing it stops whatever is running.
      {/if}
    </p>
    <div class="buttons">
      <button type="button" onclick={onCancel}>Cancel</button>
      <button type="button" class="danger" onclick={onConfirm}>Close</button>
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

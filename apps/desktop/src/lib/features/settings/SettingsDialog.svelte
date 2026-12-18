<!-- Kyra → Settings…: what is chosen here applies and is saved at once, so there is only Done. -->
<script lang="ts">
  import { onMount } from "svelte";
  import type { Preferences } from "../../platform/protocol";
  import { dialogKeydown } from "../dialog/keys";

  let {
    preferences,
    onChange,
    onClose,
  }: {
    preferences: Preferences;
    onChange: (patch: Partial<Preferences>) => void;
    onClose: () => void;
  } = $props();

  let dialog: HTMLDivElement;

  const onkeydown = dialogKeydown(() => dialog, () => onClose(), () => onClose());

  onMount(() => dialog.focus());
</script>

<svelte:window onkeydowncapture={onkeydown} />

<div class="backdrop">
  <div
    class="dialog"
    role="dialog"
    aria-modal="true"
    aria-labelledby="settings-title"
    tabindex="-1"
    bind:this={dialog}
  >
    <h2 id="settings-title">Settings</h2>
    <fieldset>
      <legend>Review layout</legend>
      <label>
        <input
          type="radio"
          name="review-layout"
          checked={preferences.reviewLayout === "side-by-side"}
          onchange={() => onChange({ reviewLayout: "side-by-side" })}
        />
        Side by side
      </label>
      <label>
        <input
          type="radio"
          name="review-layout"
          checked={preferences.reviewLayout === "one-at-a-time"}
          onchange={() => onChange({ reviewLayout: "one-at-a-time" })}
        />
        One at a time
      </label>
    </fieldset>
    <fieldset>
      <legend>Tree of documents</legend>
      {#each [["popover", "Over the document, when its name is clicked"], ["beside", "Beside the document"], ["sidebar", "In the left column"]] as const as [value, text] (value)}
        <label>
          <input type="radio" name="doc-tree" checked={preferences.docTree === value} onchange={() => onChange({ docTree: value })} />
          {text}
        </label>
      {/each}
    </fieldset>
    <fieldset>
      <legend>What each lane shows</legend>
      {#each [["icons", "Icons beside its name"], ["line", "A line with icons and names"]] as const as [value, text] (value)}
        <label>
          <input type="radio" name="lane-shows" checked={preferences.laneShows === value} onchange={() => onChange({ laneShows: value })} />
          {text}
        </label>
      {/each}
    </fieldset>
    <label class="opacity">
      Window opacity
      <input
        type="range"
        min="50"
        max="100"
        step="5"
        value={preferences.windowOpacity}
        oninput={(e) => onChange({ windowOpacity: Number(e.currentTarget.value) })}
      />
      <span>{preferences.windowOpacity}%</span>
    </label>
    <label>
      <input type="checkbox" checked={preferences.confirmQuit} onchange={(e) => onChange({ confirmQuit: e.currentTarget.checked })} />
      Ask before quitting
    </label>
    <label>
      <input type="checkbox" checked={preferences.stopAgents} onchange={(e) => onChange({ stopAgents: e.currentTarget.checked })} />
      Stop agents when quitting
    </label>
    <div class="buttons">
      <button type="button" class="primary" onclick={onClose}>Done</button>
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
  fieldset {
    margin: 0 0 8px;
    padding: 0;
    border: 0;
  }
  legend {
    padding: 0;
    margin-bottom: 2px;
    font-weight: 600;
  }
  label {
    display: block;
    margin: 6px 0;
  }
  .buttons {
    display: flex;
    justify-content: flex-end;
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

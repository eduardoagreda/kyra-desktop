<!-- Kyra → Settings…: what is chosen here applies and is saved at once, so there is only Done. -->
<script lang="ts">
  import { onMount } from "svelte";
  import type { Preferences } from "../../platform/protocol";
  import { dialogKeydown } from "../dialog/keys";
  import { t } from "../../i18n/language.svelte";
  import { CommandFailed } from "../../platform/errors";

  let {
    preferences,
    onChange,
    onClose,
    pending,
    onCheck,
    onSee,
  }: {
    preferences: Preferences;
    onChange: (patch: Partial<Preferences>) => void;
    onClose: () => void;
    /** The newer version found, if any. */
    pending: string | null;
    /** Asks for a new version; true when there is one, which then arrives as `pending`. */
    onCheck: () => Promise<boolean>;
    /** Shows what the pending version changed. */
    onSee: () => void;
  } = $props();

  let checking = $state(false);
  let answer = $state<{ upToDate: true } | { reason: string } | null>(null);
  async function check() {
    checking = true;
    answer = null;
    try {
      if (!(await onCheck())) answer = { upToDate: true };
    } catch (cause) {
      answer = { reason: cause instanceof CommandFailed ? cause.detail : String(cause) };
    }
    checking = false;
  }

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
    <h2 id="settings-title">{t("settings.title")}</h2>
    <fieldset>
      <legend>{t("settings.language")}</legend>
      {#each [["system", t("settings.language.system")], ["en", t("settings.language.en")], ["es", t("settings.language.es")]] as const as [value, text] (value)}
        <label>
          <input type="radio" name="language" checked={preferences.language === value} onchange={() => onChange({ language: value })} />
          {text}
        </label>
      {/each}
    </fieldset>
    <fieldset>
      <legend>{t("settings.reviewLayout")}</legend>
      <label>
        <input
          type="radio"
          name="review-layout"
          checked={preferences.reviewLayout === "side-by-side"}
          onchange={() => onChange({ reviewLayout: "side-by-side" })}
        />
        {t("settings.reviewLayout.sideBySide")}
      </label>
      <label>
        <input
          type="radio"
          name="review-layout"
          checked={preferences.reviewLayout === "one-at-a-time"}
          onchange={() => onChange({ reviewLayout: "one-at-a-time" })}
        />
        {t("settings.reviewLayout.oneAtATime")}
      </label>
    </fieldset>
    <fieldset>
      <legend>{t("settings.docTree")}</legend>
      {#each [["popover", t("settings.docTree.popover")], ["beside", t("settings.docTree.beside")], ["sidebar", t("settings.docTree.sidebar")]] as const as [value, text] (value)}
        <label>
          <input type="radio" name="doc-tree" checked={preferences.docTree === value} onchange={() => onChange({ docTree: value })} />
          {text}
        </label>
      {/each}
    </fieldset>
    <fieldset>
      <legend>{t("settings.laneShows")}</legend>
      {#each [["icons", t("settings.laneShows.icons")], ["line", t("settings.laneShows.line")]] as const as [value, text] (value)}
        <label>
          <input type="radio" name="lane-shows" checked={preferences.laneShows === value} onchange={() => onChange({ laneShows: value })} />
          {text}
        </label>
      {/each}
    </fieldset>
    <label class="opacity">
      {t("settings.windowOpacity")}
      <input
        type="range"
        min="30"
        max="100"
        step="5"
        value={preferences.windowOpacity}
        oninput={(e) => onChange({ windowOpacity: Number(e.currentTarget.value) })}
      />
      <span>{preferences.windowOpacity}%</span>
    </label>
    <label>
      <input type="checkbox" checked={preferences.confirmQuit} onchange={(e) => onChange({ confirmQuit: e.currentTarget.checked })} />
      {t("settings.confirmQuit")}
    </label>
    <label>
      <input type="checkbox" checked={preferences.stopAgents} onchange={(e) => onChange({ stopAgents: e.currentTarget.checked })} />
      {t("settings.stopAgents")}
    </label>
    <label>
      <input type="checkbox" checked={preferences.checkUpdates} onchange={(e) => onChange({ checkUpdates: e.currentTarget.checked })} />
      {t("settings.checkUpdates")}
    </label>
    <div class="check">
      <button type="button" disabled={checking} onclick={check}>{t("settings.checkNow")}</button>
      <!-- Always there: a screen reader only tells what changes in it. -->
      <span role="status">
        {#if answer && "reason" in answer}
          {t("settings.checkFailed", { reason: answer.reason })}
        {:else if answer && pending === null}
          {t("settings.upToDate")}
        {/if}
      </span>
    </div>
    {#if pending !== null}
      <div class="check">
        <span>{t("update.title", { version: pending })}</span>
        <button type="button" onclick={onSee}>{t("settings.seeUpdate")}</button>
      </div>
    {/if}
    <div class="buttons">
      <button type="button" class="primary" onclick={onClose}>{t("dialog.done")}</button>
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
  .check {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .check + .check {
    margin-top: 8px;
  }
  .check button {
    flex: none;
  }
  .check span {
    min-width: 0;
    overflow-wrap: anywhere;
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

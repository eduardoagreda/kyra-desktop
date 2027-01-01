<!-- Kyra → Settings…: what is chosen here applies and is saved at once, so there is only Done. -->
<script module lang="ts">
  export type SettingsTab = "appearance" | "quitting" | "updates";
  const TABS: readonly SettingsTab[] = ["appearance", "quitting", "updates"];
</script>

<script lang="ts">
  import { onMount, type Snippet, untrack } from "svelte";
  import type { Preferences } from "../../platform/protocol";
  import { dialogKeydown } from "../dialog/keys";
  import { checkStatus, type Check } from "../update/offer";
  import { t } from "../../i18n/language.svelte";
  import { hasReview, system } from "../../platform/theme";
  import { CommandFailed } from "../../platform/errors";

  let {
    preferences,
    onChange,
    onClose,
    pending,
    onCheck,
    onSee,
    installs = false,
    start = "appearance",
    gitBashMissing = false,
    onInstallGitBash = () => {},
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
    /** Whether the steps before installing an update exist in this build. */
    installs?: boolean;
    /** The tab it opens at. */
    start?: SettingsTab;
    /** Windows alone: this computer has no Git Bash. */
    gitBashMissing?: boolean;
    onInstallGitBash?: () => void;
  } = $props();

  let asked = $state.raw<Check>("none");
  const status = $derived(checkStatus(asked, pending));
  async function check() {
    asked = "checking";
    try {
      await onCheck();
      asked = "done";
    } catch (cause) {
      asked = { reason: cause instanceof CommandFailed ? cause.detail : String(cause) };
    }
  }

  let tab = $state(untrack(() => start));
  function moveTab(event: KeyboardEvent) {
    const by = { ArrowRight: 1, ArrowLeft: -1 }[event.key];
    if (by === undefined) return;
    event.preventDefault();
    tab = TABS[(TABS.indexOf(tab) + by + TABS.length) % TABS.length];
    document.getElementById(`settings-tab-${tab}`)?.focus();
  }

  let dialog: HTMLDivElement;

  const keys = dialogKeydown(() => dialog, () => onClose(), () => onClose());
  /** In a text of several lines, Enter is the text's own. */
  function onkeydown(event: KeyboardEvent) {
    if (event.key === "Enter" && event.target instanceof HTMLTextAreaElement) event.stopPropagation();
    else keys(event);
  }

  onMount(() => dialog.focus());
</script>

<!-- All of them stay in place, so that the dialog keeps its size from tab to tab. -->
{#snippet panel(name: SettingsTab, content: Snippet)}
  <div class="panel" role="tabpanel" id="settings-{name}" aria-labelledby="settings-tab-{name}" inert={tab !== name}>
    {@render content()}
  </div>
{/snippet}

{#snippet choice<K extends "language" | "shell" | "reviewLayout" | "docTree" | "laneShows">(key: K, title: string, options: [Preferences[K], string][], note?: string)}
  <fieldset>
    <legend>{title}</legend>
    <div class="options">
      {#each options as [value, text] (value)}
        <label>
          <input type="radio" name={key} checked={preferences[key] === value} onchange={() => onChange({ [key]: value })} />
          {text}
        </label>
      {/each}
      {#if note}<p class="note">{note}</p>{/if}
    </div>
  </fieldset>
{/snippet}

{#snippet appearance()}
  {@render choice("language", t("settings.language"), [
    ["system", t("settings.language.system")],
    ["en", t("settings.language.en")],
    ["es", t("settings.language.es")],
  ])}
  {#if system() === "windows"}
    {@render choice(
      "shell",
      t("settings.shell"),
      [
        ["git-bash", "Git Bash"],
        ["powershell", "PowerShell"],
      ],
      t("settings.shell.newTerminals"),
    )}
    {#if gitBashMissing}
      <div class="missing">
        <p class="note">{t("settings.shell.noGitBash")}</p>
        <button type="button" onclick={onInstallGitBash}>{t("settings.shell.installGitBash")}</button>
      </div>
    {/if}
  {/if}
  {#if hasReview()}
    {@render choice("reviewLayout", t("settings.reviewLayout"), [
      ["side-by-side", t("settings.reviewLayout.sideBySide")],
      ["one-at-a-time", t("settings.reviewLayout.oneAtATime")],
    ])}
    {@render choice("docTree", t("settings.docTree"), [
      ["popover", t("settings.docTree.popover")],
      ["beside", t("settings.docTree.beside")],
      ["sidebar", t("settings.docTree.sidebar")],
    ])}
  {/if}
  {@render choice("laneShows", t("settings.laneShows"), [
    ["icons", t("settings.laneShows.icons")],
    ["line", t("settings.laneShows.line")],
  ])}
  <label class="opacity">
    <span class="name">{t("settings.windowOpacity")}</span>
    <input
      type="range"
      min="30"
      max="100"
      step="5"
      value={preferences.windowOpacity}
      oninput={(e) => onChange({ windowOpacity: Number(e.currentTarget.value) })}
    />
    <span class="percent">{preferences.windowOpacity}%</span>
  </label>
{/snippet}

{#snippet quitting()}
  <label>
    <input type="checkbox" checked={preferences.confirmQuit} onchange={(e) => onChange({ confirmQuit: e.currentTarget.checked })} />
    {t("settings.confirmQuit")}
  </label>
  <label>
    <input type="checkbox" checked={preferences.stopAgents} onchange={(e) => onChange({ stopAgents: e.currentTarget.checked })} />
    {t("settings.stopAgents")}
  </label>
{/snippet}

{#snippet updates()}
  <label>
    <input type="checkbox" checked={preferences.checkUpdates} onchange={(e) => onChange({ checkUpdates: e.currentTarget.checked })} />
    {t("settings.checkUpdates")}
  </label>
  <label>
    <input type="checkbox" checked={preferences.prereleases} onchange={(e) => onChange({ prereleases: e.currentTarget.checked })} />
    {t("settings.prereleases")}
  </label>
  <div class="check">
    <button type="button" disabled={asked === "checking"} onclick={check}>{t("settings.checkNow")}</button>
    <!-- Always there: a screen reader only tells what changes in it. -->
    <span role="status">
      {#if status.say === "available"}
        {t("update.title", { version: status.version })}
      {:else if status.say === "upToDate"}
        {t("settings.upToDate")}
      {:else if status.say === "failed"}
        {t("settings.checkFailed", { reason: status.reason })}
      {/if}
    </span>
    {#if pending !== null}
      <button type="button" onclick={onSee}>{t("settings.seeUpdate")}</button>
    {/if}
  </div>
  {#if installs}
    <div class="request">
      <label for="save-request">{t("settings.saveRequest")}</label>
      <textarea
        id="save-request"
        rows="3"
        maxlength="1024"
        value={preferences.saveRequest ?? t("update.saveRequest")}
        oninput={(e) => onChange({ saveRequest: e.currentTarget.value })}
      ></textarea>
      <button type="button" onclick={() => onChange({ saveRequest: null })}>{t("settings.restoreDefault")}</button>
    </div>
  {/if}
{/snippet}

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
    <div class="tabs" role="tablist" aria-labelledby="settings-title">
      {#each TABS as name (name)}
        <button
          type="button"
          role="tab"
          id="settings-tab-{name}"
          aria-selected={tab === name}
          aria-controls="settings-{name}"
          tabindex={tab === name ? 0 : -1}
          onclick={() => (tab = name)}
          onkeydown={moveTab}
        >
          {t(`settings.tab.${name}`)}
        </button>
      {/each}
    </div>
    <div class="panels">
      {@render panel("appearance", appearance)}
      {@render panel("quitting", quitting)}
      {@render panel("updates", updates)}
    </div>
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
    /* Their unchosen state is drawn light otherwise. */
    color-scheme: dark;
    accent-color: var(--k-accent);
    display: flex;
    flex-direction: column;
    box-sizing: border-box;
    width: min(540px, 90vw);
    max-height: 90vh;
    padding: 18px 22px;
    border: 1px solid var(--k-border);
    border-radius: 8px;
    background: var(--k-surface);
    color: var(--k-text);
    font: 13px system-ui, sans-serif;
    outline: none;
  }
  h2 {
    margin: 0 0 10px;
    font-size: 15px;
  }
  .tabs {
    display: flex;
    flex: none;
    gap: 4px;
    margin-bottom: 16px;
    border-bottom: 1px solid var(--k-border);
  }
  .tabs button {
    margin-bottom: -1px;
    padding: 6px 12px 8px;
    border: 0;
    border-bottom: 2px solid transparent;
    border-radius: 0;
    background: transparent;
    color: var(--k-muted);
    font: inherit;
    cursor: pointer;
  }
  .tabs button[aria-selected="true"] {
    border-bottom-color: var(--k-accent);
    color: var(--k-text);
  }
  .panels {
    display: grid;
    min-height: 0;
    overflow-y: auto;
  }
  .panel {
    grid-area: 1 / 1;
    min-width: 0;
  }
  .panel[inert] {
    visibility: hidden;
  }
  /* The names in one column and the choices in another, at the same place in every group. */
  fieldset {
    margin: 0 0 14px;
    padding: 0;
    border: 0;
  }
  legend {
    float: left;
    width: 164px;
    padding: 0;
    color: var(--k-muted);
  }
  .options {
    margin-left: 180px;
  }
  label {
    display: flex;
    align-items: baseline;
    gap: 8px;
    margin: 0 0 8px;
  }
  .options label {
    margin-bottom: 6px;
  }
  /* Under the choice of shell, in its column. */
  .missing {
    margin: -6px 0 14px 180px;
  }
  .missing button {
    margin-top: 6px;
  }
  .note {
    margin: 0;
    color: var(--k-muted);
  }
  label input:not([type="range"]) {
    flex: none;
    margin: 0;
    transform: translateY(1px);
  }
  .opacity {
    align-items: center;
    gap: 0;
  }
  .opacity .name {
    width: 180px;
    color: var(--k-muted);
  }
  .opacity input {
    flex: 1;
    min-width: 0;
  }
  .percent {
    width: 44px;
    text-align: right;
    font-variant-numeric: tabular-nums;
  }
  .check {
    margin: 12px 0 20px;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }
  .check button {
    flex: none;
  }
  .check span {
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .request textarea {
    display: block;
    box-sizing: border-box;
    width: 100%;
    margin-bottom: 6px;
    padding: 6px 8px;
    border: 1px solid var(--k-border);
    border-radius: 4px;
    background: var(--k-canvas);
    color: inherit;
    font: inherit;
    resize: vertical;
  }
  .buttons {
    flex: none;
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

<script lang="ts">
  import { onDestroy } from "svelte";
  import { folderLabel } from "./folderLabel";
  import { t } from "../../i18n/language.svelte";
  import { createSuggest, type SuggestView } from "./suggest";

  let {
    value = $bindable(""),
    fetch,
    label,
    home = "",
  }: { value?: string; fetch: (input: string) => Promise<string[]>; label: string; home?: string } = $props();

  let input: HTMLInputElement;
  /** Keeps the end of a long path in sight: that is the part that tells folders apart. */
  const showEnd = () => requestAnimationFrame(() => (input.scrollLeft = input.scrollWidth));

  const listId = `folder-suggestions-${Math.random().toString(36).slice(2)}`;
  let view = $state<SuggestView>({ items: [], active: -1, open: false });
  const suggest = createSuggest({
    fetch: (input) => fetch(input),
    setTimer: (fn, ms) => setTimeout(fn, ms),
    clearTimer: (handle) => clearTimeout(handle as ReturnType<typeof setTimeout>),
    onChange: (next) => (view = next),
  });
  onDestroy(() => suggest.blur());

  const optionId = (index: number) => `${listId}-${index}`;

  /** Cmd+L: focus the field with its text selected, so typing replaces it and Enter opens it as is. */
  export function focusField() {
    input.focus();
    input.select();
  }

  // Arrow keys move the highlight past the visible rows; keep it in sight without jumping the list.
  $effect(() => {
    if (!view.open || view.active < 0) return;
    document.getElementById(optionId(view.active))?.scrollIntoView({ block: "nearest" });
  });

  function onkeydown(event: KeyboardEvent) {
    const outcome = suggest.key(event.key, value);
    if (outcome.kind === "accept") {
      value = outcome.text;
      showEnd();
    }
    if (outcome.kind === "accept" || outcome.kind === "handled") event.preventDefault();
  }
</script>

<div class="field">
  <input
    bind:value
    bind:this={input}
    title={value}
    aria-label={label}
    spellcheck="false"
    autocomplete="off"
    role="combobox"
    aria-autocomplete="list"
    aria-controls={listId}
    aria-expanded={view.open}
    aria-activedescendant={view.open && view.active >= 0 ? optionId(view.active) : undefined}
    onfocus={() => suggest.focus()}
    onblur={() => {
      suggest.blur();
      showEnd();
    }}
    oninput={() => suggest.input(value)}
    {onkeydown}
  />
  <ul id={listId} role="listbox" aria-label={t("workspace.folder.suggestions")} hidden={!view.open}>
    {#each view.items as item, index (item)}
      {@const label = folderLabel(item, home)}
      <li
        id={optionId(index)}
        role="option"
        aria-selected={index === view.active}
        onmousedown={(event) => {
          event.preventDefault();
          value = suggest.pick(index).text;
          showEnd();
        }}
        title={item}
      >
        <span class="name">{label.name}</span>
        <span class="parent"><bdi>{label.parent}</bdi></span>
      </li>
    {/each}
  </ul>
</div>

<style>
  .field {
    position: relative;
    display: flex;
    flex-direction: column;
  }
  ul {
    position: absolute;
    top: 100%;
    left: 0;
    right: 0;
    z-index: 5;
    max-height: 240px;
    margin: 2px 0 0;
    padding: 4px 0;
    overflow-y: auto;
    list-style: none;
    border: 1px solid var(--k-border);
    border-radius: 6px;
    background: var(--k-raised);
    box-shadow: 0 6px 20px var(--k-shadow);
  }
  ul[hidden] {
    display: none;
  }
  li {
    display: flex;
    flex-direction: column;
    gap: 1px;
    padding: 5px 10px;
    color: var(--k-text);
    font: 12px ui-monospace, SFMono-Regular, Menlo, monospace;
    cursor: pointer;
  }
  li span {
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }
  .name {
    font-weight: 600;
  }
  /* rtl puts the ellipsis on the left, so the parent's tail (nearest the folder) stays visible. */
  .parent {
    direction: rtl;
    text-align: left;
    font-size: 11px;
    color: var(--k-muted);
  }
  li:hover,
  li[aria-selected="true"] {
    background: var(--k-selection);
  }
</style>

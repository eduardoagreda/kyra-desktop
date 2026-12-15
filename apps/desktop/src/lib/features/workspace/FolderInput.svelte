<script lang="ts">
  import { onDestroy } from "svelte";
  import { createSuggest, type SuggestView } from "./suggest";

  let {
    value = $bindable(""),
    fetch,
    label,
  }: { value?: string; fetch: (input: string) => Promise<string[]>; label: string } = $props();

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

  function onkeydown(event: KeyboardEvent) {
    const outcome = suggest.key(event.key);
    if (outcome.kind === "accept") value = outcome.text;
    if (outcome.kind === "accept" || outcome.kind === "handled") event.preventDefault();
  }
</script>

<div class="field">
  <input
    bind:value
    aria-label={label}
    spellcheck="false"
    autocomplete="off"
    role="combobox"
    aria-autocomplete="list"
    aria-controls={listId}
    aria-expanded={view.open}
    aria-activedescendant={view.open && view.active >= 0 ? optionId(view.active) : undefined}
    onfocus={() => suggest.focus()}
    onblur={() => suggest.blur()}
    oninput={() => suggest.input(value)}
    {onkeydown}
  />
  <ul id={listId} role="listbox" aria-label="Folder suggestions" hidden={!view.open}>
    {#each view.items as item, index (item)}
      <li
        id={optionId(index)}
        role="option"
        aria-selected={index === view.active}
        onmousedown={(event) => {
          event.preventDefault();
          value = suggest.pick(index).text;
        }}
      >
        {item}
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
    padding: 4px 10px;
    color: var(--k-text);
    font: 12px ui-monospace, SFMono-Regular, Menlo, monospace;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    cursor: pointer;
  }
  li:hover,
  li[aria-selected="true"] {
    background: var(--k-selection);
  }
</style>

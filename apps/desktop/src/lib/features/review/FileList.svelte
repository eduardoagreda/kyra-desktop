<script lang="ts">
  import type { ChangedFile } from "../../platform/review";
  import { groups, nameParts } from "./files";

  let {
    files,
    openPath,
    unseen,
    onOpen,
  }: {
    files: ChangedFile[];
    /** The file in the code pane; highlighted. */
    openPath: string | null;
    /** Paths that changed since they were last opened. */
    unseen: Set<string>;
    onOpen: (path: string) => void;
  } = $props();

  const KINDS = { added: "new", deleted: "deleted", renamed: "renamed", modified: null };

  let list: HTMLElement;
  // Only when another file opens: while the list is being looked at, nothing moves it.
  $effect(() => {
    if (openPath !== null) list.querySelector('[aria-current="true"]')?.scrollIntoView({ block: "nearest" });
  });
</script>

<nav class="files" aria-label="Changed files" bind:this={list}>
  {#each groups(files) as group (group.title)}
    <h3>{group.title}</h3>
    <ul>
      {#each group.files as file (file.path)}
        {@const { folder, name } = nameParts(file.path)}
        <li>
          <!-- A click leaves the focus in the terminal. -->
          <button
            data-path={file.path}
            aria-current={file.path === openPath ? "true" : undefined}
            title={file.oldPath === null ? file.path : `${file.oldPath} → ${file.path}`}
            onmousedown={(event) => event.preventDefault()}
            onclick={() => onOpen(file.path)}
          >
            <span class="mark">
              {#if unseen.has(file.path)}<span class="dot" role="img" aria-label="Changed since you opened it"></span>{/if}
            </span>
            <span class="path"><span class="folder">{folder}</span><span class="name">{name}</span></span>
            {#if KINDS[file.kind]}<span class="kind">{KINDS[file.kind]}</span>{/if}
            {#if file.added}<span class="count added">+{file.added}</span>{/if}
            {#if file.removed}<span class="count removed">−{file.removed}</span>{/if}
          </button>
        </li>
      {/each}
    </ul>
  {:else}
    <p class="empty">No changes</p>
  {/each}
</nav>

<style>
  .files {
    min-height: 0;
    overflow-y: auto;
    padding-bottom: 4px;
    font: 12px ui-monospace, monospace;
  }
  h3 {
    margin: 0;
    padding: 6px 10px 3px;
    color: var(--k-muted);
    font: 600 11px system-ui, sans-serif;
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  button {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    height: 22px;
    padding: 0 10px 0 0;
    border: 0;
    background: transparent;
    color: inherit;
    font: inherit;
    text-align: left;
    cursor: pointer;
  }
  button:hover {
    background: var(--k-raised);
  }
  button[aria-current] {
    background: var(--k-selection);
  }
  button:focus-visible {
    outline: 2px solid var(--k-accent-soft);
    outline-offset: -2px;
  }
  .mark {
    display: flex;
    flex: none;
    justify-content: end;
    width: 14px;
    margin-right: -4px;
  }
  .dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--k-accent-soft);
  }
  .path {
    display: flex;
    flex: 1;
    min-width: 0;
    unicode-bidi: isolate;
    white-space: pre;
  }
  /* The folder gives way first: the name is what tells files apart. */
  .folder,
  .name {
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .folder {
    flex: 0 1 auto;
    color: var(--k-muted);
  }
  .name {
    flex: 0 0 auto;
    max-width: 100%;
  }
  button[aria-current] .folder,
  button[aria-current] .kind {
    color: var(--k-text);
  }
  .kind {
    flex: none;
    color: var(--k-muted);
    font: 11px system-ui, sans-serif;
  }
  .count {
    flex: none;
    font-variant-numeric: tabular-nums;
  }
  .added {
    color: var(--k-added-text);
  }
  .removed {
    color: var(--k-removed-text);
  }
  .empty {
    margin: 0;
    padding: 10px;
    color: var(--k-muted);
    font: 13px system-ui, sans-serif;
  }
</style>

<script lang="ts">
  import type { ChangedFile } from "../../platform/review";
  import { tick, untrack } from "svelte";
  import { drawnFiles, groups, LIST_ROW_PX, nameParts, scrollToShow } from "./files";
  import { isHeld } from "./focus";
  import { t } from "../../i18n/language.svelte";

  let {
    files,
    unusual,
    openPath,
    unseen,
    onOpen,
  }: {
    files: ChangedFile[];
    /** The base is not the usual one: the committed files are not only the branch's. */
    unusual: boolean;
    /** The file in the code pane; highlighted. */
    openPath: string | null;
    /** Paths that changed since they were last opened. */
    unseen: Set<string>;
    onOpen: (path: string) => void;
  } = $props();

  const kindText = (kind: ChangedFile["kind"]) =>
    kind === "added" ? t("review.kind.new") : kind === "deleted" ? t("review.kind.deleted") : kind === "renamed" ? t("review.kind.renamed") : null;

  let list: HTMLElement;
  let top = $state(0);
  let height = $state(0);
  let focusedPath = $state<string | null>(null);

  /** The groups, and how far below the top of the list the first file of each one is. */
  const placed = $derived.by(() => {
    const all = groups(files, unusual);
    const focused = all.flatMap((group) => group.files).findIndex((file) => file.path === focusedPath);
    let end = 0;
    let before = 0;
    return all.map((group) => {
      const start = end + LIST_ROW_PX;
      end = start + group.files.length * LIST_ROW_PX;
      const first = before;
      before += group.files.length;
      return { ...group, start, focused: focused < 0 ? null : focused - first };
    });
  });

  function show(path: string) {
    for (const { start, files } of placed) {
      const row = files.findIndex((file) => file.path === path);
      if (row >= 0) list.scrollTop = scrollToShow(start + row * LIST_ROW_PX, list.scrollTop, list.clientHeight);
    }
    top = list.scrollTop;
  }
  // Only when another file opens: while the list is being looked at, nothing moves it.
  $effect(() => {
    if (openPath !== null) untrack(() => show(openPath));
  });

  function followFocus(event: FocusEvent) {
    // On its way out the focus is nowhere, and the file it goes to must not be removed meanwhile. When the whole
    // window loses it, it goes to nobody and the file still has it.
    const to = event.type === "focusin" ? event.target : (event.relatedTarget ?? document.activeElement);
    focusedPath = to instanceof HTMLElement && list?.contains(to) ? (to.dataset.path ?? null) : null;
  }
  /** Gives the focus to a file, which may not be drawn yet, unless something takes it first. */
  export async function focus(path: string) {
    show(path);
    await tick();
    if (isHeld(document)) return;
    const buttons = Array.from(list?.querySelectorAll<HTMLElement>("[data-path]") ?? []);
    buttons.find((button) => button.dataset.path === path)?.focus({ preventScroll: true });
  }
</script>

<nav
  class="files"
  aria-label={t("review.changedFiles")}
  style:--row="{LIST_ROW_PX}px"
  bind:this={list}
  bind:clientHeight={height}
  onscroll={() => (top = list?.scrollTop ?? 0)}
  onfocusin={followFocus}
  onfocusout={followFocus}
>
  {#each placed as group (group.title)}
    <h3>{group.title} · {group.files.length}</h3>
    <ul style:height="{group.files.length * LIST_ROW_PX}px">
      {#each drawnFiles(group.files.length, top - group.start, height, group.focused) as row (group.files[row].path)}
        {@const file = group.files[row]}
        {@const { folder, name } = nameParts(file.path)}
        {@const kind = kindText(file.kind)}
        <li style:top="{row * LIST_ROW_PX}px" aria-setsize={group.files.length} aria-posinset={row + 1}>
          <!-- A click leaves the focus in the terminal. -->
          <button
            data-path={file.path}
            aria-current={file.path === openPath ? "true" : undefined}
            title={file.oldPath === null ? file.path : `${file.oldPath} → ${file.path}`}
            onmousedown={(event) => event.preventDefault()}
            onclick={() => onOpen(file.path)}
          >
            <span class="mark">
              {#if unseen.has(file.path)}<span class="dot" role="img" aria-label={t("review.changedSince")}></span>{/if}
            </span>
            <span class="path"><span class="folder">{folder}</span><span class="name">{name}</span></span>
            {#if kind}<span class="kind">{kind}</span>{/if}
            {#if file.added}<span class="count added">+{file.added}</span>{/if}
            {#if file.removed}<span class="count removed">−{file.removed}</span>{/if}
          </button>
        </li>
      {/each}
    </ul>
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
    box-sizing: border-box;
    height: var(--row);
    margin: 0;
    padding: 6px 10px 3px;
    color: var(--k-muted);
    font: 600 11px system-ui, sans-serif;
  }
  ul {
    position: relative;
    list-style: none;
    margin: 0;
    padding: 0;
  }
  li {
    position: absolute;
    width: 100%;
  }
  button {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    height: var(--row);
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
</style>

<!-- The documents of a lane as a tree of their folders. The folders of the open document are open; the rest are opened
     by the author. Where it is shown is the author's choice: over the document, beside it, or in the left column. -->
<script lang="ts">
  import { t } from "../../i18n/language.svelte";
  import type { DocEntry } from "../../platform/review";
  import { buildTree, foldersOf, type DocNode } from "./doctree";

  let {
    docs,
    openPath,
    unseen,
    evidence = null,
    showsEvidence = false,
    onPick,
    onEvidence = () => {},
  }: {
    docs: DocEntry[];
    openPath: string | null;
    unseen: Set<string>;
    /** What the evidence of the SOL is called, when there is any. */
    evidence?: string | null;
    showsEvidence?: boolean;
    onPick: (path: string) => void;
    onEvidence?: () => void;
  } = $props();

  const paths = $derived(docs.map((entry) => entry.path).join("\0"));
  const tree = $derived(buildTree(paths === "" ? [] : paths.split("\0")));
  const ofLane = $derived(new Set(docs.filter((entry) => entry.matches).map((entry) => entry.path)));
  let opened = $state(new Set<string>());
  $effect(() => {
    // The open document is always in sight; what the author opened stays open.
    if (openPath === null) return;
    const wanted = foldersOf(tree, openPath).filter((key) => !opened.has(key));
    if (wanted.length > 0) opened = new Set([...opened, ...wanted]);
  });
  const toggle = (key: string) => {
    const next = new Set(opened);
    if (!next.delete(key)) next.add(key);
    opened = next;
  };
</script>

{#snippet level(nodes: DocNode[], depth: number)}
  {#each nodes as node (node.kind === "doc" ? node.path : `${node.key}/`)}
    {#if node.kind === "folder"}
      <li>
        <button type="button" class="folder" style:--depth={depth} aria-expanded={opened.has(node.key)} onclick={() => toggle(node.key)}>
          <span class="arrow" aria-hidden="true">{opened.has(node.key) ? "▾" : "▸"}</span>
          <span class="name">{node.name}</span><span class="count">{node.count}</span>
        </button>
        {#if opened.has(node.key)}<ul>{@render level(node.children, depth + 1)}</ul>{/if}
      </li>
    {:else}
      <li>
        <button
          type="button"
          class="doc"
          class:open={!showsEvidence && node.path === openPath}
          style:--depth={depth}
          aria-current={!showsEvidence && node.path === openPath ? "true" : undefined}
          title={node.path}
          data-path={node.path}
          onclick={() => onPick(node.path)}
        >
          {#if unseen.has(node.path)}<span class="dot" aria-label={t("docs.changed")}>●</span>{/if}
          <span class="name">{node.name}</span>
          {#if ofLane.has(node.path)}<span class="tag">SOL</span>{/if}
        </button>
      </li>
    {/if}
  {/each}
{/snippet}

<ul class="tree" aria-label={t("docs.region")}>
  {#if evidence}
    <li>
      <button type="button" class="doc proof" class:open={showsEvidence} aria-current={showsEvidence ? "true" : undefined} style:--depth={0} onclick={onEvidence}>
        <span class="name">{evidence}</span>
      </button>
    </li>
  {/if}
  {@render level(tree, 0)}
</ul>

<style>
  ul {
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .tree {
    padding: 4px 0;
    font-size: 12.5px;
  }
  button {
    display: flex;
    align-items: center;
    gap: 4px;
    width: 100%;
    padding: 3px 10px 3px calc(10px + var(--depth) * 14px);
    border: 0;
    background: none;
    color: inherit;
    font: inherit;
    text-align: left;
    cursor: pointer;
  }
  button:hover {
    background: var(--k-raised);
  }
  button:focus-visible {
    outline: 1px solid var(--k-accent);
    outline-offset: -1px;
  }
  .folder {
    font-weight: 600;
  }
  .arrow {
    flex: none;
    width: 1em;
    color: var(--k-muted);
  }
  .doc {
    padding-left: calc(10px + var(--depth) * 14px + 1em + 4px);
  }
  .doc.proof {
    padding-left: 10px;
  }
  .name {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .count {
    flex: none;
    margin-left: 4px;
    color: var(--k-muted);
    font-weight: 400;
  }
  .doc.open {
    background: var(--k-selection);
  }
  .dot {
    flex: none;
    color: var(--k-accent-soft);
    font-size: 9px;
  }
  .tag {
    flex: none;
    margin-left: 4px;
    padding: 0 3px;
    border: 1px solid var(--k-accent-soft);
    border-radius: 3px;
    color: var(--k-accent-soft);
    font-size: 10.5px;
  }
</style>

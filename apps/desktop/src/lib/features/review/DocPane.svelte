<!-- The documents of one lane: which one is open, where it comes from, and the document itself. They are picked in a tree
     of their folders, over the document, beside it, or in the left column; the evidence of the SOL is its first entry. -->
<script lang="ts">
  import { say } from "./files";
  import { untrack } from "svelte";
  import { t } from "../../i18n/language.svelte";
  import type { DocTree as TreePlace } from "../../platform/protocol";
  import type { DocSource, Evidence } from "../../platform/review";
  import DocText from "./DocText.svelte";
  import DocTree from "./DocTree.svelte";
  import EvidencePane from "./EvidencePane.svelte";
  import { label, onlyPlace, placeIn, type EvidenceBackend } from "./evidence";
  import { hasLoose, isOfLane } from "./files";
  import type { LaneReview, LooseHandlers, DocPlace, OpenDoc } from "./review";

  let {
    review,
    onOpen,
    onScrolled,
    onWeb,
    loadImage,
    evidence: backend = null,
    tree = "popover",
    picked = 0,
    byPath = null,
  }: {
    review: LaneReview;
    /** A document was picked in the list or by a link. */
    onOpen: (path: string) => void;
    onScrolled: (path: string, scrollTop: number, place: DocPlace | null) => void;
    /** An http or https address was clicked. */
    onWeb: (url: string) => void;
    loadImage: (source: DocSource, docPath: string, href: string) => Promise<string | null>;
    evidence?: EvidenceBackend | null;
    /** Where the tree of the documents is; in the left column it is not drawn here. */
    tree?: TreePlace;
    /** Counts the documents picked in the left column: each one takes the place of the evidence. */
    picked?: number;
    /** For the document opened by its path. */
    byPath?: LooseHandlers | null;
  } = $props();

  // Each part on its own: a scroll changes only the place of the document, and must not reach the list.
  const docs = $derived(review.docs);
  const doc = $derived(review.doc);
  /** A document asked for by its path is in the place of the one of the list. */
  const isByPath = $derived(hasLoose(review));
  const looseDoc = $derived(review.loose?.doc ?? null);
  /** As a document of the list, which is what draws it. */
  const loose = $derived<OpenDoc | null>(
    review.loose && {
      entry: {
        path: review.loose.doc.path, oldPath: null, source: "worktree", matches: false, changed: false, recentMs: null,
        notInMain: false, stamp: review.loose.doc.stamp,
      },
      view: review.loose.doc,
      scrollTop: review.loose.scrollTop,
      place: review.loose.place,
      chosen: true,
    },
  );
  const openPath = $derived(isByPath ? null : (doc?.entry.path ?? null));
  const unseenPaths = $derived(review.unseenDocs.join("\0"));
  const unseen = $derived(new Set(unseenPaths.split("\0")));
  const paths = $derived(docs.map((entry) => entry.path));
  const matching = $derived(docs.some(isOfLane));
  /** What the lane would have shown only because it is the latest, not because it belongs to it. */
  const guess = $derived(!isByPath && doc !== null && !matching && doc.entry.path === docs[0]?.path);
  const sourceName = (source: DocSource) => t(source === "worktree" ? "docs.source.worktree" : "docs.source.main");

  /** No document has this path. */
  const EVIDENCE = "\0evidence";
  /** The checkout the document is read from, when the code on screen is another one: the path of a SOL. */
  const from = $derived(
    review.docRoot && review.root && review.docRoot !== review.root ? (review.docRoot.split("/").filter(Boolean).at(-1) ?? null) : null,
  );
  let found = $state.raw<{ root: string; evidence: Evidence } | null>(null);
  let isEvidenceOpen = $state(false);
  const root = $derived(review.root);
  const evidence = $derived(found?.root === root && found.evidence.runs.length > 0 ? found.evidence : null);
  const showsEvidence = $derived(isEvidenceOpen && evidence !== null);

  /** It is outside what is watched, so it is looked for again whenever the author is about to pick from the list. */
  async function look() {
    const asked = root;
    if (asked === null || !backend) return;
    try {
      const evidence = await backend.list(asked);
      if (asked === root) found = { root: asked, evidence };
    } catch (error) {
      console.error("review_evidence failed", error);
    }
  }
  $effect(() => {
    isEvidenceOpen = root !== null && placeIn(root).open && !untrack(() => isByPath);
    void untrack(look);
  });
  let lastPicked = untrack(() => picked);
  $effect(() => {
    if (picked === lastPicked) return;
    lastPicked = picked;
    untrack(() => {
      isEvidenceOpen = false;
      if (root !== null) placeIn(root).open = false;
    });
  });

  let isTreeOpen = $state(false);
  let header = $state<HTMLElement>();
  let popover = $state<HTMLElement>();
  function toggleTree() {
    isTreeOpen = !isTreeOpen;
    if (isTreeOpen) void look();
  }
  /** A click anywhere else closes it, as a menu does. */
  function outside(event: PointerEvent) {
    const target = event.target as Node | null;
    if (isTreeOpen && target && !header?.contains(target) && !popover?.contains(target)) isTreeOpen = false;
  }
  function treeKey(event: KeyboardEvent) {
    if (event.key !== "Escape") return;
    event.preventDefault();
    isTreeOpen = false;
    header?.querySelector<HTMLElement>("button.current")?.focus();
  }
  const title = $derived(showsEvidence && evidence ? label(evidence) : (looseDoc?.name ?? openPath ?? t("docs.choose")));
  const hint = $derived(showsEvidence ? title : (looseDoc?.path ?? title));

  function pick(value: string) {
    isTreeOpen = false;
    isEvidenceOpen = value === EVIDENCE;
    if (root !== null) placeIn(root).open = isEvidenceOpen;
    if (isEvidenceOpen) void look();
    else onOpen(value);
  }
  function closeEvidence() {
    if (!isByPath) return pick(openPath ?? "");
    isEvidenceOpen = false;
    if (root !== null) placeIn(root).open = false;
  }
</script>

<svelte:window onpointerdown={outside} />

{#snippet treeOf()}
  <DocTree
    {docs}
    {openPath}
    {unseen}
    evidence={evidence && label(evidence)}
    {showsEvidence}
    onPick={pick}
    onEvidence={() => pick(EVIDENCE)}
  />
{/snippet}

<div class="documents" class:beside={tree === "beside" && (docs.length > 0 || evidence)} role="region" aria-label={t("docs.region")}>
  {#if docs.length > 0 || evidence || looseDoc}
    <header bind:this={header}>
      {#if tree === "popover" && (docs.length > 0 || evidence)}
        <button type="button" class="current" aria-expanded={isTreeOpen} title={hint} onfocus={() => void look()} onclick={toggleTree}>
          <span>{title}</span><span class="caret" aria-hidden="true">{isTreeOpen ? "▴" : "▾"}</span>
        </button>
      {:else}
        <span class="current" title={hint}>{title}</span>
        {#if tree === "sidebar" && evidence}
          <button type="button" class="quiet" onclick={() => (showsEvidence ? closeEvidence() : pick(EVIDENCE))}>
            {showsEvidence ? t("docs.backToDocument") : label(evidence)}
          </button>
        {/if}
      {/if}
      {#if showsEvidence && evidence}
        {#if onlyPlace(evidence)}<span class="mark">{onlyPlace(evidence)}</span>{/if}
      {:else if looseDoc}
        {#if looseDoc.repo !== null && looseDoc.repo !== byPath?.repo}
          <span class="mark from" title={looseDoc.root}>{t("docs.from", { name: looseDoc.repo })}</span>
        {/if}
      {:else if doc && !isByPath}
        {#if from}<span class="mark from" title={review.docRoot}>{t("docs.from", { name: from })}</span>{/if}
        <span class="mark">{sourceName(doc.entry.source)}</span>
        {#if doc.entry.notInMain}<span class="mark warn">{t("docs.notInMain")}</span>{/if}
      {/if}
    </header>
    {#if tree === "popover" && isTreeOpen}
      <!-- svelte-ignore a11y_no_static_element_interactions -->
      <div class="popover" bind:this={popover} onkeydown={treeKey}>{@render treeOf()}</div>
    {/if}
    {#if guess && !showsEvidence}<p class="guess" role="note">{t("docs.guess")}</p>{/if}
  {/if}
  {#if tree === "beside" && (docs.length > 0 || evidence)}<nav class="side" aria-label={t("docs.regionOfRepo")}>{@render treeOf()}</nav>{/if}
  {#if review.docsProblem && !isByPath}<p class="problem" role="alert">{say(review.docsProblem)}</p>{/if}
  {#if showsEvidence && evidence && root !== null && backend}
    {@const at = root}
    {@const ask = backend}
    {#key at}
      <EvidencePane
        {evidence}
        place={placeIn(at)}
        loadImage={(path) => ask.image(at, path)}
        onPlay={(path) => ask.play(at, path)}
      />
    {/key}
  {:else if loose}
    {@const path = loose.entry.path}
    {#key path}
      <DocText
        doc={loose}
        paths={null}
        onScrolled={(top, place) => byPath?.onScrolled(path, top, place)}
        onOpen={(target) => byPath?.onLink(target)}
        {onWeb}
        loadImage={async (_source, _path, href) => byPath?.loadImage(path, href) ?? null}
      />
    {/key}
  {:else if review.looseProblem}
    <p class="problem" role="alert">{say(review.looseProblem)}</p>
  {:else if doc}
    {#key openPath}
      <DocText
        {doc}
        {paths}
        onScrolled={(top, place) => openPath !== null && onScrolled(openPath, top, place)}
        {onOpen}
        {onWeb}
        {loadImage}
      />
    {/key}
  {:else if !review.docsAnswered && docs.length === 0}
    <p class="empty" role="status">{t("docs.looking")}</p>
  {:else if docs.length === 0}
    {#if !review.docsProblem}<p class="empty">{t("docs.none")}</p>{/if}
  {:else if !review.docsProblem && !review.problem}
    <p class="empty" role="status">{t("docs.loading")}</p>
  {/if}
</div>

<style>
  .documents {
    position: relative;
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
    border-left: 1px solid var(--k-border);
  }
  .documents > :global(.doc),
  .documents > :global(.evidence) {
    flex: 1;
  }
  /* Beside: the tree has a column of its own, under the header, and the rest stays as it was. */
  .documents.beside {
    display: grid;
    grid-template-columns: minmax(150px, 220px) minmax(0, 1fr);
    grid-template-rows: auto auto minmax(0, 1fr);
    align-content: start;
  }
  .documents.beside > :global(*) {
    grid-column: 2;
  }
  .documents.beside > header {
    grid-column: 1 / 3;
  }
  .documents.beside > .side {
    grid-column: 1;
    grid-row: 2 / 4;
    min-height: 0;
    overflow: auto;
    border-right: 1px solid var(--k-border);
    background: var(--k-surface);
  }
  .popover {
    /* Solid at any window opacity: the tree is read over the terminal behind it. */
    --k-canvas: var(--k-solid-canvas);
    --k-surface: var(--k-solid-surface);
    --k-raised: var(--k-solid-raised);
    position: absolute;
    top: 30px;
    right: 10px;
    left: 10px;
    z-index: 5;
    max-height: 70%;
    overflow: auto;
    border: 1px solid var(--k-accent);
    border-radius: 8px;
    background: var(--k-raised);
    box-shadow: 0 12px 30px var(--k-shadow);
  }
  .current {
    flex: 0 1 auto;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  button.current {
    display: flex;
    gap: 6px;
    max-width: 100%;
    padding: 2px 6px;
    border: 1px solid var(--k-border);
    border-radius: 4px;
    background: var(--k-raised);
    color: inherit;
    font: inherit;
    cursor: pointer;
  }
  button.current span:first-child {
    overflow: hidden;
    text-overflow: ellipsis;
  }
  button.current[aria-expanded="true"],
  button.current:focus-visible {
    outline: none;
    border-color: var(--k-accent);
  }
  .caret {
    flex: none;
    color: var(--k-muted);
  }
  .quiet {
    flex: none;
    padding: 1px 8px;
    border: 1px solid var(--k-border);
    border-radius: 4px;
    background: var(--k-raised);
    color: inherit;
    font: inherit;
    font-size: 12px;
    cursor: pointer;
  }
  header {
    display: flex;
    flex: none;
    align-items: center;
    gap: 8px;
    height: 30px;
    padding: 0 10px;
    border-bottom: 1px solid var(--k-border);
  }
  .mark {
    flex: none;
    padding: 0 6px;
    border: 1px solid var(--k-border);
    border-radius: 4px;
    color: var(--k-muted);
    font-size: 12px;
  }
  .mark.warn {
    border-color: var(--k-accent);
    color: var(--k-accent-soft);
  }
  .guess,
  .problem,
  .empty {
    flex: none;
    margin: 0;
    padding: 6px 10px;
  }
  .guess,
  .empty {
    color: var(--k-muted);
  }
  .problem {
    background: var(--k-removed-line);
  }
</style>

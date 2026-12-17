<!-- The documents of one lane: which one is open, where it comes from, and the document itself. The evidence of its SOL
     is in the same list. -->
<script lang="ts">
  import { untrack } from "svelte";
  import type { DocSource, Evidence } from "../../platform/review";
  import DocText from "./DocText.svelte";
  import EvidencePane from "./EvidencePane.svelte";
  import { label, onlyPlace, placeIn, type EvidenceBackend } from "./evidence";
  import { isOfLane } from "./files";
  import type { LaneReview, DocPlace } from "./review";

  let {
    review,
    onOpen,
    onScrolled,
    onWeb,
    loadImage,
    evidence: backend = null,
  }: {
    review: LaneReview;
    /** A document was picked in the list or by a link. */
    onOpen: (path: string) => void;
    onScrolled: (path: string, scrollTop: number, place: DocPlace | null) => void;
    /** An http or https address was clicked. */
    onWeb: (url: string) => void;
    loadImage: (source: DocSource, docPath: string, href: string) => Promise<string | null>;
    evidence?: EvidenceBackend | null;
  } = $props();

  // Each part on its own: a scroll changes only the place of the document, and must not reach the list.
  const docs = $derived(review.docs);
  const doc = $derived(review.doc);
  const openPath = $derived(doc?.entry.path ?? null);
  const unseenPaths = $derived(review.unseenDocs.join("\0"));
  const unseen = $derived(new Set(unseenPaths.split("\0")));
  const paths = $derived(docs.map((entry) => entry.path));
  const matching = $derived(docs.some(isOfLane));
  /** What the lane would have shown only because it is the latest, not because it belongs to it. */
  const guess = $derived(doc !== null && !matching && doc.entry.path === docs[0]?.path);
  const sources: Record<DocSource, string> = { worktree: "worktree", main: "main checkout" };

  /** No document has this path. */
  const EVIDENCE = "\0evidence";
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
    isEvidenceOpen = root !== null && placeIn(root).open;
    void untrack(look);
  });
  function pick(value: string) {
    isEvidenceOpen = value === EVIDENCE;
    if (root !== null) placeIn(root).open = isEvidenceOpen;
    if (isEvidenceOpen) void look();
    else onOpen(value);
  }
</script>

<div class="documents" role="region" aria-label="Documents">
  {#if docs.length > 0 || evidence}
    <header>
      <select
        aria-label="Document"
        value={showsEvidence ? EVIDENCE : (openPath ?? "")}
        onfocus={() => void look()}
        onchange={(event) => pick(event.currentTarget.value)}
      >
        {#if openPath === null && !showsEvidence}<option value="" disabled>Choose a document</option>{/if}
        {#each docs as entry (entry.path)}
          <option value={entry.path}>{unseen.has(entry.path) ? "● " : ""}{entry.path}</option>
        {/each}
        {#if evidence}<option value={EVIDENCE}>{label(evidence)}</option>{/if}
      </select>
      {#if showsEvidence && evidence}
        {#if onlyPlace(evidence)}<span class="mark">{onlyPlace(evidence)}</span>{/if}
      {:else if doc}
        <span class="mark">{sources[doc.entry.source]}</span>
        {#if doc.entry.notInMain}<span class="mark warn">Not in main checkout yet</span>{/if}
      {/if}
    </header>
    {#if guess && !showsEvidence}<p class="guess" role="note">Latest in this repo, may belong to another lane</p>{/if}
  {/if}
  {#if review.docsProblem}<p class="problem" role="alert">{review.docsProblem}</p>{/if}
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
    <p class="empty" role="status">Looking for documents…</p>
  {:else if docs.length === 0}
    {#if !review.docsProblem}<p class="empty">No feature documents in this repo</p>{/if}
  {:else if !review.docsProblem && !review.problem}
    <p class="empty" role="status">Loading…</p>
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
  .documents > :global(.doc) {
    flex: 1;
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
  select {
    flex: 0 1 auto;
    min-width: 0;
    max-width: 100%;
    padding: 2px 6px;
    border: 1px solid var(--k-border);
    border-radius: 4px;
    background: var(--k-raised);
    color: inherit;
    font: inherit;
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

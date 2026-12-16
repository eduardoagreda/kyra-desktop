<!-- The review of one lane, above its terminal: its changes and its documents, or its documents alone when nothing
     changed. Only for a review that `hasView`. Another lane is another ReviewArea. -->
<script lang="ts">
  import { untrack } from "svelte";
  import CodePane from "./CodePane.svelte";
  import FileList from "./FileList.svelte";
  import type { DocSource } from "../../platform/review";
  import DocPane from "./DocPane.svelte";
  import { hasCode, heading, problemOf, totals } from "./files";
  import { focusAfter, isHeld, type Place } from "./focus";
  import type { DocPlace, LaneReview } from "./review";

  let {
    review,
    failed,
    onOpen,
    onScrolled,
    onFocusLost,
    onMark,
    onOpenDoc,
    onDocScrolled,
    onWeb,
    loadImage,
  }: {
    review: LaneReview;
    /** The lane's checkout could not be looked for. */
    failed: boolean;
    onOpen: (path: string) => void;
    onScrolled: (path: string, scrollTop: number) => void;
    /** What had the focus is gone and nothing here can take it. */
    onFocusLost: () => void;
    /** Marks everything on screen as reviewed; resolves once the list was read again. */
    onMark: () => Promise<void>;
    onOpenDoc: (path: string) => void;
    onDocScrolled: (path: string, scrollTop: number, place: DocPlace | null) => void;
    /** An http or https address in a document was clicked. */
    onWeb: (url: string) => void;
    loadImage: (source: DocSource, docPath: string, href: string) => Promise<string | null>;
  } = $props();

  // Each part on its own, so that a scroll, which changes only the place of the file, does not reach the list.
  const changes = $derived(review.changes);
  /** Without code the documents have the whole area. */
  const withCode = $derived(hasCode(review));
  const openPath = $derived(review.file?.file.path ?? null);
  const unseenPaths = $derived(review.unseen.join("\0"));
  const unseen = $derived(new Set(unseenPaths.split("\0")));
  const total = $derived(totals(changes?.files ?? []));
  const problem = $derived(problemOf(review, failed));

  let marking = $state(false);
  async function mark() {
    if (marking) return;
    marking = true;
    try {
      await onMark();
    } catch (error) {
      // The review says it itself; this is only for the log.
      console.error("marking failed", error);
    } finally {
      marking = false;
    }
  }

  let area = $state<HTMLElement | null>();
  let whole: HTMLElement;
  let fileList = $state<FileList>();
  /** What takes the focus for the code. */
  const code = () => area?.querySelector<HTMLElement>(".code .pane, .code .instead") ?? null;

  const article = () => whole.querySelector<HTMLElement>("article.doc");

  function placeOfFocus(): Place | null {
    const active = document.activeElement;
    if (active?.closest(".documents") && whole?.contains(active)) return { part: "doc" };
    if (!(active instanceof HTMLElement) || !whole?.contains(active)) return null;
    // The button goes when there is nothing left to mark, and the document may stay.
    if (active.matches("button.mark")) return article() && { part: "doc" };
    const path = active.dataset.path;
    if (path !== undefined) return { part: "list", path };
    return active.closest(".code") && { part: "code" };
  }
  let focused: Place | null = null;
  $effect.pre(() => {
    void review;
    // Once the new content is there, what had the focus may be gone.
    focused = untrack(placeOfFocus);
  });
  $effect(() => {
    void review;
    const held = isHeld(document);
    if (!focused || held) return;
    const paths = changes?.files.map((file) => file.path) ?? [];
    const next = focusAfter(focused, held, { code: code() !== null, doc: article() !== null, paths, openPath });
    if (next === "terminal") onFocusLost();
    else if (next?.part === "list") void untrack(() => fileList)?.focus(next.path);
    else (next?.part === "doc" ? article() : code())?.focus({ preventScroll: true });
  });
</script>

<!-- Not `disabled`: that would drop the keyboard while it marks. -->
{#snippet markButton()}
  <button type="button" class="mark" aria-disabled={marking} onclick={mark}>Mark as reviewed</button>
{/snippet}

<div class="review" class:solo={!withCode} bind:this={whole}>
  {#if changes && withCode}
    <section class="changes" aria-label="Review" bind:this={area}>
      <header>
        <h1>{heading(changes.base)}</h1>
        {#if review.loading}<span class="loading" role="status">Loading…</span>{/if}
        {#if total.added + total.removed > 0}
          <span class="added">+{total.added}</span><span class="removed">−{total.removed}</span>
        {/if}
        {@render markButton()}
      </header>
      <div class="list">
        {#if problem}<p class="problem" role="alert">{problem}</p>{/if}
        <FileList bind:this={fileList} files={changes.files} unusual={changes.base.unusual} {openPath} {unseen} {onOpen} />
      </div>
      {#if review.file}
        {#key openPath}
          <CodePane file={review.file} onScrolled={(top) => openPath !== null && onScrolled(openPath, top)} />
        {/key}
      {/if}
    </section>
  {/if}
  {#if !withCode && problem}<p class="problem solo-problem" role="alert">{problem}</p>{/if}
  {#if !withCode && changes && changes.documents.length > 0}<header class="solo-mark">{@render markButton()}</header>{/if}
  <DocPane {review} onOpen={onOpenDoc} onScrolled={onDocScrolled} {onWeb} {loadImage} />
</div>

<style>
  .review {
    display: grid;
    grid-template-columns: minmax(0, 3fr) minmax(0, 2fr);
    min-width: 0;
    min-height: 0;
  }
  /* Nothing changed: the documents have the whole area. */
  .review.solo {
    display: flex;
    flex-direction: column;
  }
  .review.solo :global(.documents) {
    flex: 1;
    border-left: 0;
  }
  /* The list has a fixed share: if it grew with its files, the code below would move while it is being read. */
  .changes {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    grid-template-rows: auto minmax(0, 3fr) minmax(0, 7fr);
    min-width: 0;
    min-height: 0;
  }
  header {
    display: flex;
    align-items: center;
    gap: 8px;
    height: 30px;
    padding: 0 10px;
    border-bottom: 1px solid var(--k-border);
    font-variant-numeric: tabular-nums;
  }
  .solo-mark {
    flex: none;
    justify-content: flex-end;
  }
  h1 {
    flex: 1;
    min-width: 0;
    margin: 0;
    overflow: hidden;
    font-size: 13px;
    font-weight: 600;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  header button {
    padding: 2px 10px;
    border: 1px solid var(--k-border);
    border-radius: 4px;
    background: var(--k-raised);
    color: inherit;
    font: inherit;
    cursor: pointer;
  }
  header button:hover:not([aria-disabled="true"]) {
    border-color: var(--k-accent);
  }
  header button[aria-disabled="true"] {
    opacity: 0.45;
    cursor: default;
  }
  .added {
    color: var(--k-added-text);
  }
  .removed {
    color: var(--k-removed-text);
  }
  .list {
    display: flex;
    flex-direction: column;
    min-height: 0;
    border-bottom: 1px solid var(--k-border);
  }
  .list > :global(nav) {
    flex: 1;
  }
  .problem {
    flex: none;
    margin: 0;
    padding: 6px 10px;
    background: var(--k-removed-line);
  }
  /* Most answers come at once; the word would only blink. */
  .loading {
    color: var(--k-muted);
    animation: appear 0s 300ms both;
  }
  @keyframes appear {
    from {
      visibility: hidden;
    }
  }
</style>

<!-- The review of one lane, above its terminal: its changes and its documents, or its documents alone when nothing
     changed. Only for a review that `hasView`. Another lane is another ReviewArea. -->
<script lang="ts">
  import { untrack } from "svelte";
  import CodePane from "./CodePane.svelte";
  import FileList from "./FileList.svelte";
  import type { DocTree } from "../../platform/protocol";
  import type { DocSource } from "../../platform/review";
  import DocPane from "./DocPane.svelte";
  import Divider from "../workspace/Divider.svelte";
  import { hasCode, hasLoose, heading, inMainText, NOT_A_REPO, problemOf, say, totals } from "./files";
  import { language, t } from "../../i18n/language.svelte";
  import { focusAfter, isHeld, type Place } from "./focus";
  import { MAX_SHARE, MIN_SHARE, shareAt, stepShare } from "./layout";
  import type { EvidenceBackend } from "./evidence";
  import type { DocPlace, LaneReview, LooseHandlers } from "./review";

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
    evidence = null,
    repo = null,
    stacked = false,
    pane = "docs",
    docsShare = 0.45,
    onDocsShare = () => {},
    onDocsShareEnd = () => {},
    tree = "popover",
    picked = 0,
    codeRepo = null,
    byPath = null,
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
    evidence?: EvidenceBackend | null;
    /** The repo reviewed, when it is not the terminal's. */
    repo?: string | null;
    /** "One at a time": the code and the documents take turns, `pane` is the one that shows. Both stay mounted. */
    stacked?: boolean;
    pane?: "code" | "docs";
    /** Side by side: the share of the width that the documents have. */
    docsShare?: number;
    /** The divider is being dragged to this share, and was let go. */
    onDocsShare?: (share: number) => void;
    onDocsShareEnd?: () => void;
    /** Where the tree of the documents is. */
    tree?: DocTree;
    /** Counts the documents picked in the left column. */
    picked?: number;
    /** The repo of the code on screen and its color, when the lane's SOL has code in more than one repo. */
    codeRepo?: { name: string; color: string } | null;
    /** For the document opened by its path. */
    byPath?: LooseHandlers | null;
  } = $props();

  // Each part on its own, so that a scroll, which changes only the place of the file, does not reach the list.
  const changes = $derived(review.changes);
  /** Without code the documents have the whole area. */
  const withCode = $derived(hasCode(review));
  const openPath = $derived(review.file?.file.path ?? null);
  const unseenPaths = $derived(review.unseen.join("\0"));
  const unseen = $derived(new Set(unseenPaths.split("\0")));
  const total = $derived(totals(changes?.files ?? []));
  const date = $derived(new Intl.DateTimeFormat(language(), { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit", hour12: false }));
  const inMain = $derived(changes && inMainText(changes.base, review.inMain, (ms) => date.format(ms)));
  /** A document opened by its path needs no repo around the lane. */
  const problem = $derived.by(() => {
    const found = problemOf(review, failed);
    return found === NOT_A_REPO && hasLoose(review) ? null : found;
  });
  const hideCode = $derived(stacked && pane === "docs");
  /** Without code the documents are alone and always show. */
  const hideDocs = $derived(stacked && withCode && pane === "code");
  const split = $derived(withCode && !stacked);
  const canMarkDocs = $derived(!review.whole && changes !== null && changes.documents.length > 0);

  const dragDocs = (x: number) => {
    const { left, width } = whole.getBoundingClientRect();
    onDocsShare(shareAt(x, { left, width }));
  };
  const keyDocs = (key: string) => {
    const next = stepShare(docsShare, key);
    if (next === null) return false;
    onDocsShare(next);
    return true;
  };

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
  {#if !review.whole}<button type="button" class="mark" aria-disabled={marking} onclick={mark}>{t("review.markReviewed")}</button>{/if}
{/snippet}

<div
  class="review"
  class:solo={!withCode}
  class:stacked
  class:split
  style:--code="{1 - docsShare}fr"
  style:--docs="{docsShare}fr"
  bind:this={whole}
>
  {#if changes && withCode}
    <section class="changes" class:hidden={hideCode} inert={hideCode} aria-label={t("review.title")} bind:this={area}>
      <header>
        <h1>{#if repo}<span class="repo">{repo}</span>{" · "}{/if}{heading(changes.base, review.whole)}</h1>
        {#if review.loading}<span class="loading" role="status">{t("review.loading")}</span>{/if}
        <span class="file-count">{t(changes.files.length === 1 ? "review.fileCount.one" : "review.fileCount.many", { count: changes.files.length })}</span>
        {#if total.added + total.removed > 0}
          <span class="added">+{total.added}</span><span class="removed">−{total.removed}</span>
        {/if}
        {#if inMain}<span class="in-main" title={inMain.title}>{inMain.text}</span>{/if}
        {@render markButton()}
      </header>
      <div class="list">
        {#if problem}<p class="problem" role="alert">{say(problem)}</p>{/if}
        <FileList bind:this={fileList} files={changes.files} unusual={changes.base.unusual} {openPath} {unseen} {onOpen} />
      </div>
      {#if review.file}
        {#key openPath}
          <CodePane file={review.file} repo={codeRepo} onScrolled={(top) => openPath !== null && onScrolled(openPath, top)} />
        {/key}
      {/if}
    </section>
  {/if}
  {#if !withCode && problem}<p class="problem solo-problem" role="alert">{say(problem)}</p>{/if}
  {#if !withCode && (repo || canMarkDocs)}
    <header class="solo-mark">
      {#if repo}<h1><span class="repo">{repo}</span></h1>{/if}
      {#if canMarkDocs}{@render markButton()}{/if}
    </header>
  {/if}
  {#if split}
    <Divider
      orientation="vertical"
      label={t("review.resizeDocument")}
      now={Math.round(docsShare * 100)}
      min={Math.round(MIN_SHARE * 100)}
      max={Math.round(MAX_SHARE * 100)}
      onMove={dragDocs}
      onKey={keyDocs}
      onRelease={onDocsShareEnd}
    />
  {/if}
  <div class="docs" class:hidden={hideDocs} inert={hideDocs}>
    <DocPane {review} onOpen={onOpenDoc} onScrolled={onDocScrolled} {onWeb} {loadImage} {evidence} {tree} {picked} {byPath} />
  </div>
</div>

<style>
  .review {
    display: grid;
    grid-template-columns: minmax(0, var(--code)) auto minmax(0, var(--docs));
    min-width: 0;
    min-height: 0;
  }
  /* The code and the documents in the same place: the one that is not shown only stops being seen. */
  .review.stacked:not(.solo) {
    grid-template: minmax(0, 1fr) / minmax(0, 1fr);
  }
  .review.stacked:not(.solo) > :global(*) {
    grid-area: 1 / 1;
  }
  .hidden {
    visibility: hidden;
  }
  .docs {
    display: grid;
    min-width: 0;
    min-height: 0;
  }
  /* The divider is the line between them. */
  .docs :global(.documents) {
    border-left: 0;
  }
  /* Nothing changed: the documents have the whole area. */
  .review.solo {
    display: flex;
    flex-direction: column;
  }
  .review.solo .docs {
    flex: 1;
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
  .repo {
    color: var(--k-accent-soft);
  }
  .file-count,
  .in-main {
    flex: none;
    color: var(--k-muted);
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

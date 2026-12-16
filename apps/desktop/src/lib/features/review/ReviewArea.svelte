<!-- The review of one lane, above its terminal. Another lane is another ReviewArea. -->
<script lang="ts">
  import { untrack } from "svelte";
  import CodePane from "./CodePane.svelte";
  import FileList from "./FileList.svelte";
  import { heading, problemOf, totals } from "./files";
  import { focusAfter, isHeld, type Place } from "./focus";
  import type { LaneReview } from "./review";

  let {
    review,
    failed,
    onOpen,
    onScrolled,
    onFocusLost,
  }: {
    review: LaneReview;
    /** The lane's checkout could not be looked for. */
    failed: boolean;
    onOpen: (path: string) => void;
    onScrolled: (path: string, scrollTop: number) => void;
    /** What had the focus is gone and nothing here can take it. */
    onFocusLost: () => void;
  } = $props();

  // Each part on its own, so that a scroll, which changes only the place of the file, does not reach the list.
  const changes = $derived(review.changes);
  const openPath = $derived(review.file?.file.path ?? null);
  const unseenPaths = $derived(review.unseen.join("\0"));
  const unseen = $derived(new Set(unseenPaths.split("\0")));
  const total = $derived(totals(changes?.files ?? []));
  const problem = $derived(problemOf(review, failed));

  let area: HTMLElement;
  const files = () => Array.from(area.querySelectorAll<HTMLElement>("[data-path]"));
  /** What takes the focus for the code. */
  const code = () => area.querySelector<HTMLElement>(".code .pane, .code .instead");

  function placeOfFocus(): Place | null {
    const active = document.activeElement;
    if (!(active instanceof HTMLElement) || !area?.contains(active)) return null;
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
    if (!focused || isHeld(document)) return;
    const paths = files().map((file) => file.dataset.path!);
    const next = focusAfter(focused, false, { code: code() !== null, paths, openPath: untrack(() => openPath) });
    if (next === "terminal") return onFocusLost();
    const taker = next?.part === "list" ? files().find((file) => file.dataset.path === next.path) : code();
    taker?.focus({ preventScroll: true });
    if (next?.part === "list") taker?.scrollIntoView({ block: "nearest" });
  });
</script>

<div class="review">
  <section class="changes" aria-label="Review" bind:this={area}>
    {#if changes}
      <header>
        <h1>{heading(changes.base)}</h1>
        {#if review.loading}<span class="loading" role="status">Loading…</span>{/if}
        {#if total.added + total.removed > 0}
          <span class="added">+{total.added}</span><span class="removed">−{total.removed}</span>
        {/if}
      </header>
      {#if changes.files.length === 0 && !review.file}
        <p class="instead">{problem ?? "No changes"}</p>
      {:else}
        <div class="list">
          {#if problem}<p class="problem" role="alert">{problem}</p>{/if}
          <FileList files={changes.files} {openPath} {unseen} {onOpen} />
        </div>
      {/if}
      {#if review.file}
        {#key openPath}
          <CodePane file={review.file} onScrolled={(top) => openPath !== null && onScrolled(openPath, top)} />
        {/key}
      {/if}
    {:else if problem}
      <p class="instead" role="alert">{problem}</p>
    {:else}
      <p class="instead loading" role="status">Loading…</p>
    {/if}
  </section>
  <!-- The documents go here. -->
  <div class="documents"></div>
</div>

<style>
  .review {
    display: grid;
    grid-template-columns: minmax(0, 3fr) minmax(0, 2fr);
    min-width: 0;
    min-height: 0;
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
  .documents {
    border-left: 1px solid var(--k-border);
  }
  .instead {
    grid-row: 2 / -1;
    margin: auto;
    padding: 16px;
    color: var(--k-muted);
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

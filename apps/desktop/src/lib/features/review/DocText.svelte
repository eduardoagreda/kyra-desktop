<!-- One document on screen, rendered. Another document is another DocText, so what a document drew (blocks, diagrams,
     images) is let go when it is closed. -->
<script lang="ts">
  import { onMount, untrack } from "svelte";
  import type { DocSource } from "../../platform/review";
  import { terminalFont } from "../../platform/theme";
  import Diagram from "./Diagram.svelte";
  import { nearScreen, shiftAbove, watchImages } from "./images";
  import { linkTarget, pendingText, renderBlocks, samePlace, type Block } from "./markdown";
  import type { OpenDoc, DocPlace } from "./review";

  let {
    doc,
    paths,
    onScrolled,
    onOpen,
    onWeb,
    loadImage,
  }: {
    doc: OpenDoc;
    /** Every document the lane can read: where a link may open in place. */
    paths: string[];
    onScrolled: (scrollTop: number, place: DocPlace | null) => void;
    onOpen: (path: string) => void;
    onWeb: (url: string) => void;
    /** An image of this document as a data URL, or null when there is nothing to show. */
    loadImage: (source: DocSource, docPath: string, href: string) => Promise<string | null>;
  } = $props();

  // Each part on its own: a scroll changes only the place, and must not draw the document again.
  const path = untrack(() => doc.entry.path);
  const source = $derived(doc.entry.source);
  const text = $derived(doc.view.text);
  const before = $derived(doc.view.before);
  // Svelte may work out a derived value more than once for one change, and a big document takes a tenth of a second each.
  let last: { text: string; before: string | null; blocks: Block[] } | null = null;
  const blocks = $derived.by(() => {
    if (last?.text !== text || last.before !== before) last = { text, before, blocks: renderBlocks(text, before) };
    return last.blocks;
  });

  let pane = $state<HTMLElement>();
  /** How long the drawing of what is not on screen may hold everything else. */
  const SLICE_MS = 8;
  /** How much text is laid out at once, unless one block has more. */
  const GROUP_CHARS = 4000;
  /** How long after the author's last scroll the drawing goes on: moving the place under a scroll that is going on jerks it. */
  const QUIET_MS = 150;
  let scrolledAt = -Infinity;
  /** Where Kyra itself last put the place: its scroll is not the author's. */
  let ownTop: number | null = null;
  const moveTo = (scrollTop: number) => {
    pane!.scrollTop = scrollTop;
    ownTop = pane!.scrollTop;
  };

  /** Being drawn now. An image that is far from the screen is not: it is read when it comes near. */
  let diagrams = $state(0);
  let pictures = $state(0);
  const pending = $derived(pendingText(diagrams, pictures));
  const isPending = $derived(pending !== null);
  /** It is taking long enough to say so. */
  let slow = $state(false);
  $effect(() => {
    if (!isPending) return;
    const timer = setTimeout(() => (slow = true), 400);
    return () => {
      clearTimeout(timer);
      slow = false;
    };
  });
  async function loadPicture(href: string) {
    pictures++;
    try {
      return await loadImage(source, path, href);
    } finally {
      pictures--;
    }
  }

  let images: ReturnType<typeof watchImages> | undefined;

  // A big document takes long to lay out. The browser first does only the text on screen, and `drawRest` does the rest
  // a little at a time. An image is left out: the browser does not say that one in a skipped block is near.
  const isSkippable = (block: Block) => block.mermaid === null && !block.html.includes("<img");
  const heights = new WeakMap<Element, number>();
  // An image or a diagram above the place being read comes late and has another height than what it replaces.
  const resizes = new ResizeObserver((entries) => {
    if (!pane) return;
    const resized = entries.flatMap(({ target }) => {
      const { top, height } = target.getBoundingClientRect();
      const before = heights.get(target);
      heights.set(target, height);
      return before === undefined || before === height || !target.isConnected ? [] : [{ top, before, after: height }];
    });
    const shift = shiftAbove(resized.sort((a, b) => a.top - b.top), pane.getBoundingClientRect().top);
    if (shift !== 0) moveTo(pane.scrollTop + shift);
  });
  /** Tells when a block that is already drawn changes its height. */
  const measured = (block: HTMLElement) => {
    $effect(() => {
      resizes.observe(block);
      return () => resizes.unobserve(block);
    });
  };
  onMount(() => {
    const { scrollTop, place } = untrack(() => doc);
    const index = place ? drawnKeys().indexOf(place.key) : -1;
    if (index >= 0) drawFrom(index, place!.offset);
    // A number of pixels means something only when everything above has its height.
    else if (scrollTop > 0) for (const block of pane!.children) draw(block);
    moveTo(index < 0 ? scrollTop : top(index) - place!.offset);
    images = watchImages(pane!, (href) => untrack(() => loadPicture(href)), (near) => nearScreen(pane!, near));
    return () => {
      images?.stop();
      clearTimeout(drawing);
      resizes.disconnect();
    };
  });

  const top = (index: number) => pane!.children[index].getBoundingClientRect().top - pane!.getBoundingClientRect().top;
  const isSkipped = (block: Element) =>
    block.classList.contains("skippable") && (block as HTMLElement).style.contentVisibility !== "visible";
  const draw = (block: Element) => ((block as HTMLElement).style.contentVisibility = "visible");
  /** Draws the block `index` and those that fill the screen under it, to go to where it is `offset` from the top. */
  function drawFrom(index: number, offset: number) {
    const { children } = pane!;
    let bottom = offset;
    for (let i = index; i < children.length && bottom < pane!.clientHeight + 1; i++) {
      draw(children[i]);
      bottom += children[i].getBoundingClientRect().height;
    }
  }
  let drawing: ReturnType<typeof setTimeout> | undefined;
  /**
   * Draws what the browser skipped, from what is being read outwards and first what is above: there a block that takes
   * its height moves the text. It stops every few ms so that nothing waits for it. `owed`: the webview keeps whole pixels
   * of a scroll, so each stop leaves a bit that the next one puts right.
   */
  function drawRest(owed = 0, wait = 0) {
    clearTimeout(drawing);
    drawing = setTimeout(() => {
      if (!pane) return;
      const quiet = Date.now() - scrolledAt;
      if (quiet < QUIET_MS) return drawRest(0, QUIET_MS - quiet);
      const { children } = pane;
      const reading = Math.max(0, atTop());
      const above = [...children].slice(0, reading + 1).reverse();
      const left = [...above, ...[...children].slice(reading + 1)].filter(isSkipped);
      if (left.length === 0) return;
      const from = top(reading) - owed;
      const until = performance.now() + SLICE_MS;
      const done: { block: Element; before: number }[] = [];
      // At least one group each time, however long it takes. Each is laid out once, by the last line.
      do {
        const group: Element[] = [];
        for (let chars = 0; left.length > 0 && chars < GROUP_CHARS; ) {
          const block = left.shift()!;
          group.push(block);
          chars += block.textContent!.length;
        }
        done.push(...group.map((block) => ({ block, before: block.getBoundingClientRect().height })));
        group.forEach(draw);
        top(reading);
      } while (left.length > 0 && performance.now() < until);
      const isScrolled = pane.scrollTop > 0;
      if (isScrolled) moveTo(pane.scrollTop + top(reading) - from);
      // The place was put right here, so the observer must not do it again. Last: a scrollbar that a block of code needs
      // comes in a second layout.
      for (const { block, before } of done) {
        const known = heights.get(block);
        if (known !== undefined) heights.set(block, known + block.getBoundingClientRect().height - before);
      }
      if (left.length > 0) drawRest(isScrolled ? top(reading) - from : 0);
    }, wait);
  }
  const drawnKeys = () => untrack(() => blocks).map((block) => block.key);
  /** The block at the top of the pane, or -1. They are one below the other, and a scroll must not measure them all. */
  function atTop(): number {
    const { children } = pane!;
    const edge = pane!.getBoundingClientRect().top;
    let [from, to] = [0, children.length];
    while (from < to) {
      const middle = (from + to) >> 1;
      if (children[middle].getBoundingClientRect().bottom > edge) to = middle;
      else from = middle + 1;
    }
    return from < children.length ? from : -1;
  }
  function scrolled() {
    if (!pane) return;
    if (ownTop === null || Math.abs(pane.scrollTop - ownTop) >= 1) scrolledAt = Date.now();
    ownTop = null;
    const index = pane.scrollTop > 0 ? atTop() : -1;
    onScrolled(Math.max(0, pane.scrollTop), index < 0 || !drawn[index] ? null : { key: drawn[index].key, offset: top(index) });
  }
  /** The block at the top of the pane before the document is drawn again, and how far from the top it is. */
  let reading: { blocks: Block[]; index: number; offset: number } | null = null;
  let drawn: Block[] = [];
  $effect.pre(() => {
    void blocks;
    reading = null;
    // From the start of the document there is no place to keep: what is new on top should be seen.
    if (!pane || pane.scrollTop <= 0) return;
    const index = atTop();
    if (index >= 0) reading = { blocks: drawn, index, offset: top(index) };
  });
  // Only the blocks that changed are drawn again; the images in the others are already there.
  $effect(() => {
    drawn = blocks;
    untrack(() => images)?.scan();
    drawRest();
    if (!reading || blocks.length === 0) return;
    const index = samePlace(reading.blocks, blocks, reading.index);
    drawFrom(index, reading.offset);
    moveTo(pane!.scrollTop + top(index) - reading.offset);
  });

  /** Every click on a link is ours: nothing a document says is followed by the webview itself. */
  function clicked(event: MouseEvent) {
    const link = event.target instanceof Element ? event.target.closest("a") : null;
    if (!link || !pane?.contains(link)) return;
    event.preventDefault();
    if (event.type !== "click") return;
    const href = link.dataset.href;
    if (href === undefined) return;
    const target = linkTarget(href, path, paths);
    if (target.kind === "web") onWeb(target.url);
    else if (target.kind === "doc") onOpen(target.path);
  }
</script>

<!-- It takes the focus so that the keyboard can scroll it. Its links are anchors, which take the keys themselves. -->
<!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions, a11y_click_events_have_key_events -->
<article
  class="doc"
  aria-label={path}
  tabindex="0"
  bind:this={pane}
  onscroll={scrolled}
  onclick={clicked}
  onauxclick={clicked}
  style:--mono={terminalFont.fontFamily}
>
  {#each blocks as block (block.key)}
    {#if block.mermaid !== null}
      <div class="drawing" {@attach measured}><Diagram source={block.mermaid} changed={block.changed} onBusy={(by) => (diagrams += by)} /></div>
    {:else}
      <div class="block" class:skippable={isSkippable(block)} {@attach measured}>{@html block.html}</div>
    {/if}
  {/each}
</article>
{#if slow && pending}<p class="pending" role="status">{pending}</p>{/if}

<style>
  .pending {
    position: absolute;
    right: 14px;
    bottom: 12px;
    margin: 0;
    padding: 4px 10px;
    border: 1px solid var(--k-border);
    border-radius: 6px;
    background: var(--k-raised);
    color: var(--k-muted);
    pointer-events: none;
  }
  .doc {
    min-height: 0;
    padding: 8px 14px 24px;
    overflow: auto;
    /* The place is kept here, for the webviews that cannot; both at once would move it twice. */
    overflow-anchor: none;
    background: var(--k-canvas);
    line-height: 1.5;
    overflow-wrap: anywhere;
  }
  .skippable {
    content-visibility: auto;
    contain-intrinsic-block-size: auto 200px;
  }
  /* Its margins count in its height: the source has them and the diagram that takes its place does not. */
  .drawing {
    display: flow-root;
  }
  /* The place of the browser's own scroll is the one the review remembers: nothing here moves by itself. */
  .doc > :global(.block > :first-child) {
    margin-top: 0;
  }
  .doc :global(h1),
  .doc :global(h2),
  .doc :global(h3),
  .doc :global(h4) {
    margin: 1.1em 0 0.4em;
    line-height: 1.25;
  }
  .doc :global(h1) {
    font-size: 1.5em;
  }
  .doc :global(h2) {
    font-size: 1.25em;
  }
  .doc :global(h3) {
    font-size: 1.1em;
  }
  .doc :global(p),
  .doc :global(ul),
  .doc :global(ol) {
    margin: 0.5em 0;
  }
  .doc :global(ul),
  .doc :global(ol) {
    padding-left: 1.6em;
  }
  .doc :global(li.task) {
    list-style: none;
    margin-left: -1.4em;
  }
  .doc :global(li.task input) {
    margin: 0 0.5em 0 0;
  }
  .doc :global(a) {
    color: var(--k-accent-soft);
    text-decoration: underline;
  }
  .doc :global(a:not([href])) {
    color: inherit;
    text-decoration: none;
  }
  .doc :global(blockquote) {
    margin: 0.5em 0;
    padding: 0 0 0 12px;
    border-left: 3px solid var(--k-border);
    color: var(--k-muted);
  }
  /* A monospace font, and no wrapping: an ASCII diagram only lines up if its rows do. */
  .doc :global(pre),
  .doc :global(code) {
    font-family: var(--mono);
    font-size: 0.92em;
    font-variant-ligatures: none;
  }
  .doc :global(pre) {
    margin: 0.5em 0;
    padding: 8px 10px;
    overflow-x: auto;
    background: var(--k-surface);
    line-height: 1.3;
    white-space: pre;
    overflow-wrap: normal;
  }
  .doc :global(:not(pre) > code) {
    padding: 1px 4px;
    background: var(--k-surface);
  }
  /* A row is a card, its cells one below the other: side by side, a narrow pane broke their words letter by letter. */
  .doc :global(table),
  .doc :global(tbody) {
    display: block;
  }
  .doc :global(table) {
    margin: 0.5em 0;
  }
  /* The cards say the names of the columns. A table without rows has only these. */
  .doc :global(table:has(> tbody) > thead) {
    display: none;
  }
  .doc :global(th) {
    padding: 3px 10px;
    border: 1px solid var(--k-border);
  }
  .doc :global(tbody > tr) {
    display: block;
    margin-bottom: 8px;
    padding: 6px 10px;
    border: 1px solid var(--k-border);
    border-radius: 6px;
  }
  .doc :global(td) {
    display: grid;
    grid-template-columns: 7em minmax(0, 1fr);
    gap: 8px;
    padding: 2px 0;
  }
  .doc :global(td::before) {
    content: attr(data-label);
    color: var(--k-muted);
    text-align: left;
  }
  /* The alignment of a column means nothing in a card. */
  .doc :global(td > .value) {
    text-align: left;
  }
  .doc :global(td::before),
  .doc :global(td > .value) {
    min-width: 0;
  }
  /* A renamed column shows in its names, since its row is hidden. */
  .doc :global(table:has(> thead > tr.changed) td::before) {
    color: var(--k-added-text);
  }
  .doc :global(img) {
    max-width: 100%;
    height: auto;
  }
  /* Kept before it loads, so the text does not jump when it does. */
  .doc :global(img[data-src]) {
    display: inline-block;
    min-width: 12em;
    min-height: 8em;
    background: var(--k-surface);
    color: var(--k-muted);
  }
  .doc :global(.alt) {
    color: var(--k-muted);
    font-style: italic;
  }
  .doc :global(hr) {
    border: 0;
    border-top: 1px solid var(--k-border);
  }
  /* What changed: the item, the row or the block, not the whole list or table. A fence marks its code, and its box shows it. */
  .doc :global(.changed),
  .doc :global(pre:has(> .changed)) {
    background: var(--k-added-line);
    box-shadow: inset 3px 0 0 var(--k-added-text);
  }
  .doc :global(pre > .changed) {
    background: none;
    box-shadow: none;
  }
</style>

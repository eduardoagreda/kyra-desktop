<!-- One file on screen; another file is another CodePane. -->
<script lang="ts">
  import { onDestroy, untrack } from "svelte";
  import { t } from "../../i18n/language.svelte";
  import { terminalFont } from "../../platform/theme";
  import { createColoring, type RowColors } from "./coloring";
  import { nameParts } from "./files";
  import { changeAt, columns, createPosition, jumpAfter, TAB, type Jump } from "./pane";
  import type { OpenFile } from "./review";
  import { changeStarts, nextChange, previousChange, ROW_PX, visibleRows } from "./window";

  let {
    file,
    onScrolled,
    repo = null,
  }: {
    file: OpenFile;
    onScrolled: (scrollTop: number) => void;
    /** The repo of the code, with its color, when the lane's SOL has code in more than one. */
    repo?: { name: string; color: string } | null;
  } = $props();

  const view = $derived(file.view);
  const path = untrack(() => file.file.path);
  const renamed = $derived(file.file.kind === "renamed" ? file.file.oldPath : null);
  const { folder, name } = nameParts(path);

  const lines = $derived(view.kind === "text" ? view.lines : []);
  const starts = $derived(changeStarts(lines));
  const widest = $derived(columns(lines));
  const digits = $derived(String(lines.reduce((most, line) => Math.max(most, line.new ?? line.old ?? 0), 0)).length);

  let colors = $state.raw<RowColors>([]);
  const coloring = createColoring(path, (rows) => (colors = rows));
  onDestroy(coloring.stop);
  $effect(() => coloring.show(view));

  let pane = $state<HTMLDivElement>();
  let height = $state(0);
  let top = $state(untrack(() => file.scrollTop));
  let jump = $state.raw<Jump | null>(null);
  // A file that was a binary for a while comes back in another element, which starts at the top.
  const position = $derived(pane && createPosition((scrollTop) => onScrolled(scrollTop)));

  /** The lines `jump` is about. */
  let known = untrack(() => lines);
  let before = 0;
  $effect.pre(() => {
    void file;
    // Shorter content makes the browser move the pane; by then it is too late to know where it was.
    before = untrack(() => pane)?.scrollTop ?? 0;
  });
  $effect(() => {
    const wanted = file.scrollTop;
    if (!pane || !position) return;
    position.move(pane, before, wanted);
    top = pane.scrollTop;
    if (lines !== known) {
      jump = jumpAfter(untrack(() => jump), known, lines, before, top);
      known = lines;
    }
    // The change it opens at may be too near the end to be brought to the top.
    const start = wanted / ROW_PX;
    if (top !== wanted && !untrack(() => jump) && starts.includes(start)) jump = { row: start, top };
  });

  function scrolled() {
    // The event can come when the pane is already gone.
    if (!pane) return;
    top = pane.scrollTop;
    position?.scrolled(top);
  }

  const rows = $derived(visibleRows(lines.length, top, height));
  const change = $derived(changeAt(top, jump));
  const previous = $derived(previousChange(starts, change));
  const next = $derived(nextChange(starts, change));

  function go(row: number | null) {
    if (row === null || !pane) return;
    pane.scrollTop = row * ROW_PX;
    jump = { row, top: pane.scrollTop };
    scrolled();
  }
  const SIGNS = { add: "+", del: "−", same: "", gap: "" };
  const said = (kind: "add" | "del" | "same" | "gap") => (kind === "add" ? t("review.added") : kind === "del" ? t("review.removed") : undefined);
</script>

<section class="code" aria-label={t("review.code")}>
  <header class:repo={repo !== null} style:--repo={repo?.color}>
    {#if repo}
      <span class="repo-name"
        ><svg viewBox="0 0 14 14" aria-hidden="true"><path d="M4.5 3.5 1 7 4.5 10.5M9.5 3.5 13 7 9.5 10.5" /></svg>{repo.name}<span
          class="dot">·</span
        ></span
      >
    {/if}
    <h2 title={renamed === null ? path : `${renamed} → ${path}`}>
      {#if renamed !== null}<span class="folder">{renamed}</span><span class="arrow">→</span>{/if}<span class="folder">{folder}</span><span
        class="name">{name}</span
      >
    </h2>
    <p class="note" role="status">
      {#if file.stale || view.kind === "gone"}
        {t("review.fileGone")}
      {:else if view.kind === "text" && view.partial}
        {t("review.largeFile")}
      {/if}
    </p>
    {#if view.kind === "text"}
      <!-- Not `disabled`: a button that stops working under the keyboard would lose the focus. -->
      <button
        aria-label={t("review.previousChange")}
        title={t("review.previousChange")}
        aria-disabled={previous === null}
        onmousedown={(event) => event.preventDefault()}
        onclick={() => go(previous)}
      >
        <svg viewBox="0 0 12 12" width="12" height="12" aria-hidden="true"><path d="M2 8 6 4l4 4" /></svg>
      </button>
      <button
        aria-label={t("review.nextChange")}
        title={t("review.nextChange")}
        aria-disabled={next === null}
        onmousedown={(event) => event.preventDefault()}
        onclick={() => go(next)}
      >
        <svg viewBox="0 0 12 12" width="12" height="12" aria-hidden="true"><path d="M2 4l4 4 4-4" /></svg>
      </button>
    {/if}
  </header>

  {#if view.kind === "binary"}
    <p class="instead" tabindex="-1">{t("review.binaryFile")}</p>
  {:else if view.kind === "text" && lines.length === 0}
    <p class="instead" tabindex="-1">{t("review.emptyFile")}</p>
  {:else if view.kind === "text"}
    <!-- It takes the focus so that the keyboard can scroll it. -->
    <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
    <div
      class="pane"
      role="region"
      aria-label={path}
      tabindex="0"
      bind:this={pane}
      bind:clientHeight={height}
      onscroll={scrolled}
      style:font-family={terminalFont.fontFamily}
      style:--row="{ROW_PX}px"
      style:--digits="{digits}ch"
      style:tab-size={TAB}
    >
      <div class="all" style:height="{lines.length * ROW_PX}px" style:--columns="{widest}ch">
        <div class="drawn" style:transform="translateY({rows.from * ROW_PX}px)">
          {#each lines.slice(rows.from, rows.to) as line, i (rows.from + i)}
            {@const row = rows.from + i}
            {@const tokens = colors[row]}
            <div class="row {line.kind}" class:current={jump?.row === row && jump.top === top}>
              <span class="gutter"
                ><span class="number">{line.new ?? line.old ?? "⋯"}</span><span
                  class="sign"
                  role={said(line.kind) && "img"}
                  aria-label={said(line.kind)}>{SIGNS[line.kind]}</span
                ></span
              ><span class="text"
                >{#if tokens}{#each tokens as token}<span style:color={token.color}>{token.text}</span
                    >{/each}{:else}{line.text}{/if}</span
              >
            </div>
          {/each}
        </div>
      </div>
    </div>
  {/if}
</section>

<style>
  .code {
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
    background: var(--k-canvas);
  }
  header {
    display: flex;
    flex: none;
    align-items: center;
    gap: 4px;
    height: 30px;
    padding: 0 6px 0 10px;
    border-bottom: 1px solid var(--k-border);
    background: var(--k-surface);
  }
  header.repo {
    border-top: 3px solid var(--repo);
  }
  .repo-name {
    display: flex;
    flex: none;
    align-items: center;
    gap: 5px;
    color: var(--repo);
    font: 600 12px ui-monospace, monospace;
  }
  .repo-name svg {
    width: 13px;
    height: 13px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.5;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
  .dot {
    color: var(--k-muted);
    font-weight: 400;
  }
  h2 {
    display: flex;
    flex: 0 1 auto;
    min-width: 0;
    margin: 0;
    font: 12px ui-monospace, monospace;
    white-space: pre;
    unicode-bidi: isolate;
  }
  .folder,
  .name {
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .folder {
    flex: 0 1 auto;
  }
  .folder,
  .arrow {
    color: var(--k-muted);
  }
  .arrow {
    flex: none;
    margin: 0 1ch;
  }
  .name {
    flex: 0 0 auto;
    max-width: 100%;
  }
  .note {
    flex: 1 0 auto;
    margin: 0;
    padding: 0 8px;
    color: var(--k-accent-soft);
    font-size: 12px;
  }
  button {
    display: grid;
    flex: none;
    place-items: center;
    width: 24px;
    height: 22px;
    padding: 0;
    border: 0;
    border-radius: 5px;
    background: transparent;
    color: var(--k-text);
    cursor: pointer;
  }
  button:hover {
    background: var(--k-raised);
  }
  button[aria-disabled="true"] {
    background: transparent;
    opacity: 0.35;
    cursor: default;
  }
  button:focus-visible,
  .instead:focus-visible,
  .pane:focus-visible {
    outline: 2px solid var(--k-accent-soft);
    outline-offset: -2px;
  }
  path {
    fill: none;
    stroke: currentColor;
    stroke-width: 1.5;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
  .instead {
    margin: auto;
    color: var(--k-muted);
  }
  .pane {
    --gutter: calc(var(--digits) + 4ch + 10px);
    flex: 1;
    min-height: 0;
    overflow: auto;
    /* The review says where the pane goes; the browser must not correct it too. */
    overflow-anchor: none;
    font-size: 12px;
    font-variant-ligatures: none;
    line-height: var(--row);
  }
  .all {
    min-width: calc(var(--gutter) + var(--columns) + 2ch);
  }
  /* Whatever a line holds, it takes exactly one row. */
  .row {
    --tint: transparent;
    display: flex;
    height: var(--row);
    overflow-y: clip;
    background: var(--tint);
    white-space: pre;
  }
  .add {
    --tint: var(--k-added-line);
  }
  .del {
    --tint: var(--k-removed-line);
  }
  .gutter {
    position: sticky;
    left: 0;
    flex: none;
    box-sizing: border-box;
    width: var(--gutter);
    padding-left: 10px;
    background:
      linear-gradient(var(--tint), var(--tint)),
      var(--k-canvas);
    color: var(--k-muted);
    user-select: none;
    -webkit-user-select: none;
  }
  .current .gutter {
    box-shadow: inset 3px 0 var(--k-accent);
  }
  .number {
    display: inline-block;
    width: var(--digits);
    text-align: right;
  }
  .sign {
    display: inline-block;
    width: 3ch;
    text-align: center;
  }
  .add .sign {
    color: var(--k-added-text);
  }
  .del .sign {
    color: var(--k-removed-text);
  }
  .text {
    flex: none;
    unicode-bidi: isolate;
  }
</style>

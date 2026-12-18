<!-- What the end-to-end tests left: their captures by run and test, one of them large on a click, and their videos. -->
<script lang="ts">
  import { tick, untrack } from "svelte";
  import { t } from "../../i18n/language.svelte";
  import type { Evidence, EvidenceItem, EvidenceRun } from "../../platform/review";
  import Capture from "./Capture.svelte";
  import { capturesOf, dayOf, onlyPlace, runKey, summary, type EvidencePlace } from "./evidence";

  let {
    evidence,
    place,
    loadImage,
    onPlay,
  }: {
    evidence: Evidence;
    /** Where the author was; kept up to date here. */
    place: EvidencePlace;
    loadImage: (path: string) => Promise<string | null>;
    onPlay: (path: string) => Promise<void>;
  } = $props();

  let picked = $state.raw(untrack(() => place.capture));
  let problem = $state<string | null>(null);
  let pane: HTMLElement;

  const withPlace = $derived(onlyPlace(evidence) === null);
  const large = $derived.by(() => {
    const at = picked;
    const run = at && evidence.runs.find((run) => runKey(run) === at.run);
    if (!at || !run) return null;
    const captures = capturesOf(run);
    // A report can show one file twice; after a new listing the place may have moved.
    const index = captures[at.at]?.item.path === at.path ? at.at : captures.findIndex(({ item }) => item.path === at.path);
    return index < 0 ? null : { run, captures, index, ...captures[index] };
  });

  async function show(next: EvidencePlace["capture"]) {
    if (!large) place.scrollTop = pane.scrollTop;
    const before = picked;
    picked = place.capture = next;
    await tick();
    pane.scrollTop = next ? 0 : place.scrollTop;
    const thumb = `${before?.run}\n${before?.at}`;
    const back = [...pane.querySelectorAll<HTMLElement>("button.thumb")].find((button) => button.dataset.key === thumb);
    (next ? pane : (back ?? pane)).focus({ preventScroll: true });
  }

  function step(by: number) {
    if (!large) return;
    const at = large.index + by;
    const next = large.captures[at];
    if (next) void show({ run: runKey(large.run), path: next.item.path, at });
  }

  function keys(event: KeyboardEvent) {
    if (!large || event.metaKey || event.ctrlKey || event.altKey) return;
    if (event.key === "ArrowLeft") step(-1);
    else if (event.key === "ArrowRight") step(1);
    else if (event.key === "Escape") void show(null);
    else return;
    event.preventDefault();
    event.stopPropagation();
  }

  async function play(video: EvidenceItem) {
    problem = null;
    try {
      await onPlay(video.path);
    } catch (error) {
      console.error("opening a video failed", error);
      problem = t("evidence.videoFailed", { name: video.name });
    }
  }

  /** Where each test's captures start in the run. */
  const starts = (run: EvidenceRun) => {
    let at = 0;
    return run.tests.map((test) => (at += test.captures.length) - test.captures.length);
  };

  $effect(() => {
    if (!untrack(() => large)) pane.scrollTop = untrack(() => place.scrollTop);
  });
</script>

<!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
<div
  class="evidence"
  role="region"
  aria-label={t("evidence.region")}
  tabindex="0"
  bind:this={pane}
  onkeydown={keys}
  onscroll={() => !large && (place.scrollTop = pane.scrollTop)}
>
  {#if problem}<p class="problem" role="alert">{problem}</p>{/if}
  {#if large}
    <div class="bar">
      <button type="button" onclick={() => show(null)}>{t("evidence.all")}</button>
      <span class="position">{t("evidence.position", { at: large.index + 1, total: large.captures.length })}</span>
      <button type="button" aria-label={t("evidence.previous")} aria-disabled={large.index === 0} onclick={() => step(-1)}>‹</button>
      <button
        type="button"
        aria-label={t("evidence.next")}
        aria-disabled={large.index === large.captures.length - 1}
        onclick={() => step(1)}>›</button
      >
    </div>
    <div class="large">
      {#key large.item.path}
        {@const path = large.item.path}
        <div class="picture"><Capture name={large.item.name} load={() => loadImage(path)} /></div>
      {/key}
      <h2>{large.item.name}</h2>
      {#if large.title}<p>{large.title}</p>{/if}
      <p class="from">{large.run.name} · {dayOf(large.run)}</p>
    </div>
  {:else}
    {#each evidence.runs as run (runKey(run))}
      {@const from = starts(run)}
      <section>
        <h2>{run.name}<span>{summary(run, withPlace)}</span></h2>
        {#each run.tests as test, t (t)}
          {#if test.title}<h3>{test.title}</h3>{/if}
          <div class="grid">
            {#each test.captures as item, i (`${i} ${item.path}`)}
              {@const at = from[t] + i}
              <button
                type="button"
                class="thumb"
                data-key={`${runKey(run)}\n${at}`}
                onclick={() => show({ run: runKey(run), path: item.path, at })}
              >
                <span class="shot"><Capture name="" load={() => loadImage(item.path)} /></span>
                <span class="name">{item.name}</span>
              </button>
            {/each}
          </div>
        {/each}
        {#each run.videos as video (video.path)}
          <button type="button" class="video" title={video.path} onclick={() => play(video)}>
            <span class="play" aria-hidden="true">▶</span>
            <span class="name">{video.test ?? video.name}</span>
            <span class="where">{t("evidence.openVideo")}</span>
          </button>
        {/each}
      </section>
    {/each}
  {/if}
</div>

<style>
  .evidence {
    flex: 1;
    min-height: 0;
    padding: 0 14px;
    overflow: auto;
    outline: none;
  }
  .evidence:focus-visible {
    box-shadow: inset 0 0 0 1px var(--k-accent);
  }
  section {
    padding: 12px 0;
    border-bottom: 1px solid var(--k-border);
  }
  h2,
  h3,
  p {
    margin: 0;
    font-size: inherit;
    overflow-wrap: anywhere;
  }
  section h2 {
    display: flex;
    justify-content: space-between;
    gap: 12px;
    color: var(--k-accent-soft);
  }
  section h2 span {
    flex: none;
    color: var(--k-muted);
    font-weight: 400;
    font-size: 12px;
  }
  h3 {
    margin-top: 6px;
    font-weight: 400;
    line-height: 1.4;
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(150px, 1fr));
    align-items: start;
    gap: 10px;
    margin-top: 8px;
  }
  button {
    border: 1px solid var(--k-border);
    border-radius: 4px;
    background: var(--k-raised);
    color: inherit;
    font: inherit;
  }
  button:focus-visible {
    outline: 2px solid var(--k-accent);
    outline-offset: 1px;
  }
  button[aria-disabled="true"] {
    color: var(--k-muted);
  }
  .thumb {
    min-width: 0;
    padding: 0;
    border: 0;
    background: none;
    text-align: left;
  }
  .shot {
    display: block;
    height: 110px;
    border: 1px solid var(--k-border);
    border-radius: 4px;
    background: var(--k-surface);
    overflow: hidden;
  }
  .thumb:hover .shot {
    border-color: var(--k-accent);
  }
  .thumb .name {
    display: block;
    margin-top: 4px;
    color: var(--k-muted);
    font-size: 11px;
    line-height: 1.35;
    overflow-wrap: anywhere;
  }
  .video {
    display: flex;
    align-items: baseline;
    gap: 8px;
    width: 100%;
    margin-top: 8px;
    padding: 6px 10px;
    background: var(--k-surface);
    text-align: left;
  }
  .video:hover {
    border-color: var(--k-accent);
  }
  .play {
    color: var(--k-accent-soft);
  }
  .video .name {
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .where {
    flex: none;
    margin-left: auto;
    color: var(--k-muted);
    font-size: 12px;
  }
  .bar {
    position: sticky;
    top: 0;
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 0 -14px;
    padding: 6px 10px;
    border-bottom: 1px solid var(--k-border);
    background: var(--k-canvas);
  }
  .bar button {
    padding: 2px 8px;
  }
  .position {
    margin-left: auto;
    color: var(--k-muted);
  }
  .large {
    padding: 14px 0;
  }
  .picture {
    min-height: 120px;
  }
  .picture :global(img) {
    border: 1px solid var(--k-border);
    border-radius: 4px;
  }
  .large h2 {
    margin: 12px 0 4px;
    font-size: 15px;
  }
  .from {
    margin-top: 6px;
    color: var(--k-muted);
    font-size: 12px;
  }
  .problem {
    margin: 0 -14px;
    padding: 6px 10px;
    background: var(--k-removed-line);
  }
</style>

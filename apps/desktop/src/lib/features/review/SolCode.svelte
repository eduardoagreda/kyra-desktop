<!-- Where the code of a lane's SOL is: one card for each repo with a checkout of it. A click reviews that code; the
     terminal does not move. -->
<script lang="ts">
  import type { SolRepo } from "../../platform/review";
  import { repoColor } from "../../platform/theme";
  import { t } from "../../i18n/language.svelte";
  import type { SolOfLane } from "./solpath";

  let { sol, reviewing, onPick }: { sol: SolOfLane; reviewing: string | null; onPick: (code: SolRepo) => void } = $props();

  const nameOf = (path: string) => path.split("/").filter(Boolean).at(-1) ?? path;
  const counts = ({ files, added, removed }: SolRepo) =>
    files === null
      ? t("review.changesUnknown")
      : `${t(files === 1 ? "review.fileCount.one" : "review.fileCount.many", { count: files })} · +${added ?? 0} −${removed ?? 0}`;
</script>

<section class="sol" aria-label={t("review.codeOf", { sol: sol.sol })}>
  <h2>{t("review.codeOf", { sol: sol.sol })}</h2>
  <ul>
    {#each sol.code as code, index (code.checkout.root)}
      {@const chosen = code.checkout.root === reviewing}
      <li>
        <button
          type="button"
          class="card"
          class:chosen
          style:--repo={repoColor(index)}
          aria-pressed={chosen}
          title={code.checkout.root}
          onclick={() => onPick(code)}
        >
          <svg class="icon" viewBox="0 0 14 14" aria-hidden="true"><path d="M4.5 3.5 1 7 4.5 10.5M9.5 3.5 13 7 9.5 10.5" /></svg>
          <span class="text">
            <span class="repo">{nameOf(code.repo.mainRoot)}</span>
            <span class="counts">{counts(code)}</span>
          </span>
        </button>
      </li>
    {/each}
  </ul>
</section>

<style>
  .sol {
    flex: none;
    padding-bottom: 6px;
    border-top: 1px solid var(--k-border);
    background: var(--k-canvas);
  }
  h2 {
    margin: 0;
    padding: 8px 10px 4px;
    color: var(--k-muted);
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.06em;
    text-transform: uppercase;
  }
  ul {
    display: flex;
    flex-direction: column;
    gap: 4px;
    margin: 0;
    padding: 0 8px;
    list-style: none;
  }
  .card {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    padding: 6px 8px;
    border: 1px solid transparent;
    border-left: 4px solid var(--repo);
    border-radius: 4px;
    background: var(--k-surface);
    color: inherit;
    font: inherit;
    text-align: left;
    cursor: pointer;
  }
  .card:hover {
    background: var(--k-raised);
  }
  .card:focus-visible {
    outline: 1px solid var(--k-accent);
  }
  .card.chosen {
    border-color: var(--repo);
    background: color-mix(in srgb, var(--repo) 18%, var(--k-surface));
  }
  .icon {
    flex: none;
    width: 14px;
    height: 14px;
    fill: none;
    stroke: var(--repo);
    stroke-width: 1.5;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
  .text {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }
  .repo {
    overflow: hidden;
    color: var(--repo);
    font-weight: 600;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .counts {
    color: var(--k-muted);
    font-size: 11.5px;
  }
</style>

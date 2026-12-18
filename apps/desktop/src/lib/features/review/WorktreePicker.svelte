<!-- Which checkout the lane on screen reviews, and the worktree the agent just made when it is offered. It lives beside
     the list of lanes, not over the review: it has to be there when the lane has nothing to review, which is when the
     author needs it, and it never moves the terminal. -->
<script lang="ts">
  import type { Checkout } from "../../platform/review";
  import type { Notice } from "./elsewhere";
  import type { Picker } from "./following";
  import { t } from "../../i18n/language.svelte";

  let {
    picker,
    offered,
    note,
    onPick,
    onAccept,
    elsewhere = null,
    onElsewhere = () => {},
    whole = null,
    onWhole = () => {},
  }: {
    picker: Picker | null;
    offered: Checkout | null;
    /** What happened to the checkout that was reviewed, if it is gone. */
    note: string | null;
    /** A checkout's root, or null for "Follow terminal". */
    onPick: (root: string | null) => void;
    onAccept: () => void;
    /** The work of the lane's agent is in another repo. */
    elsewhere?: Notice | null;
    /** True to review it here, false to dismiss the notice. */
    onElsewhere?: (review: boolean) => void;
    /** What the switch to the whole branch says, or null when there is no review to switch. */
    whole?: string | null;
    onWhole?: () => void;
  } = $props();

  const FOLLOW = "";
  const repoName = ({ repo }: Notice) => repo.mainRoot.slice(repo.mainRoot.lastIndexOf("/") + 1);
  const branchName = ({ checkout }: Notice) => checkout.branch ?? checkout.name ?? t("review.mainCheckout");
  const label = (checkout: Checkout, p: Picker) => {
    const head = checkout.branch ?? (checkout.detached ? t("review.detached", { head: checkout.detached }) : t("review.noBranch"));
    const marks = [checkout.root === p.terminal ? t("review.terminal") : null, p.fresh.includes(checkout.root) ? t("review.new") : null];
    return [`${checkout.name ?? t("review.mainCheckout")} · ${head}`, ...marks.filter((mark) => mark !== null)].join(" · ");
  };
</script>

{#if offered || elsewhere || note || picker || whole}
  <section class="worktrees" aria-label={t("review.worktreeReviewed")}>
    {#if offered}
      <div class="offer" role="status">
        <span>{t("review.newWorktree", { name: offered.name ?? t("review.mainCheckout") })}</span>
        <button type="button" onclick={onAccept}>{t("review.reviewIt")}</button>
      </div>
    {/if}
    {#if elsewhere}
      {@const [before, after] = t("review.changesIn", { repo: "\0" }).split("\0")}
      <div class="offer elsewhere" role="status">
        <span title="{repoName(elsewhere)} · {branchName(elsewhere)}">{before}<b>{repoName(elsewhere)}</b>{after} · {branchName(elsewhere)}</span>
        <button type="button" onclick={() => onElsewhere(true)}>{t("review.reviewIt")}</button>
        <button type="button" class="quiet" onclick={() => onElsewhere(false)}>{t("review.dismiss")}</button>
      </div>
    {/if}
    {#if note}<p class="note" role="status">{note}</p>{/if}
    {#if picker}
      <label>
        <span>{t("review.reviewingIn", { repo: picker.repoName })}</span>
        <select
          value={picker.chosen ? picker.reviewed : FOLLOW}
          onchange={(event) => onPick(event.currentTarget.value === FOLLOW ? null : event.currentTarget.value)}
        >
          {#if picker.home === null}<option value={FOLLOW}>{t("review.followTerminal")}</option>{/if}
          {#each picker.checkouts as checkout (checkout.root)}
            <option value={checkout.root}>{label(checkout, picker)}</option>
          {/each}
        </select>
      </label>
    {/if}
    {#if whole}
      <!-- Here too: after a mark there may be nothing over the terminal. A click leaves the focus in the terminal. -->
      <button type="button" class="whole" onmousedown={(event) => event.preventDefault()} onclick={onWhole}>{whole}</button>
    {/if}
  </section>
{/if}

<style>
  .worktrees {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 8px;
    border-top: 1px solid var(--k-border);
    font: 12px system-ui, sans-serif;
  }
  label {
    display: flex;
    flex-direction: column;
    gap: 2px;
    color: var(--k-muted);
  }
  select {
    min-width: 0;
    padding: 4px;
    border: 1px solid var(--k-border);
    border-radius: 4px;
    background: var(--k-canvas);
    color: var(--k-text);
    font: inherit;
  }
  select:focus-visible,
  button:focus-visible {
    outline: none;
    border-color: var(--k-accent);
  }
  .offer {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 6px;
    border: 1px solid var(--k-accent);
    border-radius: 6px;
    background: var(--k-raised);
  }
  .offer span {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  /* Both names matter and the column is narrow: they take the lines they need, over the buttons. */
  .elsewhere {
    flex-wrap: wrap;
    justify-content: flex-start;
  }
  .elsewhere span {
    flex: 1 0 100%;
    overflow-wrap: anywhere;
    white-space: normal;
  }
  button {
    flex: none;
    padding: 2px 10px;
    border: 1px solid var(--k-border);
    border-radius: 4px;
    background: var(--k-accent-strong);
    color: var(--k-text);
    font: inherit;
    cursor: pointer;
  }
  button:hover {
    background: var(--k-accent);
  }
  .whole {
    padding: 4px 10px;
  }
  .whole,
  .quiet {
    background: var(--k-raised);
  }
  .whole:hover,
  .quiet:hover {
    border-color: var(--k-accent);
    background: var(--k-raised);
  }
  .note {
    margin: 0;
    color: var(--k-muted);
  }
</style>

<!-- Which checkout the lane on screen reviews, and the worktree the agent just made when it is offered. It lives beside
     the list of lanes, not over the review: it has to be there when the lane has nothing to review, which is when the
     author needs it, and it never moves the terminal. -->
<script lang="ts">
  import type { Checkout } from "../../platform/review";
  import type { Picker } from "./following";

  let {
    picker,
    offered,
    note,
    onPick,
    onAccept,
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
    /** What the switch to the whole branch says, or null when there is no review to switch. */
    whole?: string | null;
    onWhole?: () => void;
  } = $props();

  const FOLLOW = "";
  const label = (checkout: Checkout, p: Picker) => {
    const head = checkout.branch ?? (checkout.detached ? `detached ${checkout.detached}` : "no branch");
    const marks = [checkout.root === p.terminal ? "terminal" : null, p.fresh.includes(checkout.root) ? "new" : null];
    return [`${checkout.name ?? "main checkout"} · ${head}`, ...marks.filter((mark) => mark !== null)].join(" · ");
  };
</script>

{#if offered || note || picker || whole}
  <section class="worktrees" aria-label="Worktree reviewed">
    {#if offered}
      <div class="offer" role="status">
        <span>New worktree: {offered.name ?? "main checkout"}</span>
        <button type="button" onclick={onAccept}>Review it</button>
      </div>
    {/if}
    {#if note}<p class="note" role="status">{note}</p>{/if}
    {#if picker}
      <label>
        <span>Reviewing in {picker.repoName}</span>
        <select
          value={picker.chosen ? picker.reviewed : FOLLOW}
          onchange={(event) => onPick(event.currentTarget.value === FOLLOW ? null : event.currentTarget.value)}
        >
          <option value={FOLLOW}>Follow terminal</option>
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
    background: var(--k-raised);
  }
  .whole:hover {
    border-color: var(--k-accent);
    background: var(--k-raised);
  }
  .note {
    margin: 0;
    color: var(--k-muted);
  }
</style>

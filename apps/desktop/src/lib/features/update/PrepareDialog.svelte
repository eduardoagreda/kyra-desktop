<!-- The steps before installing an update: who is still working, and what was asked to save. -->
<script lang="ts">
  import NotesDialog from "../dialog/NotesDialog.svelte";
  import { t } from "../../i18n/language.svelte";
  import type { LaneAgent } from "./agents";
  import type { Preparation } from "./preparing";

  let {
    view,
    onWait,
    onStop,
    onAskToo,
    onGoOn,
    onKeepWaiting,
    onClose,
  }: {
    view: Preparation;
    onWait: () => void;
    onStop: () => void;
    onAskToo: (ids: string[]) => void;
    onGoOn: () => void;
    onKeepWaiting: () => void;
    onClose: () => void;
  } = $props();

  const step = $derived(view.step);
  const title = $derived(step.at === "choose" ? t("update.choose.title") : step.at === "ready" ? t("update.ready") : t("update.saving"));
  const of = (ids: string[]) => view.agents.filter((a) => ids.includes(a.id));
  const names = (ids: string[]) =>
    of(ids)
      .map((a) => a.lane)
      .join(", ");
  const others = $derived(view.agents.filter((a) => a.kind === "other"));
  const state = (a: LaneAgent) => {
    if (a.kind === "other") return t("update.notAsked");
    if (a.kind === "unknown") return t("update.state.unknown");
    return view.needs.includes(a.id) ? t("update.state.needs") : t("update.state.working");
  };

  // A key never chooses to stop or to go on: the dialog can come up while the person types.
  const confirm = () => {
    if (step.at === "ready") onClose();
  };
  const cancel = () => {
    if (step.at === "ready") onClose();
    else if (step.at === "choose") onWait();
  };
</script>

{#snippet row(a: LaneAgent, says: string | null)}
  <span>{a.lane} · {a.name}{says === null ? "" : ` · ${says}`}</span>
{/snippet}

{#if step.at !== "waiting"}
  <NotesDialog id="prepare-title" {title} notes={[]} onConfirm={confirm} onCancel={cancel}>
    {#snippet intro()}
      {#if step.at === "choose"}
        <ul>
          {#each view.agents.filter((a) => a.kind !== "free") as a (a.id)}
            <li>{@render row(a, state(a))}</li>
          {/each}
        </ul>
        {#if step.stopping}
          {#if step.stopping.ids.length > 0}<p>{t("update.stopping", { lanes: names(step.stopping.ids) })}</p>{/if}
          {#each of(step.stopping.notInterrupted) as a (a.id)}<p>{t("update.notInterrupted", { lane: a.lane })}</p>{/each}
        {/if}
        {#each of(step.notStopped ?? []) as a (a.id)}<p>{t("update.notStopped", { lane: a.lane })}</p>{/each}
        <p class="note">{t("update.background")}</p>
      {:else if step.at === "saving"}
        <ul>
          {#each of(step.pending) as a (a.id)}
            <li>{@render row(a, null)}</li>
          {/each}
          {#each of(step.unasked) as a (a.id)}
            <li>
              {@render row(a, t("update.state.unknown"))}
              <button type="button" onclick={() => onAskToo([a.id])}>{t("update.askToo")}</button>
            </li>
          {/each}
          {#each others as a (a.id)}
            <li>{@render row(a, state(a))}</li>
          {/each}
        </ul>
        {#each of(step.late) as a (a.id)}<p class="warning">{t("update.late", { lane: a.lane })}</p>{/each}
        <p class="note">{t("update.background")}</p>
      {/if}
    {/snippet}
    {#snippet buttons()}
      {#if step.at === "choose"}
        <button type="button" class="primary" onclick={onWait}>{t("update.wait")}</button>
        <button type="button" onclick={onStop}>{t("update.stop")}</button>
      {:else if step.at === "ready"}
        <button type="button" class="primary" onclick={onClose}>{t("dialog.done")}</button>
      {:else if step.at === "saving"}
        {#if step.late.length > 0}
          <button type="button" class="primary" onclick={onKeepWaiting}>{t("update.keepWaiting")}</button>
        {/if}
        {#if step.late.length > 0 || step.unasked.length > 0}
          <button type="button" onclick={onGoOn}>{t("update.goOn")}</button>
        {/if}
      {/if}
    {/snippet}
  </NotesDialog>
{/if}

<style>
  ul {
    margin: 4px 0;
    padding: 0;
    overflow-y: auto;
    list-style: none;
  }
  li {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    margin: 4px 0;
    overflow-wrap: anywhere;
  }
  li button {
    flex: none;
    padding: 2px 10px;
    border: 1px solid var(--k-border);
    border-radius: 4px;
    background: var(--k-raised);
    color: inherit;
  }
  p {
    margin: 4px 0;
  }
  .warning {
    font-weight: 600;
  }
  .note {
    margin-top: 12px;
    color: var(--k-muted);
  }
</style>

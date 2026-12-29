<!-- The steps before installing an update: a dialog asks what to do with who is still working; a card, which leaves Kyra
     free, says how each agent is saving. -->
<script lang="ts">
  import FloatingCard from "../dialog/FloatingCard.svelte";
  import NotesDialog from "../dialog/NotesDialog.svelte";
  import StateIcon from "./StateIcon.svelte";
  import { t } from "../../i18n/language.svelte";
  import type { LaneAgent } from "./agents";
  import type { Preparation } from "./preparing";

  let {
    view,
    onWait,
    onStop,
    onAskToo,
    onGoOn,
    onHide,
  }: {
    view: Preparation;
    onWait: () => void;
    onStop: () => void;
    onAskToo: (ids: string[]) => void;
    onGoOn: () => void;
    onHide: () => void;
  } = $props();

  const step = $derived(view.step);
  const of = (ids: string[]) => view.agents.filter((a) => ids.includes(a.id));
  const names = (ids: string[]) =>
    of(ids)
      .map((a) => a.lane)
      .join(", ");
  const state = (a: LaneAgent) => {
    if (a.kind === "other") return t("update.notAsked");
    if (a.kind === "unknown") return t("update.state.unknown");
    return view.needs.includes(a.id) ? t("update.state.needs") : t("update.state.working");
  };
  type Saving = Extract<Preparation["step"], { at: "saving" }>;
  type Says = { icon: "done" | "running" | "pending" | "warning"; text: string | null };
  /** What the card says of a lane. A lane that failed is also pending while it is tried again. */
  const saved = (step: Saving, a: LaneAgent): Says => {
    if (a.kind === "other") return { icon: "pending", text: t("update.notAsked") };
    if (step.failed.includes(a.id) || step.leftOut.includes(a.id)) return { icon: "warning", text: t("update.state.failed") };
    if (step.done.includes(a.id)) return { icon: "done", text: t("update.state.saved") };
    if (step.late.includes(a.id) || step.passed.includes(a.id)) return { icon: "warning", text: t("update.state.late") };
    if (step.pending.includes(a.id)) return { icon: "running", text: t("update.state.saving") };
    return a.kind === "unknown" ? { icon: "warning", text: t("update.state.unknown") } : { icon: "pending", text: null };
  };

  // A key never chooses to stop or to go on: the dialog can come up while the person types.
  const confirm = () => {};
</script>

<!-- Waiting has nothing on screen, and once it is ready the install has its own. -->
{#if step.at === "choose"}
  <NotesDialog id="prepare-title" title={t("update.choose.title")} notes={[]} onConfirm={confirm} onCancel={onWait}>
    {#snippet intro()}
      <ul>
        {#each view.agents.filter((a) => a.kind !== "free") as a (a.id)}
          <li>{a.lane} · {a.name} · {state(a)}</li>
        {/each}
      </ul>
      {#if step.stopping}
        {#if step.stopping.ids.length > 0}<p>{t("update.stopping", { lanes: names(step.stopping.ids) })}</p>{/if}
        {#each of(step.stopping.notInterrupted) as a (a.id)}<p>{t("update.notInterrupted", { lane: a.lane })}</p>{/each}
      {/if}
      {#each of(step.notStopped ?? []) as a (a.id)}<p>{t("update.notStopped", { lane: a.lane })}</p>{/each}
      <p class="note">{t("update.background")}</p>
    {/snippet}
    {#snippet buttons()}
      <button type="button" class="primary" onclick={onWait}>{t("update.wait")}</button>
      <button type="button" onclick={onStop}>{t("update.stop")}</button>
    {/snippet}
  </NotesDialog>
{:else if step.at === "saving"}
  <FloatingCard id="prepare-title" title={t("update.saving")}>
    <ul>
      {#each view.agents as a (a.id)}
        {@const says = saved(step, a)}
        <li>
          <StateIcon state={says.icon} />
          <span class="who">{a.lane} · {a.name}</span>
          {#if says.text !== null}<span class="says">{says.text}</span>{/if}
          {#if step.unasked.includes(a.id)}
            <button type="button" onclick={() => onAskToo([a.id])}>{t("update.askToo")}</button>
          {/if}
        </li>
      {/each}
    </ul>
    <p class="note">{t("update.background")}</p>
    {#snippet buttons()}
      <button type="button" onclick={onHide}>{t("update.progress.hide")}</button>
      {#if step.late.length > 0 || step.unasked.length > 0 || step.failed.length > 0}
        <button type="button" class="primary" onclick={onGoOn}>{t("update.goOn")}</button>
      {/if}
    {/snippet}
  </FloatingCard>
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
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 8px;
    margin: 6px 0;
    overflow-wrap: anywhere;
  }
  /* Too wide for the line, it goes under it, at the same edge. */
  li button {
    flex: none;
    margin-left: auto;
    padding: 2px 10px;
    border: 1px solid var(--k-border);
    border-radius: 4px;
    background: var(--k-raised);
    color: inherit;
  }
  p {
    margin: 4px 0;
  }
  .who {
    flex: 1 0 auto;
    max-width: calc(100% - 24px);
  }
  .says {
    color: var(--k-muted);
  }
  .note {
    margin-top: 10px;
    color: var(--k-muted);
    font-size: 12px;
  }
</style>

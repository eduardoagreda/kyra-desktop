// The steps between a ready package and the install: whether to wait for busy agents or stop them, then asking every
// agent to save what it learned. Nothing is written to a busy agent unless the person chose to stop it, and nothing to
// a lane whose program is not a recognized agent. Time comes from the events. Pure.

import { anyBusy, INTERRUPT, type LaneAgent } from "./agents";

/** How long a closed dialog waits for busy agents before it comes back. */
export const WAIT_MS = 30 * 60 * 1000;
/** How long the agents have to save before the unfinished ones are called late. */
export const SAVE_MS = 2 * 60 * 1000;

export type Step =
  | {
      at: "choose";
      agents: LaneAgent[]; // some busy: Wait / Stop and install
      /** Set once the person chose to stop: who was interrupted, and who could not be. */
      stopping?: { ids: string[]; notInterrupted: string[] };
    }
  | { at: "waiting"; until: number } // dialog closed
  | {
      at: "saving";
      asked: string[];
      pending: string[];
      late: string[];
      since: number;
      /** The last look at the lanes. */
      agents: LaneAgent[];
      /** Of each asked agent not done: that it was seen busy, or that the last look had it free. */
      seen: Record<string, "busy" | "free">;
    }
  | { at: "ready" };

export type Event =
  | { kind: "packageReady"; agents: LaneAgent[]; now: number }
  | { kind: "wait"; now: number }
  | { kind: "stop"; now: number }
  | { kind: "tick"; agents: LaneAgent[]; now: number }
  | { kind: "askToo"; ids: string[] }
  | { kind: "goOn" };

export type Effect = { kind: "interrupt"; id: string; name: string } | { kind: "ask"; id: string } | { kind: "show" } | { kind: "hide" };

type Result = { step: Step; effects: Effect[] };
type Choose = Extract<Step, { at: "choose" }>;
type Saving = Extract<Step, { at: "saving" }>;

const asks = (ids: string[]): Effect[] => ids.map((id) => ({ kind: "ask", id }));
const freeIds = (agents: LaneAgent[]) => agents.filter((a) => a.kind === "free").map((a) => a.id);

function startSaving(agents: LaneAgent[], now: number): Result {
  const ids = freeIds(agents);
  return { step: { at: "saving", asked: ids, pending: ids, late: [], since: now, agents, seen: {} }, effects: asks(ids) };
}

function choosing(step: Choose, agents: LaneAgent[], now: number): Result {
  const notInterrupted = step.stopping?.notInterrupted ?? [];
  if (!anyBusy(agents.filter((a) => !notInterrupted.includes(a.id)))) return startSaving(agents, now);
  const here = (id: string) => agents.some((a) => a.id === id && a.kind !== "other");
  const stopping = step.stopping && { ids: step.stopping.ids.filter(here), notInterrupted: notInterrupted.filter(here) };
  return { step: { at: "choose", agents, ...(stopping && { stopping }) }, effects: [] };
}

/** Interrupts the busy agents not interrupted yet: a second Esc can mean something else to an agent. */
function stop(step: Choose): Result {
  const done = step.stopping?.ids ?? [];
  const busy = step.agents.filter((a) => a.kind === "busy" && !done.includes(a.id));
  const targets = busy.filter((a) => a.name in INTERRUPT);
  const stopping = {
    ids: [...done, ...targets.map((a) => a.id)],
    notInterrupted: step.agents.filter((a) => a.kind === "busy" && !(a.name in INTERRUPT)).map((a) => a.id),
  };
  return { step: { ...step, stopping }, effects: targets.map(({ id, name }) => ({ kind: "interrupt", id, name })) };
}

function saving(step: Saving, agents: LaneAgent[], now: number): Result {
  // A lane closed or an agent that exited leaves every list.
  const kinds = new Map(agents.filter((a) => a.kind !== "other").map((a) => [a.id, a.kind]));
  const asked = step.asked.filter((id) => kinds.has(id));
  const seen: Saving["seen"] = {};

  /** Whether an asked agent is still to finish, noting what this look says of it. */
  const unfinished = (id: string) => {
    const kind = kinds.get(id);
    if (kind === undefined) return false;
    const before = step.seen[id];
    if (kind === "free" && before) return false;
    if (kind === "busy" || kind === "free") seen[id] = kind;
    else if (before === "busy") seen[id] = before;
    return true;
  };

  let pending = step.pending.filter(unfinished);
  let late = step.late.filter(unfinished);
  const effects: Effect[] = [];

  if (now - step.since >= SAVE_MS) {
    // An agent that reports no state can never be seen to finish: the time is all it gets.
    const unfinishedLate = pending.filter((id) => kinds.get(id) !== "unknown");
    pending = [];
    if (unfinishedLate.length > 0) {
      late = [...late, ...unfinishedLate];
      effects.push({ kind: "show" });
    }
  }

  // Free now and not asked yet: it was busy, or it was not there before.
  const unasked = freeIds(agents).filter((id) => !asked.includes(id));
  effects.push(...asks(unasked));
  asked.push(...unasked);
  pending = [...pending, ...unasked];

  if (pending.length === 0 && late.length === 0) return { step: { at: "ready" }, effects };
  return { step: { ...step, asked, pending, late, agents, seen }, effects };
}

/** The unknown lanes the person chose, of those still unknown at the last look. */
function askToo(step: Saving, ids: string[]): Result {
  const chosen = step.agents.filter((a) => a.kind === "unknown" && ids.includes(a.id) && !step.asked.includes(a.id)).map((a) => a.id);
  return { step: { ...step, asked: [...step.asked, ...chosen], pending: [...step.pending, ...chosen] }, effects: asks(chosen) };
}

/** The next step and what to do now. An event that means nothing to the step changes nothing. */
export function prepare(step: Step | null, ev: Event): Result {
  if (step === null) {
    if (ev.kind !== "packageReady") throw new Error(`the steps start with packageReady, not ${ev.kind}`);
    if (!anyBusy(ev.agents)) return startSaving(ev.agents, ev.now);
    // The dialog may have been hidden while downloading.
    return { step: { at: "choose", agents: ev.agents }, effects: [{ kind: "show" }] };
  }

  const same: Result = { step, effects: [] };
  switch (step.at) {
    case "choose":
      if (ev.kind === "tick") return choosing(step, ev.agents, ev.now);
      if (ev.kind === "stop") return stop(step);
      if (ev.kind === "wait") return { step: { at: "waiting", until: ev.now + WAIT_MS }, effects: [{ kind: "hide" }] };
      return same;
    case "waiting": {
      if (ev.kind !== "tick") return same;
      if (!anyBusy(ev.agents)) {
        const next = startSaving(ev.agents, ev.now);
        return { step: next.step, effects: [{ kind: "show" }, ...next.effects] };
      }
      return ev.now >= step.until ? { step: { at: "choose", agents: ev.agents }, effects: [{ kind: "show" }] } : same;
    }
    case "saving":
      if (ev.kind === "tick") return saving(step, ev.agents, ev.now);
      if (ev.kind === "askToo") return askToo(step, ev.ids);
      if (ev.kind === "goOn" && step.late.length > 0) return { step: { at: "ready" }, effects: [] };
      return same;
    case "ready":
      return same;
  }
}

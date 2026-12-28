// The steps between a ready package and the install: whether to wait for busy agents or stop them, then asking every
// agent to save what it learned. Nothing is written to a busy agent unless the person chose to stop it, and nothing to
// a lane whose program is not a recognized agent. Time comes from the events. Pure.

import { anyBusy, INTERRUPT, type LaneAgent } from "./agents";

/** How long a closed dialog waits for busy agents before it comes back. */
export const WAIT_MS = 30 * 60 * 1000;
/** How long an agent has to save, from the moment it was asked, before it is called late. */
export const SAVE_MS = 2 * 60 * 1000;
/** How long interrupted agents have to say they stopped before the choice comes back. */
export const STOP_MS = 30 * 1000;

/** What holds for the whole preparation, whichever step it is at. */
export type Kept = {
  /** Every agent ever asked: none is asked twice. */
  asked: string[];
  /** When each of them was asked. */
  askedAt: Record<string, number>;
  /** The asked ones that finished. */
  done: string[];
  /** Interrupted and not seen free since: none of them is interrupted again. */
  interrupted: string[];
  /** Unknown lanes the person went on without. */
  skipped: string[];
};

export type Step =
  | {
      at: "choose";
      agents: LaneAgent[]; // some busy: Wait / Stop and install
      kept: Kept;
      /** Set once the person chose to stop: who is being stopped, who cannot be, and until when to wait. */
      stopping?: { ids: string[]; notInterrupted: string[]; until: number };
      /** The agents still busy when the time to stop them ran out. */
      notStopped?: string[];
    }
  | { at: "waiting"; until: number; kept: Kept } // dialog closed
  | ({
      at: "saving";
      pending: string[];
      late: string[];
      /** Unknown lanes not asked: they hold the install until the person asks them or goes on. */
      unasked: string[];
      /** The last look at the lanes. */
      agents: LaneAgent[];
      /** Of each asked agent not done: that it was seen busy, or that the last look had it free. */
      seen: Record<string, "busy" | "free">;
    } & Kept)
  | { at: "ready" };

export type Event =
  | { kind: "packageReady"; agents: LaneAgent[]; now: number } | { kind: "wait"; now: number }
  | { kind: "stop"; now: number } | { kind: "tick"; agents: LaneAgent[]; now: number }
  | { kind: "askToo"; ids: string[]; now: number } | { kind: "goOn" };

export type Effect = { kind: "interrupt"; id: string; name: string } | { kind: "ask"; id: string } | { kind: "show" } | { kind: "hide" };

type Result = { step: Step; effects: Effect[] };
type Choose = Extract<Step, { at: "choose" }>;
type Saving = Extract<Step, { at: "saving" }>;

const SHOW: Effect = { kind: "show" };
const asks = (ids: string[]): Effect[] => ids.map((id) => ({ kind: "ask", id }));
const unaskedFree = (agents: LaneAgent[], kept: Kept) => agents.filter((a) => a.kind === "free" && !kept.asked.includes(a.id)).map((a) => a.id);
const unaskedUnknown = (agents: LaneAgent[], kept: Kept) =>
  agents.filter((a) => a.kind === "unknown" && !kept.asked.includes(a.id) && !kept.skipped.includes(a.id)).map((a) => a.id);
/** The asked agents not done yet. */
const open = (kept: Kept) => kept.asked.filter((id) => !kept.done.includes(id));

function ask(kept: Kept, ids: string[], now: number): Kept {
  return { ...kept, asked: [...kept.asked, ...ids], askedAt: { ...kept.askedAt, ...Object.fromEntries(ids.map((id) => [id, now])) } };
}

function keptOf({ asked, askedAt, done, interrupted, skipped }: Saving): Kept {
  return { asked, askedAt, done, interrupted, skipped };
}

/** An agent seen free may be interrupted again. */
function forgetFree(kept: Kept, agents: LaneAgent[]): Kept {
  return { ...kept, interrupted: kept.interrupted.filter((id) => !agents.some((a) => a.id === id && a.kind === "free")) };
}

function startSaving(before: Kept, agents: LaneAgent[], now: number): Result {
  const fresh = unaskedFree(agents, before);
  const kept = ask(before, fresh, now);
  const pending = open(kept).filter((id) => agents.some((a) => a.id === id && a.kind !== "other"));
  const step: Step = { at: "saving", ...kept, pending, late: [], unasked: unaskedUnknown(agents, kept), agents, seen: {} };
  return { step, effects: asks(fresh) };
}

function choosing(step: Choose, agents: LaneAgent[], now: number): Result {
  const kept = forgetFree(step.kept, agents);
  if (!anyBusy(agents)) return startSaving(kept, agents, now);
  const busy = agents.filter((a) => a.kind === "busy").map((a) => a.id);
  const { stopping, notStopped } = step;
  if (stopping && now >= stopping.until) return { step: { at: "choose", agents, kept, notStopped: busy }, effects: [SHOW] };
  const here = (id: string) => agents.some((a) => a.id === id && a.kind !== "other");
  return {
    step: {
      at: "choose",
      agents,
      kept,
      ...(stopping && { stopping: { ...stopping, ids: stopping.ids.filter(here), notInterrupted: stopping.notInterrupted.filter(here) } }),
      ...(notStopped && { notStopped: notStopped.filter((id) => busy.includes(id)) }),
    },
    effects: [],
  };
}

/** Interrupts the busy agents, but none twice (a second Esc can mean something else to an agent) and none that is
 * saving what it was asked to save. */
function stop(step: Choose, now: number): Result {
  const { kept, agents, stopping } = step;
  const saving = open(kept);
  const busy = agents.filter((a) => a.kind === "busy");
  const targets = busy.filter((a) => a.name in INTERRUPT && !kept.interrupted.includes(a.id) && !saving.includes(a.id));
  const interrupted = [...kept.interrupted, ...targets.map((a) => a.id)];
  const next: Choose = {
    at: "choose",
    agents,
    kept: { ...kept, interrupted },
    stopping: {
      ids: busy.filter((a) => interrupted.includes(a.id)).map((a) => a.id),
      notInterrupted: busy.filter((a) => !interrupted.includes(a.id)).map((a) => a.id),
      until: stopping && targets.length === 0 ? stopping.until : now + STOP_MS,
    },
  };
  return { step: next, effects: targets.map(({ id, name }) => ({ kind: "interrupt", id, name })) };
}

function saving(step: Saving, agents: LaneAgent[], now: number): Result {
  let kept = forgetFree(keptOf(step), agents);
  // Working, and never asked: the install cannot go on over it.
  if (agents.some((a) => a.kind === "busy" && !kept.asked.includes(a.id))) return { step: { at: "choose", agents, kept }, effects: [SHOW] };

  const kinds = new Map(agents.filter((a) => a.kind !== "other").map((a) => [a.id, a.kind]));
  const expired = (id: string) => now - kept.askedAt[id] >= SAVE_MS;
  const seen: Saving["seen"] = {};
  const finished = open(kept).filter((id) => {
    const kind = kinds.get(id);
    if (kind === undefined) return false;
    const before = step.seen[id];
    if (kind === "free" && before) return true;
    if (kind === "busy" || kind === "free") seen[id] = kind;
    else if (before === "busy") seen[id] = before;
    // An agent that reports no state can never be seen to finish: the time is all it gets.
    return kind === "unknown" && expired(id);
  });

  const fresh = unaskedFree(agents, kept);
  kept = ask({ ...kept, done: [...kept.done, ...finished] }, fresh, now);
  // A lane that is gone holds nothing, and is waited for again if it comes back.
  const here = open(kept).filter((id) => kinds.has(id));
  const pending = here.filter((id) => !expired(id));
  const late = here.filter(expired);
  const unasked = unaskedUnknown(agents, kept);

  const effects = [...(late.some((id) => !step.late.includes(id)) ? [SHOW] : []), ...asks(fresh)];
  if (here.length === 0 && unasked.length === 0) return { step: { at: "ready" }, effects };
  return { step: { at: "saving", ...kept, pending, late, unasked, agents, seen }, effects };
}

/** The unknown lanes the person chose, of those still unknown and not asked at the last look. */
function askToo(step: Saving, ids: string[], now: number): Result {
  const chosen = step.unasked.filter((id) => ids.includes(id));
  const kept = ask(keptOf(step), chosen, now);
  const unasked = step.unasked.filter((id) => !chosen.includes(id));
  return { step: { ...step, ...kept, pending: [...step.pending, ...chosen], unasked }, effects: asks(chosen) };
}

/** Goes on over the late agents, or without the unknown lanes; agents still within their time are waited for. */
function goOn(step: Saving): Result {
  if (step.late.length === 0 && step.unasked.length === 0) return { step, effects: [] };
  if (step.late.length > 0 || step.pending.length === 0) return { step: { at: "ready" }, effects: [] };
  return { step: { ...step, skipped: [...step.skipped, ...step.unasked], unasked: [] }, effects: [] };
}

/** The next step and what to do now. An event that means nothing to the step changes nothing. */
export function prepare(step: Step | null, ev: Event): Result {
  if (step === null) {
    if (ev.kind !== "packageReady") throw new Error(`the steps start with packageReady, not ${ev.kind}`);
    const kept: Kept = { asked: [], askedAt: {}, done: [], interrupted: [], skipped: [] };
    const next: Result = anyBusy(ev.agents) ? { step: { at: "choose", agents: ev.agents, kept }, effects: [] } : startSaving(kept, ev.agents, ev.now);
    // The dialog may have been hidden while downloading.
    return { step: next.step, effects: [SHOW, ...next.effects] };
  }

  const same: Result = { step, effects: [] };
  switch (step.at) {
    case "choose":
      if (ev.kind === "tick") return choosing(step, ev.agents, ev.now);
      if (ev.kind === "stop") return stop(step, ev.now);
      if (ev.kind === "wait") return { step: { at: "waiting", until: ev.now + WAIT_MS, kept: step.kept }, effects: [{ kind: "hide" }] };
      return same;
    case "waiting": {
      if (ev.kind !== "tick") return same;
      const kept = forgetFree(step.kept, ev.agents);
      if (!anyBusy(ev.agents)) {
        const next = startSaving(kept, ev.agents, ev.now);
        return { step: next.step, effects: [SHOW, ...next.effects] };
      }
      if (ev.now >= step.until) return { step: { at: "choose", agents: ev.agents, kept }, effects: [SHOW] };
      return { step: { ...step, kept }, effects: [] };
    }
    case "saving":
      if (ev.kind === "tick") return saving(step, ev.agents, ev.now);
      if (ev.kind === "askToo") return askToo(step, ev.ids, ev.now);
      if (ev.kind === "goOn") return goOn(step);
      return same;
    case "ready":
      return same;
  }
}

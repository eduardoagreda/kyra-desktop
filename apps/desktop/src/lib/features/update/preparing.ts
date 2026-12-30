// Runs the steps before installing an update: looks at the lanes, feeds `prepare`, writes what it decides and says what
// to draw. Nothing is kept on disk: after Kyra closes, the offer starts over.

import { t } from "../../i18n/language.svelte";
import type { SessionInfo } from "../../platform/protocol";
import type { ReviewTimers } from "../review/review";
import { INTERRUPT, laneAgents, type LaneAgent } from "./agents";
import { ASK_ENTER_MS, askBytes } from "./ask";
import { prepare, unaskedUnknown, type Event, type Kept, type Step } from "./prepare";

/** Two looks closer than this are one look as far as an agent finishing goes. */
export const LOOK_APART_MS = 4_000;

export type Preparation = {
  step: Step;
  /** The lanes as last looked at. */
  agents: LaneAgent[];
  /** The ones waiting for an answer of the person. */
  needs: string[];
  /** Whether its dialog is wanted on screen. */
  shown: boolean;
};

export type PreparingDeps = {
  sessions: () => Promise<SessionInfo[]>;
  laneName: (session: SessionInfo) => string;
  input: (id: string, data: Uint8Array) => Promise<void>;
  /** The request the person wrote; empty is the default one. */
  request: () => string;
  now: () => number;
  timers: ReviewTimers;
  show: (preparation: Preparation | null) => void;
  notify: (message: string) => void;
};

/** How the asks of a step went: `failed` are the lanes the write itself failed for; one that was no longer fit to be
 * written to is in neither. */
type Asked = { sent: string[]; failed: string[] };

/** What was not written did not happen: that lane is asked, or interrupted, at a later look. */
function unwritten(step: Step, asks: string[], interrupts: string[], asked: Asked): Step {
  if (step.at === "ready") return step;
  const without = (ids: string[], gone: string[]) => ids.filter((id) => !gone.includes(id));
  const strip = <T extends Kept>(kept: T): T => ({
    ...kept,
    asked: without(kept.asked, asks),
    askedAt: Object.fromEntries(Object.entries(kept.askedAt).filter(([id]) => !asks.includes(id))),
    interrupted: without(kept.interrupted, interrupts),
    failed: [...without(kept.failed, [...asked.sent, ...asked.failed]), ...asked.failed],
  });
  if (step.at === "saving") {
    const kept = strip(step);
    return { ...kept, pending: without(step.pending, asks), unasked: unaskedUnknown(step.agents, kept) };
  }
  return { ...step, kept: strip(step.kept) };
}

/** For a look that follows another too closely: two free looks in a row say an agent finished, so an asked agent not
 * seen working counts as saying nothing. */
function tooSoon(step: Step, agents: LaneAgent[]): LaneAgent[] {
  if (step.at === "ready") return agents;
  const kept = step.at === "saving" ? step : step.kept;
  const open = (id: string) => kept.asked.includes(id) && !kept.done.includes(id) && kept.seen[id] !== "busy";
  return agents.map((a) => (a.kind === "free" && open(a.id) ? { ...a, kind: "unknown" } : a));
}

export function createPreparing(deps: PreparingDeps) {
  let step: Step | null = null;
  let seen: { agents: LaneAgent[]; needs: string[] } = { agents: [], needs: [] };
  let shown = false;
  /** The number of each agent's status at the last look, and at the look that found it had saved. */
  let changes = new Map<string, number>();
  let saved = new Map<string, number>();
  /** What was known when the card of the saving was hidden: it comes back when something new needs the person. */
  let hidden: { ids: string[]; moving: boolean } | null = null;
  /** When the last look that counts was taken. */
  let counted = 0;
  /** Looks and writes run one after another. */
  let queue: Promise<unknown> = Promise.resolve();
  let jobs = 0;

  /** What the saving needs of the person, and whether some agent is still expected to finish by itself. */
  const needed = (saving: Extract<Step, { at: "saving" }>) => ({
    ids: [...saving.late, ...saving.unasked, ...saving.failed],
    moving: saving.late.length > 0 || saving.pending.some((id) => !saving.failed.includes(id)),
  });

  function comeBack() {
    if (hidden === null || step === null) return;
    const before = hidden;
    if (step.at === "saving") {
      const now = needed(step);
      if (now.ids.every((id) => before.ids.includes(id)) && (now.moving || !before.moving)) return;
    }
    shown = true;
    hidden = null;
  }

  const publish = () => deps.show(step && { step, ...seen, shown });
  const listFailed = (cause: unknown) => deps.notify(t("workspace.error.list", { error: cause instanceof Error ? cause.message : String(cause) }));

  function serial(job: () => Promise<void>): Promise<void> {
    jobs++;
    const run = queue.then(job).finally(() => jobs--);
    queue = run.catch(() => {});
    return run;
  }

  async function look(): Promise<typeof seen> {
    const sessions = await deps.sessions();
    changes = new Map(sessions.flatMap((s) => (s.agent ? [[s.id, s.agent.change]] : [])));
    return {
      agents: laneAgents(sessions, deps.laneName),
      needs: sessions.filter((s) => s.agent?.state === "blocked").map((s) => s.id),
    };
  }

  /** The lanes of `ids` that a look taken now still finds fit to be written to. */
  async function fit(ids: string[], kinds: LaneAgent["kind"][]): Promise<LaneAgent[]> {
    try {
      return (await look()).agents.filter((a) => ids.includes(a.id) && kinds.includes(a.kind));
    } catch (cause) {
      console.error("session_list failed", cause);
      return [];
    }
  }

  /** The ids that were written to. */
  async function write(agents: LaneAgent[], bytes: (agent: LaneAgent) => Uint8Array): Promise<string[]> {
    const written = await Promise.all(
      agents.map(async (agent) => {
        try {
          await deps.input(agent.id, bytes(agent));
          return [agent.id];
        } catch (cause) {
          console.error("session_write failed", cause);
          return [];
        }
      }),
    );
    return written.flat();
  }

  /** Every text, then every Enter, each only to a lane that is still fit for it. */
  async function ask(ids: string[], unknownToo: boolean): Promise<Asked> {
    const kinds: LaneAgent["kind"][] = unknownToo ? ["free", "unknown"] : ["free"];
    const [line, enter] = askBytes(deps.request());
    const failed: string[] = [];
    const type = async (to: string[], bytes: Uint8Array) => {
      const lanes = await fit(to, kinds);
      const written = await write(lanes, () => bytes);
      failed.push(...lanes.map((a) => a.id).filter((id) => !written.includes(id)));
      return written;
    };
    const typed = await type(ids, line);
    if (typed.length === 0) return { sent: [], failed };
    await new Promise<void>((resolve) => void deps.timers.setTimer(resolve, ASK_ENTER_MS));
    return { sent: await type(typed, enter), failed };
  }

  /** An agent that saved is remembered as it was then: what it does while others save is not saved. */
  function noteSaved(now: Step) {
    const done = now.at === "ready" ? seen.agents.filter((a) => a.kind === "free").map((a) => a.id) : now.at === "saving" ? now.done : now.kept.done;
    for (const id of done) {
      const change = changes.get(id);
      if (change !== undefined && !saved.has(id)) saved.set(id, change);
    }
  }

  /** Whether everything it meant to write was written, but for the lanes already named as failing. */
  async function apply(event: Event): Promise<boolean> {
    const before = step?.at;
    const failing = step?.at === "saving" ? step.failed : [];
    const next = prepare(step, event);
    step = next.step;
    noteSaved(step);
    const asks: string[] = [];
    const interrupts: string[] = [];
    for (const effect of next.effects) {
      if (effect.kind === "ask") asks.push(effect.id);
      else if (effect.kind === "interrupt") interrupts.push(effect.id);
      else {
        shown = effect.kind === "show";
        hidden = null;
      }
    }
    if (step.at === "ready" && before !== "ready") shown = true;
    comeBack();
    publish();
    if (asks.length === 0 && interrupts.length === 0) return true;

    const asked = asks.length > 0 ? await ask(asks, event.kind === "askToo") : { sent: [], failed: [] };
    const stopped = interrupts.length > 0 ? await write(await fit(interrupts, ["busy"]), (a) => INTERRUPT[a.name]) : [];
    counted = deps.now();
    const notAsked = asks.filter((id) => !asked.sent.includes(id));
    const notStopped = interrupts.filter((id) => !stopped.includes(id));
    step = unwritten(step, notAsked, notStopped, asked);
    comeBack();
    publish();
    return notAsked.every((id) => failing.includes(id)) && notStopped.length === 0;
  }

  /** A look at the lanes, as the clock's or as the person's asking for the dialog back; whether all it meant to write
   * was written, as `apply` counts it. */
  async function tick(kind: "tick" | "back" = "tick"): Promise<boolean> {
    seen = await look();
    if (step === null) return true;
    const now = deps.now();
    const soon = now - counted < LOOK_APART_MS;
    if (!soon) counted = now;
    return apply({ kind, agents: soon ? tooSoon(step, seen.agents) : seen.agents, now });
  }

  /** A press that may write: the lanes are looked at first. One that goes on over agents (`over`) is dropped when that
   * look left an agent unasked: the dialog now shows it, and the press was not about it. */
  const act = (event: () => Event, over = false) =>
    serial(async () => {
      if (step === null) return;
      try {
        const written = await tick();
        if (over && !written) return;
      } catch (cause) {
        listFailed(cause);
        return;
      }
      // That look may have ended the steps, and closed them: the press is then about nothing.
      if (step === null || step.at === "ready") return;
      await apply(event());
    });

  return {
    /** "Update": starts the steps, or brings their dialog back. Rejects when they cannot start: nothing is under way
     * then, and the caller says why. */
    start: () =>
      serial(async () => {
        if (step === null) {
          seen = await look();
          saved = new Map();
          counted = deps.now();
          await apply({ kind: "packageReady", agents: seen.agents, now: counted });
          return;
        }
        try {
          // Asked for early: the wait ends now, at the time it is.
          if (step.at === "waiting") await tick("back");
          shown = true;
          hidden = null;
          publish();
        } catch (cause) {
          listFailed(cause);
        }
      }),

    /** The lane refresh, every few seconds. One that comes while something is being written is dropped. */
    refresh(): Promise<void> {
      if (step === null || step.at === "ready" || jobs > 0) return Promise.resolve();
      return serial(async () => {
        try {
          await tick();
        } catch (cause) {
          // Nothing is known of the lanes; only the wait ends by the clock, which writes nothing.
          console.error("session_list failed", cause);
          const now = deps.now();
          if (step?.at === "waiting" && now >= step.until) await apply({ kind: "tick", agents: seen.agents, now });
        }
      });
    },

    wait: () =>
      serial(async () => {
        if (step !== null) await apply({ kind: "wait", now: deps.now() });
      }),
    stop: () => act(() => ({ kind: "stop", now: deps.now() })),
    askToo: (ids: string[]) => act(() => ({ kind: "askToo", ids, now: deps.now() })),
    goOn: () => act(() => ({ kind: "goOn" }), true),

    /** Takes the card of the saving out of the way; the saving goes on. */
    hide() {
      if (step?.at !== "saving") return;
      shown = false;
      hidden = needed(step);
      publish();
    },

    /** Each agent that saved, with the number its status had then. Kept after `close`. */
    saved: (): ReadonlyMap<string, number> => saved,

    /** Closing the last step ends the preparation. */
    close() {
      if (step?.at !== "ready") return;
      step = null;
      publish();
    },
  };
}

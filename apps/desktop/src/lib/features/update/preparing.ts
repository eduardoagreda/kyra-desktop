// Runs the steps before installing an update: looks at the lanes, feeds `prepare`, writes what it decides and says what
// to draw. Nothing is kept on disk: after Kyra closes, the offer starts over.

import { t } from "../../i18n/language.svelte";
import type { SessionInfo } from "../../platform/protocol";
import type { ReviewTimers } from "../review/review";
import { INTERRUPT, laneAgents, type LaneAgent } from "./agents";
import { ASK_ENTER_MS, askBytes } from "./ask";
import { prepare, type Event, type Kept, type Step } from "./prepare";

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

/** What was not written did not happen: that lane is asked, or interrupted, at a later look. */
function unwritten(step: Step, asks: string[], interrupts: string[]): Step {
  if (step.at === "ready") return step;
  const without = (ids: string[], gone: string[]) => ids.filter((id) => !gone.includes(id));
  const strip = <T extends Kept>(kept: T): T => ({
    ...kept,
    asked: without(kept.asked, asks),
    askedAt: Object.fromEntries(Object.entries(kept.askedAt).filter(([id]) => !asks.includes(id))),
    interrupted: without(kept.interrupted, interrupts),
  });
  if (step.at === "saving") return { ...strip(step), pending: without(step.pending, asks) };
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
  /** "Keep waiting" hid the dialog: it comes back once nobody is late. */
  let keeping = false;
  /** When the last look that counts was taken. */
  let counted = 0;
  /** Looks and writes run one after another. */
  let queue: Promise<unknown> = Promise.resolve();
  let jobs = 0;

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
          console.error("session_input failed", cause);
          return [];
        }
      }),
    );
    return written.flat();
  }

  /** Every text, then every Enter, each only to a lane that is still fit for it. */
  async function ask(ids: string[], unknownToo: boolean): Promise<string[]> {
    const kinds: LaneAgent["kind"][] = unknownToo ? ["free", "unknown"] : ["free"];
    const [line, enter] = askBytes(deps.request());
    const typed = await write(await fit(ids, kinds), () => line);
    if (typed.length === 0) return [];
    await new Promise<void>((resolve) => void deps.timers.setTimer(resolve, ASK_ENTER_MS));
    return write(await fit(typed, kinds), () => enter);
  }

  /** Whether everything it meant to write was written. */
  async function apply(event: Event): Promise<boolean> {
    const before = step?.at;
    const next = prepare(step, event);
    step = next.step;
    const asks: string[] = [];
    const interrupts: string[] = [];
    for (const effect of next.effects) {
      if (effect.kind === "ask") asks.push(effect.id);
      else if (effect.kind === "interrupt") interrupts.push(effect.id);
      else {
        shown = effect.kind === "show";
        keeping = false;
      }
    }
    if (step.at === "ready" && before !== "ready") shown = true;
    if (keeping && (step.at !== "saving" || step.late.length === 0)) {
      shown = true;
      keeping = false;
    }
    publish();
    if (asks.length === 0 && interrupts.length === 0) return true;

    const sent = asks.length > 0 ? await ask(asks, event.kind === "askToo") : [];
    const stopped = interrupts.length > 0 ? await write(await fit(interrupts, ["busy"]), (a) => INTERRUPT[a.name]) : [];
    counted = deps.now();
    const notAsked = asks.filter((id) => !sent.includes(id));
    const notStopped = interrupts.filter((id) => !stopped.includes(id));
    step = unwritten(step, notAsked, notStopped);
    publish();
    return notAsked.length === 0 && notStopped.length === 0;
  }

  /** A look at the lanes, as the clock's or as the person's asking for the dialog back; whether all it meant to write
   * was written. */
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
          counted = deps.now();
          await apply({ kind: "packageReady", agents: seen.agents, now: counted });
          return;
        }
        try {
          // Asked for early: the wait ends now, at the time it is.
          if (step.at === "waiting") await tick("back");
          shown = true;
          keeping = false;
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

    /** Keeps waiting for the late agents, out of the way. */
    keepWaiting() {
      if (step?.at !== "saving" || step.late.length === 0) return;
      shown = false;
      keeping = true;
      publish();
    },

    /** Closing the last step ends the preparation. */
    close() {
      if (step?.at !== "ready") return;
      step = null;
      publish();
    },
  };
}

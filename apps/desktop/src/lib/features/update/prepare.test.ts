import { expect, test } from "vitest";
import type { LaneAgent } from "./agents";
import { prepare, SAVE_MS, WAIT_MS, type Effect, type Event, type Step } from "./prepare";

type Kind = LaneAgent["kind"];

const agent = (id: string, kind: Kind, name = "claude"): LaneAgent => ({ id, lane: `lane ${id}`, name, kind });
const ready = (agents: LaneAgent[], now = 0): Event => ({ kind: "packageReady", agents, now });
const tick = (now: number, ...agents: LaneAgent[]): Event => ({ kind: "tick", agents, now });

/** The step after the events, and the effects of all of them in order. */
function run(...events: Event[]): { step: Step; effects: Effect[] } {
  let step: Step | null = null;
  const effects: Effect[] = [];
  for (const event of events) {
    const next = prepare(step, event);
    step = next.step;
    effects.push(...next.effects);
  }
  return { step: step as Step, effects };
}

/** The effects of the last event alone. */
const last = (...events: Event[]) => prepare(run(...events.slice(0, -1)).step, events[events.length - 1]).effects;
const ask = (id: string): Effect => ({ kind: "ask", id });
const asks = (effects: Effect[]) => effects.flatMap((e) => (e.kind === "ask" ? [e.id] : []));

test("the waits are thirty minutes and two", () => {
  expect([WAIT_MS, SAVE_MS]).toEqual([1_800_000, 120_000]);
});

test("a ready package with a busy agent asks the person, and writes nothing", () => {
  const agents = [agent("a", "busy"), agent("b", "free")];
  expect(run(ready(agents))).toEqual({ step: { at: "choose", agents }, effects: [{ kind: "show" }] });
});

test("a ready package with none busy asks every free agent, and no other lane", () => {
  const { step, effects } = run(ready([agent("a", "free"), agent("b", "unknown"), agent("c", "other", "vim"), agent("d", "free")], 5));
  expect(effects).toEqual([ask("a"), ask("d")]);
  expect(step).toMatchObject({ at: "saving", asked: ["a", "d"], pending: ["a", "d"], late: [], since: 5 });
});

test("a second ready package changes nothing", () => {
  const first = run(ready([agent("a", "free")]));
  expect(prepare(first.step, ready([agent("a", "free")], 9))).toEqual({ step: first.step, effects: [] });
});

test("only a ready package starts the steps", () => {
  expect(() => prepare(null, tick(0))).toThrow("packageReady");
});

test("waiting closes the dialog for up to thirty minutes", () => {
  const events: Event[] = [ready([agent("a", "busy")]), { kind: "wait", now: 100 }];
  expect(run(...events).step).toEqual({ at: "waiting", until: 100 + WAIT_MS });
  expect(last(...events)).toEqual([{ kind: "hide" }]);
});

test("while waiting, the dialog comes back to save once no agent is busy", () => {
  const events: Event[] = [ready([agent("a", "busy")]), { kind: "wait", now: 0 }, tick(10, agent("a", "free"))];
  expect(last(...events)).toEqual([{ kind: "show" }, ask("a")]);
  expect(run(...events).step).toMatchObject({ at: "saving", since: 10 });
});

test("the wait runs out by the clock, with no tick before the deadline, and the same choice comes back", () => {
  const busy = agent("a", "busy");
  const start: Event[] = [ready([busy]), { kind: "wait", now: 0 }];
  expect(run(...start, tick(WAIT_MS - 1, busy)).step).toEqual({ at: "waiting", until: WAIT_MS });
  expect(run(...start, tick(WAIT_MS, busy)).step).toEqual({ at: "choose", agents: [busy] });
  expect(last(...start, tick(WAIT_MS, busy))).toEqual([{ kind: "show" }]);
});

test("a choice left open goes on to save once the agents finish by themselves", () => {
  const events = [ready([agent("a", "busy")]), tick(1, agent("a", "free"))];
  expect(run(...events).step).toMatchObject({ at: "saving" });
  expect(last(...events)).toEqual([ask("a")]);
});

test("stop interrupts every busy agent and saves once none is busy", () => {
  const looked = ready([agent("a", "busy"), agent("b", "busy", "codex"), agent("c", "free")]);
  const stop: Event = { kind: "stop", now: 1 };
  expect(last(looked, stop)).toEqual([
    { kind: "interrupt", id: "a", name: "claude" },
    { kind: "interrupt", id: "b", name: "codex" },
  ]);
  const still = tick(2, agent("a", "free"), agent("b", "busy", "codex"), agent("c", "free"));
  expect(run(looked, stop, still).step).toMatchObject({ at: "choose", stopping: { ids: ["a", "b"], notInterrupted: [] } });
  expect(last(looked, stop, still)).toEqual([]);
  const done = tick(3, agent("a", "free"), agent("b", "free", "codex"), agent("c", "free"));
  expect(last(looked, stop, still, done)).toEqual([ask("a"), ask("b"), ask("c")]);
});

test("stop pressed again interrupts nobody twice, and a newly busy agent once", () => {
  const events: Event[] = [ready([agent("a", "busy")]), { kind: "stop", now: 1 }];
  expect(last(...events, { kind: "stop", now: 2 })).toEqual([]);
  expect(last(...events, tick(3, agent("a", "busy"), agent("b", "busy")), { kind: "stop", now: 4 })).toEqual([
    { kind: "interrupt", id: "b", name: "claude" },
  ]);
});

test("a busy agent with no known interruption is listed, not interrupted and not asked", () => {
  const stranger = agent("x", "busy", "stranger");
  const looked = ready([stranger, agent("a", "busy")]);
  const stop: Event = { kind: "stop", now: 1 };
  expect(last(looked, stop)).toEqual([{ kind: "interrupt", id: "a", name: "claude" }]);
  expect(run(looked, stop).step).toMatchObject({ stopping: { ids: ["a"], notInterrupted: ["x"] } });
  const events = [looked, stop, tick(2, stranger, agent("a", "free"))];
  expect(last(...events)).toEqual([ask("a")]);
  expect(run(...events).step).toMatchObject({ at: "saving", asked: ["a"] });
  // Once it finishes by itself it is free, and every free agent is asked.
  expect(last(...events, tick(3, agent("x", "free", "stranger"), agent("a", "free")))).toEqual([ask("x")]);
});

test("asking unknown lanes too writes to the chosen ones only", () => {
  const events: Event[] = [ready([agent("a", "free"), agent("u", "unknown"), agent("v", "unknown")]), { kind: "askToo", ids: ["u", "u", "a", "gone"] }];
  expect(last(...events)).toEqual([ask("u")]);
  expect(run(...events).step).toMatchObject({ asked: ["a", "u"], pending: ["a", "u"] });
});

test("an_agent_that_became_busy_is_not_written_to", () => {
  const events: Event[] = [ready([agent("u", "unknown"), agent("a", "free")]), tick(1, agent("u", "busy"), agent("a", "busy"))];
  expect(last(...events, { kind: "askToo", ids: ["u"] })).toEqual([]);
  const waited: Event[] = [ready([agent("a", "busy"), agent("b", "free")]), { kind: "wait", now: 0 }];
  expect(last(...waited, tick(1, agent("a", "free"), agent("b", "busy")))).toEqual([]);
});

test("an_agent_is_asked_once", () => {
  const free = agent("a", "free");
  const { effects } = run(
    ready([free, agent("u", "unknown")]),
    { kind: "askToo", ids: ["u"] },
    { kind: "askToo", ids: ["u"] },
    tick(1, agent("a", "busy"), agent("u", "unknown")),
    tick(2, free, agent("u", "free")),
    tick(3, free, agent("u", "free")),
    ready([free], 4),
  );
  expect(asks(effects)).toEqual(["a", "u"]);
});

test("an agent is done when it is free after having been busy", () => {
  const events = [ready([agent("a", "free")]), tick(1, agent("a", "busy"))];
  expect(run(...events).step).toMatchObject({ pending: ["a"] });
  expect(run(...events, tick(2, agent("a", "free"))).step).toEqual({ at: "ready" });
});

test("an agent never seen busy is done when it is free two ticks in a row", () => {
  const events = [ready([agent("a", "free")]), tick(1, agent("a", "free"))];
  expect(run(...events).step).toMatchObject({ at: "saving", pending: ["a"] });
  expect(run(...events, tick(2, agent("a", "free"))).step).toEqual({ at: "ready" });
  const broken = [...events, tick(2, agent("a", "unknown")), tick(3, agent("a", "free"))];
  expect(run(...broken).step).toMatchObject({ pending: ["a"] });
});

test("with nobody to ask, the next tick is ready", () => {
  expect(run(ready([]), tick(1)).step).toEqual({ at: "ready" });
});

test("an unknown agent that was asked too is done at two minutes", () => {
  const unknown = agent("u", "unknown");
  const events: Event[] = [ready([unknown, agent("a", "free")]), { kind: "askToo", ids: ["u"] }, tick(1, unknown, agent("a", "free")), tick(2, unknown, agent("a", "free"))];
  expect(run(...events, tick(SAVE_MS - 1, unknown, agent("a", "free"))).step).toMatchObject({ at: "saving", pending: ["u"] });
  expect(run(...events, tick(SAVE_MS, unknown, agent("a", "free"))).step).toEqual({ at: "ready" });
});

test("at two minutes the unfinished are late, the dialog shows, and the person may go on", () => {
  const busy = agent("a", "busy");
  const events = [ready([agent("a", "free")]), tick(SAVE_MS, busy)];
  expect(run(...events).step).toMatchObject({ at: "saving", pending: [], late: ["a"] });
  expect(last(...events)).toEqual([{ kind: "show" }]);
  expect(last(...events, tick(SAVE_MS + 1, busy))).toEqual([]);
  expect(run(...events, { kind: "goOn" }).step).toEqual({ at: "ready" });
});

test("a person who keeps waiting is ready when the late agent finishes", () => {
  const events = [ready([agent("a", "free")]), tick(SAVE_MS, agent("a", "busy")), tick(SAVE_MS + 1, agent("a", "free"))];
  expect(run(...events).step).toEqual({ at: "ready" });
});

test("going on does nothing while nobody is late", () => {
  const first = run(ready([agent("a", "free")]));
  expect(prepare(first.step, { kind: "goOn" })).toEqual({ step: first.step, effects: [] });
});

test.each([
  ["a lane closed", []],
  ["an agent that exited, another program in front", [agent("a", "other", "vim")]],
])("%s leaves every list and nothing is written to it", (_, gone) => {
  const chosen = run(ready([agent("a", "busy"), agent("b", "busy")]), tick(1, ...gone, agent("b", "busy")));
  expect(prepare(chosen.step, { kind: "stop", now: 2 }).effects).toEqual([{ kind: "interrupt", id: "b", name: "claude" }]);

  const stopping = run(ready([agent("a", "busy"), agent("b", "busy")]), { kind: "stop", now: 1 }, tick(2, ...gone, agent("b", "busy")));
  expect(stopping.step).toMatchObject({ stopping: { ids: ["b"] } });

  const saving = run(ready([agent("a", "free"), agent("b", "free")]), tick(1, ...gone, agent("b", "busy")));
  expect(saving.step).toMatchObject({ asked: ["b"], pending: ["b"], late: [] });
  const late = run(ready([agent("a", "free")]), tick(SAVE_MS, agent("a", "busy")), tick(SAVE_MS + 1, ...gone));
  expect(late.step).toEqual({ at: "ready" });

  const unknown = run(ready([agent("a", "unknown")]), tick(1, ...gone));
  expect(prepare(unknown.step, { kind: "askToo", ids: ["a"] }).effects).toEqual([]);
});

test("once ready, nothing more happens", () => {
  const done = run(ready([]), tick(1));
  for (const event of [tick(2, agent("a", "free")), { kind: "askToo", ids: ["a"] }, { kind: "stop", now: 3 }] as Event[]) {
    expect(prepare(done.step, event)).toEqual({ step: { at: "ready" }, effects: [] });
  }
});

/** Mulberry32: the same seed gives the same sequence, so a failure can be run again. */
function random(seed: number) {
  let state = seed;
  return (below: number) => {
    state = (state + 0x6d2b79f5) | 0;
    let t = Math.imul(state ^ (state >>> 15), 1 | state);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return (((t ^ (t >>> 14)) >>> 0) % below);
  };
}

test("over random sequences of events, every write is allowed and every free agent is asked before ready", () => {
  const ids = ["a", "b", "c", "d"];
  const kinds: Kind[] = ["busy", "free", "free", "unknown", "other"];
  const reached = { ready: 0, asks: 0, interrupts: 0 };

  for (let seed = 1; seed <= 2000; seed++) {
    const next = random(seed);
    const lanes = () => ids.flatMap((id) => (next(5) === 0 ? [] : [agent(id, kinds[next(kinds.length)])]));
    let look = lanes();
    let now = 0;
    let step: Step | null = null;
    /** Lanes asked whose agent has not left since. */
    const asked = new Set<string>();
    let event: Event = ready(look, now);

    for (let i = 0; i < 60; i++) {
      const at = `seed ${seed}, event ${i}`;
      if (event.kind === "tick" || event.kind === "packageReady") {
        look = event.agents;
        for (const id of [...asked]) if (!look.some((a) => a.id === id && a.kind !== "other")) asked.delete(id);
      }
      const result: { step: Step; effects: Effect[] } = prepare(step, event);
      step = result.step;
      for (const effect of result.effects) {
        if (effect.kind !== "ask" && effect.kind !== "interrupt") continue;
        const target = look.find((a) => a.id === effect.id);
        if (effect.kind === "interrupt") {
          reached.interrupts++;
          expect([event.kind, target?.kind], at).toEqual(["stop", "busy"]);
        } else {
          reached.asks++;
          const chosen = event.kind === "askToo" && event.ids.includes(effect.id);
          expect(target?.kind, at).toBe(chosen ? "unknown" : "free");
          expect(asked.has(effect.id), at).toBe(false);
          asked.add(effect.id);
        }
      }
      if (step.at === "ready") {
        reached.ready++;
        const unasked = look.filter((a) => a.kind === "free" && !asked.has(a.id));
        expect(unasked, at).toEqual([]);
        break;
      }

      now += next(4) === 0 ? next(WAIT_MS) : next(SAVE_MS / 4);
      const choice = next(10);
      if (choice === 0) event = { kind: "wait", now };
      else if (choice === 1) event = { kind: "stop", now };
      else if (choice === 2) event = { kind: "askToo", ids: ids.filter(() => next(2) === 0) };
      else if (choice === 3) event = { kind: "goOn" };
      else event = tick(now, ...(next(2) === 0 ? look : lanes()));
    }
  }

  expect(reached.ready).toBeGreaterThan(500);
  expect(reached.asks).toBeGreaterThan(500);
  expect(reached.interrupts).toBeGreaterThan(100);
});

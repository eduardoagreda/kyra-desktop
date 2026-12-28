import { expect, test } from "vitest";
import type { LaneAgent } from "./agents";
import { prepare, SAVE_MS, STOP_MS, WAIT_MS, type Effect, type Event, type Step } from "./prepare";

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

test("the waits are thirty minutes, two and half a minute", () => {
  expect([WAIT_MS, SAVE_MS, STOP_MS]).toEqual([1_800_000, 120_000, 30_000]);
});

test("a ready package with a busy agent asks the person, and writes nothing", () => {
  const agents = [agent("a", "busy"), agent("b", "free")];
  expect(run(ready(agents))).toMatchObject({ step: { at: "choose", agents }, effects: [{ kind: "show" }] });
});

test("a ready package with none busy asks every free agent, and no other lane", () => {
  const { step, effects } = run(ready([agent("a", "free"), agent("b", "unknown"), agent("c", "other", "vim"), agent("d", "free")], 5));
  expect(effects).toEqual([{ kind: "show" }, ask("a"), ask("d")]);
  expect(step).toMatchObject({ at: "saving", asked: ["a", "d"], pending: ["a", "d"], late: [], unasked: ["b"], askedAt: { a: 5, d: 5 } });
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
  expect(run(...events).step).toMatchObject({ at: "waiting", until: 100 + WAIT_MS });
  expect(last(...events)).toEqual([{ kind: "hide" }]);
});

test("while waiting, the dialog comes back to save once no agent is busy", () => {
  const events: Event[] = [ready([agent("a", "busy")]), { kind: "wait", now: 0 }, tick(10, agent("a", "free"))];
  expect(last(...events)).toEqual([{ kind: "show" }, ask("a")]);
  expect(run(...events).step).toMatchObject({ at: "saving", askedAt: { a: 10 } });
});

test("the wait runs out by the clock, with no tick before the deadline, and the same choice comes back", () => {
  const busy = agent("a", "busy");
  const start: Event[] = [ready([busy]), { kind: "wait", now: 0 }];
  expect(run(...start, tick(WAIT_MS - 1, busy)).step).toMatchObject({ at: "waiting", until: WAIT_MS });
  expect(run(...start, tick(WAIT_MS, busy)).step).toMatchObject({ at: "choose", agents: [busy] });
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

test("a busy agent with no known interruption is listed, not interrupted and never asked while busy", () => {
  const stranger = agent("x", "busy", "stranger");
  const looked = ready([stranger, agent("a", "busy")]);
  const stop: Event = { kind: "stop", now: 0 };
  expect(last(looked, stop)).toEqual([{ kind: "interrupt", id: "a", name: "claude" }]);
  expect(run(looked, stop).step).toMatchObject({ stopping: { ids: ["a"], notInterrupted: ["x"] } });
  const events = [looked, stop, tick(2, stranger, agent("a", "free"))];
  expect(last(...events)).toEqual([]);
  const over = tick(STOP_MS, stranger, agent("a", "free"));
  expect(run(...events, over).step).toMatchObject({ at: "choose", notStopped: ["x"] });
  expect(last(...events, over, tick(STOP_MS + 1, agent("x", "free", "stranger"), agent("a", "free")))).toEqual([ask("x"), ask("a")]);
});

test("an interruption that is never reported brings the choice back after half a minute", () => {
  const busy = agent("a", "busy");
  const events: Event[] = [ready([busy, agent("b", "free")]), { kind: "stop", now: 10 }];
  expect(run(...events, tick(10 + STOP_MS - 1, busy, agent("b", "free"))).step).toMatchObject({ stopping: { ids: ["a"] } });
  const over = [...events, tick(10 + STOP_MS, busy, agent("b", "free"))];
  const { step } = run(...over);
  expect(step).toMatchObject({ at: "choose", notStopped: ["a"] });
  expect(step).not.toHaveProperty("stopping");
  expect(last(...over)).toEqual([{ kind: "show" }]);
  expect(last(...over, tick(10 + STOP_MS + 1, busy))).toEqual([]);
  expect(last(...over, { kind: "wait", now: 50_000 })).toEqual([{ kind: "hide" }]);
  // The second Stop has nobody new to interrupt, and waits its own half minute.
  const again: Event[] = [...over, { kind: "stop", now: 60_000 }];
  expect(last(...again)).toEqual([]);
  expect(run(...again, tick(60_000 + STOP_MS - 1, busy)).step).toMatchObject({ stopping: { ids: ["a"] } });
  expect(run(...again, tick(60_000 + STOP_MS, busy)).step).toMatchObject({ notStopped: ["a"] });
});

test("an interrupted agent is not interrupted again, even after waiting, unless it was seen free", () => {
  const busy = agent("a", "busy");
  const other = agent("b", "busy");
  const waited: Event[] = [ready([busy, other]), { kind: "stop", now: 0 }, { kind: "wait", now: 1 }, tick(WAIT_MS + 1, busy, other)];
  expect(last(...waited, { kind: "stop", now: WAIT_MS + 2 })).toEqual([]);
  const freed: Event[] = [ready([busy, other]), { kind: "stop", now: 0 }, { kind: "wait", now: 1 }, tick(2, agent("a", "free"), other), tick(3, busy, other), tick(WAIT_MS + 1, busy, other)];
  expect(last(...freed, { kind: "stop", now: WAIT_MS + 2 })).toEqual([{ kind: "interrupt", id: "a", name: "claude" }]);
});

test("asking unknown lanes too writes to the chosen ones only", () => {
  const events: Event[] = [ready([agent("a", "free"), agent("u", "unknown"), agent("v", "unknown")]), { kind: "askToo", ids: ["u", "u", "a", "gone"], now: 0 }];
  expect(last(...events)).toEqual([ask("u")]);
  expect(run(...events).step).toMatchObject({ asked: ["a", "u"], pending: ["a", "u"] });
});

test("an_agent_that_became_busy_is_not_written_to", () => {
  const events: Event[] = [ready([agent("u", "unknown"), agent("a", "free")]), tick(1, agent("u", "busy"), agent("a", "busy"))];
  expect(last(...events, { kind: "askToo", ids: ["u"], now: 2 })).toEqual([]);
  const waited: Event[] = [ready([agent("a", "busy"), agent("b", "free")]), { kind: "wait", now: 0 }];
  expect(last(...waited, tick(1, agent("a", "free"), agent("b", "busy")))).toEqual([]);
});

test("a busy agent that was never asked brings the choice back, and earlier asks are not repeated", () => {
  const events: Event[] = [ready([agent("a", "free")]), tick(1, agent("a", "busy"), agent("n", "busy"), agent("c", "free"))];
  expect(run(...events).step).toMatchObject({ at: "choose" });
  expect(last(...events)).toEqual([{ kind: "show" }]);
  // Stop does not reach an agent that is saving what it was asked to save.
  expect(last(...events, { kind: "stop", now: 2 })).toEqual([{ kind: "interrupt", id: "n", name: "claude" }]);
  const back = tick(3, agent("a", "free"), agent("n", "free"), agent("c", "free"));
  expect(last(...events, back)).toEqual([ask("n"), ask("c")]);
  expect(run(...events, back).step).toMatchObject({ at: "saving", pending: ["n", "c"], done: ["a"], askedAt: { a: 0, n: 3, c: 3 } });
});

test("an_agent_is_asked_once", () => {
  const free = agent("a", "free");
  const { effects } = run(
    ready([free, agent("u", "unknown")]),
    { kind: "askToo", ids: ["u"], now: 0 },
    { kind: "askToo", ids: ["u"], now: 0 },
    tick(1, agent("a", "busy"), agent("u", "unknown")),
    tick(2, free, agent("u", "free")),
    tick(3, free, agent("u", "free")),
    ready([free], 4),
  );
  expect(asks(effects)).toEqual(["a", "u"]);
});

test.each([
  ["left the list", []],
  ["had another program in front", [agent("a", "other", "vim")]],
])("a lane that %s and came back is not asked again, and is still waited for", (_, gone) => {
  const events = [ready([agent("a", "free"), agent("b", "free")]), tick(1, ...gone, agent("b", "busy"))];
  expect(run(...events).step).toMatchObject({ pending: ["b"] });
  const back = [...events, tick(2, agent("a", "busy"), agent("b", "busy"))];
  expect(last(...back)).toEqual([]);
  expect(run(...back).step).toMatchObject({ at: "saving", pending: ["a", "b"] });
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

test("unknown lanes not asked hold ready until the person asks them or goes on", () => {
  const unknown = agent("u", "unknown");
  const only = [ready([unknown]), tick(1, unknown), tick(SAVE_MS * 2, unknown)];
  expect(run(...only).step).toMatchObject({ at: "saving", unasked: ["u"] });
  expect(run(...only, { kind: "goOn" }).step).toEqual({ at: "ready" });
  expect(last(...only, { kind: "askToo", ids: ["u"], now: SAVE_MS * 2 })).toEqual([ask("u")]);

  const withFree = [ready([unknown, agent("a", "free")]), tick(1, unknown, agent("a", "busy")), tick(2, unknown, agent("a", "free"))];
  expect(run(...withFree).step).toMatchObject({ at: "saving", pending: [], unasked: ["u"] });
  expect(run(...withFree, { kind: "goOn" }).step).toEqual({ at: "ready" });
});

test("going on without the unknown lanes still waits for the agents that are saving", () => {
  const unknown = agent("u", "unknown");
  const events: Event[] = [ready([unknown, agent("a", "free")]), { kind: "goOn" }];
  expect(run(...events).step).toMatchObject({ at: "saving", pending: ["a"], unasked: [] });
  expect(run(...events, tick(1, unknown, agent("a", "busy")), tick(2, unknown, agent("a", "free"))).step).toEqual({ at: "ready" });
});

test.each([
  ["at the choice", [] as Event[]],
  ["with the dialog closed", [{ kind: "wait", now: 1 }] as Event[]],
])("an asked agent that finishes %s and works again is interrupted", (_, then) => {
  const n = agent("n", "busy");
  const events: Event[] = [ready([agent("a", "free")]), tick(1, agent("a", "busy"), n), ...then, tick(2, agent("a", "free"), n), tick(WAIT_MS + 2, agent("a", "busy"), n)];
  expect(last(...events, { kind: "stop", now: 3 })).toEqual([
    { kind: "interrupt", id: "a", name: "claude" },
    { kind: "interrupt", id: "n", name: "claude" },
  ]);
});

test("stop leaves an asked agent alone for its two minutes only", () => {
  const events: Event[] = [ready([agent("a", "free")]), tick(1, agent("a", "busy"), agent("n", "busy"))];
  const early: Event = { kind: "stop", now: SAVE_MS - 1 };
  expect(last(...events, early)).toEqual([{ kind: "interrupt", id: "n", name: "claude" }]);
  expect(last(...events, early, { kind: "stop", now: SAVE_MS })).toEqual([{ kind: "interrupt", id: "a", name: "claude" }]);
});

test.each([
  ["works again", [agent("a", "busy")]],
  ["had its lane closed and a new agent in it works", [agent("a", "busy", "codex")]],
])("an agent that finished and %s holds the install, and is not asked again", (_, again) => {
  const b = agent("b", "busy");
  const events = [ready([agent("a", "free"), agent("b", "free")]), tick(1, agent("a", "busy"), b), tick(2, agent("a", "free"), b), tick(3, b), tick(4, ...again, agent("b", "free"))];
  expect(run(...events).step).toMatchObject({ at: "choose" });
  expect(last(...events)).toEqual([{ kind: "show" }]);
  const freed = [...events, tick(5, agent("a", "free"), agent("b", "free"))];
  expect(last(...freed)).toEqual([]);
  expect(run(...freed, tick(6, agent("a", "free"), agent("b", "free"))).step).toEqual({ at: "ready" });
});

test("going on passes over the late agents, not over one still within its time", () => {
  const a = agent("a", "busy");
  const events: Event[] = [ready([agent("a", "free")]), tick(SAVE_MS, a, agent("n", "free")), tick(SAVE_MS + 1, a, agent("n", "busy")), { kind: "goOn" }];
  expect(run(...events).step).toMatchObject({ at: "saving", pending: ["n"], late: [] });
  expect(last(...events, tick(SAVE_MS + 2, a, agent("n", "busy")))).toEqual([]);
  expect(run(...events, tick(SAVE_MS + 2, a, agent("n", "free"))).step).toEqual({ at: "ready" });
  // Once it finishes, what it does next holds the install again.
  const again = [...events, tick(SAVE_MS + 2, agent("a", "free"), agent("n", "busy")), tick(SAVE_MS + 3, a, agent("n", "busy"))];
  expect(run(...again).step).toMatchObject({ at: "choose" });
});

test("a late ask has its own two minutes", () => {
  const unknown = agent("u", "unknown");
  const busy = agent("a", "busy");
  const events: Event[] = [ready([unknown, agent("a", "free")]), tick(SAVE_MS, unknown, busy), { kind: "askToo", ids: ["u"], now: SAVE_MS + 5 }];
  expect(run(...events, tick(SAVE_MS * 2 + 4, unknown, busy)).step).toMatchObject({ pending: ["u"], late: ["a"] });
  expect(run(...events, tick(SAVE_MS * 2 + 5, unknown, busy)).step).toMatchObject({ pending: [], late: ["a"] });

  const arrived = [ready([agent("a", "free")]), tick(SAVE_MS, busy), tick(SAVE_MS + 1, busy, agent("n", "free"))];
  expect(run(...arrived, tick(SAVE_MS * 2, busy, agent("n", "busy"))).step).toMatchObject({ pending: ["n"], late: ["a"] });
  expect(run(...arrived, tick(SAVE_MS * 2 + 1, busy, agent("n", "busy"))).step).toMatchObject({ pending: [], late: ["a", "n"] });
});

test("with nobody to ask, the next tick is ready", () => {
  expect(run(ready([]), tick(1)).step).toEqual({ at: "ready" });
});

test("an unknown agent that was asked too is done at two minutes", () => {
  const unknown = agent("u", "unknown");
  const events: Event[] = [ready([unknown, agent("a", "free")]), { kind: "askToo", ids: ["u"], now: 0 }, tick(1, unknown, agent("a", "free")), tick(2, unknown, agent("a", "free"))];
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

test("going on does nothing while nobody is late and no unknown lane is left to ask", () => {
  const first = run(ready([agent("a", "free")]));
  expect(prepare(first.step, { kind: "goOn" })).toEqual({ step: first.step, effects: [] });
});

test.each([
  ["a lane closed", []],
  ["an agent that exited, another program in front", [agent("a", "other", "vim")]],
])("%s leaves the lists and nothing is written to it", (_, gone) => {
  const chosen = run(ready([agent("a", "busy"), agent("b", "busy")]), tick(1, ...gone, agent("b", "busy")));
  expect(prepare(chosen.step, { kind: "stop", now: 2 }).effects).toEqual([{ kind: "interrupt", id: "b", name: "claude" }]);

  const stopping = run(ready([agent("a", "busy"), agent("b", "busy")]), { kind: "stop", now: 1 }, tick(2, ...gone, agent("b", "busy")));
  expect(stopping.step).toMatchObject({ stopping: { ids: ["b"] } });

  const saving = run(ready([agent("a", "free"), agent("b", "free")]), tick(1, ...gone, agent("b", "busy")));
  expect(saving.step).toMatchObject({ pending: ["b"], late: [] });
  const late = run(ready([agent("a", "free")]), tick(SAVE_MS, agent("a", "busy")), tick(SAVE_MS + 1, ...gone));
  expect(late.step).toEqual({ at: "ready" });

  const unknown = run(ready([agent("a", "unknown")]), tick(1, ...gone));
  expect(prepare(unknown.step, { kind: "askToo", ids: ["a"], now: 0 }).effects).toEqual([]);
});

test("once ready, nothing more happens", () => {
  const done = run(ready([]), tick(1));
  for (const event of [tick(2, agent("a", "free")), { kind: "askToo", ids: ["a"], now: 0 }, { kind: "stop", now: 3 }] as Event[]) {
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

test("over random sequences of events, every write is allowed and nobody is left out or asked twice", () => {
  const ids = ["a", "b", "c", "d"];
  const kinds: Kind[] = ["busy", "free", "free", "unknown", "other"];
  const reached = { ready: 0, asks: 0, interrupts: 0, notStopped: 0, backToChoose: 0, held: 0 };

  for (let seed = 1; seed <= 3000; seed++) {
    const next = random(seed);
    const lanes = () => ids.flatMap((id) => (next(6) === 0 ? [] : [agent(id, kinds[next(kinds.length)])]));
    let look = lanes();
    let now = 0;
    let step: Step | null = null;
    const asked = new Set<string>();
    /** Unknown lanes the person went on without. */
    const skipped = new Set<string>();
    /** Named late when the person went on. */
    const wentOn = new Set<string>();
    /** Interrupted and not seen free since. */
    const interrupted = new Set<string>();
    let event: Event = ready(look, now);

    for (let i = 0; i < 60; i++) {
      const at = `seed ${seed}, event ${i}`;
      if (event.kind === "tick" || event.kind === "packageReady") {
        look = event.agents;
        for (const a of look) if (a.kind === "free") interrupted.delete(a.id);
      }
      const before: Step | null = step;
      if (event.kind === "goOn" && before?.at === "saving") {
        for (const id of before.unasked) skipped.add(id);
        for (const id of before.late) wentOn.add(id);
      }
      const result: { step: Step; effects: Effect[] } = prepare(step, event);
      step = result.step;
      for (const effect of result.effects) {
        if (effect.kind !== "ask" && effect.kind !== "interrupt") continue;
        const target = look.find((a) => a.id === effect.id);
        if (effect.kind === "interrupt") {
          reached.interrupts++;
          expect([event.kind, target?.kind], at).toEqual(["stop", "busy"]);
          expect(interrupted.has(effect.id), at).toBe(false);
          interrupted.add(effect.id);
        } else {
          reached.asks++;
          const chosen = event.kind === "askToo" && event.ids.includes(effect.id);
          expect(target?.kind, at).toBe(chosen ? "unknown" : "free");
          expect(asked.has(effect.id), at).toBe(false);
          asked.add(effect.id);
        }
      }
      if (before?.at === "saving" && step.at === "choose") reached.backToChoose++;
      if (step.at === "choose" && step.notStopped) reached.notStopped++;
      if (step.at === "saving" && step.unasked.length > 0) reached.held++;
      if (step.at === "ready") {
        reached.ready++;
        const left = look.filter((a) => !asked.has(a.id) && (a.kind === "free" || (a.kind === "unknown" && !skipped.has(a.id))));
        expect(left, at).toEqual([]);
        const working = look.filter((a) => a.kind === "busy" && !wentOn.has(a.id));
        expect(working, at).toEqual([]);
        break;
      }

      now += next(8) === 0 ? next(WAIT_MS) : next(SAVE_MS / 4);
      const choice = next(10);
      if (choice === 0) event = { kind: "wait", now };
      else if (choice === 1) event = { kind: "stop", now };
      else if (choice === 2) event = { kind: "askToo", ids: ids.filter(() => next(2) === 0), now };
      else if (choice === 3) event = { kind: "goOn" };
      else event = tick(now, ...(next(3) > 0 ? look : lanes()));
    }
  }

  expect(reached.ready).toBeGreaterThan(500);
  expect(reached.asks).toBeGreaterThan(500);
  expect(reached.interrupts).toBeGreaterThan(100);
  expect(reached.notStopped).toBeGreaterThan(100);
  expect(reached.backToChoose).toBeGreaterThan(100);
  expect(reached.held).toBeGreaterThan(100);
});

test("asked back while waiting, the choice comes at once with busy agents and no time is made up", () => {
  const busy: LaneAgent[] = [{ id: "b", lane: "lane b", name: "claude", kind: "busy" }];
  const waiting = prepare(prepare(prepare(null, { kind: "packageReady", agents: busy, now: 0 }).step, { kind: "wait", now: 0 }).step, { kind: "tick", agents: busy, now: 5_000 });
  expect(waiting.step.at).toBe("waiting");
  const back = prepare(waiting.step, { kind: "back", agents: busy, now: 10_000 });
  expect(back.step).toMatchObject({ at: "choose", agents: busy });
  expect(back.effects).toEqual([{ kind: "show" }]);
  const free: LaneAgent[] = [{ id: "b", lane: "lane b", name: "claude", kind: "free" }];
  const saving = prepare(waiting.step, { kind: "back", agents: free, now: 10_000 });
  expect(saving.step).toMatchObject({ at: "saving", asked: ["b"], askedAt: { b: 10_000 } });
  expect(saving.effects).toEqual([{ kind: "show" }, { kind: "ask", id: "b" }]);
  expect(prepare(back.step, { kind: "back", agents: busy, now: 11_000 }).step).toBe(back.step);
});

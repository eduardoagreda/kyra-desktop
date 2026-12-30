import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { SessionInfo } from "../../platform/protocol";
import { createPause, type Pause } from "./pause";

beforeEach(() => void vi.useFakeTimers());
afterEach(() => void vi.useRealTimers());

const lane = (id: string, over: Partial<SessionInfo> = {}): SessionInfo => ({ id, command: ["/bin/zsh"], cwd: "/tmp", created_at: "", status: "Running", ...over });
const agent = (id: string, state: "idle" | "working", change: number) =>
  lane(id, { foreground: "claude", agent: { state, change, seen: true } } as unknown as Partial<SessionInfo>);

function setup(first: SessionInfo[]) {
  const k = { sessions: first as SessionInfo[] | Error, visible: true, last: null as Pause | null, calls: [] as string[] };
  const pause = createPause({
    sessions: async () => {
      if (k.sessions instanceof Error) throw k.sessions;
      return k.sessions;
    },
    laneName: (s) => s.id,
    timers: { setTimer: (fn, ms) => setTimeout(fn, ms), clearTimer: (t) => clearTimeout(t as number) },
    visible: () => k.visible,
    show: (next) => (k.last = next),
    saved: () => new Map(),
    restart: () => k.calls.push("restart"),
    again: () => k.calls.push("again"),
  });
  return { k, pause };
}
const pass = (seconds: number) => vi.advanceTimersByTimeAsync(seconds * 1000);

test("it counts ten seconds, says how many terminals close, and restarts once", async () => {
  const { k, pause } = setup([lane("a"), agent("b", "idle", 1), lane("c", { status: { Exited: { code: 0 } } })]);
  await pause.open("0.3.1");
  expect(k.last).toEqual({ version: "0.3.1", seconds: 10, terminals: 2, working: [] });
  await pass(9);
  expect(k.last).toMatchObject({ seconds: 1 });
  expect(k.calls).toEqual([]);
  await pass(1);
  expect(k.last).toBeNull();
  await pass(20);
  expect(k.calls).toEqual(["restart"]);
});

test("Restart now does not wait for the count", async () => {
  const { k, pause } = setup([]);
  await pause.open("0.3.1");
  await pause.now();
  expect(k.calls).toEqual(["restart"]);
  await pass(20);
  expect(k.calls).toEqual(["restart"]);
});

test("Later stops the count for good, and coming back counts from ten again", async () => {
  const { k, pause } = setup([]);
  await pause.open("0.3.1");
  await pass(4);
  pause.later();
  await pass(60);
  expect(k.last).toBeNull();
  expect(k.calls).toEqual([]);
  await pause.back();
  expect(k.last).toMatchObject({ version: "0.3.1", seconds: 10 });
});

test("a pause taken away while the terminals are still being listed never appears nor restarts", async () => {
  const { k, pause } = setup([]);
  const opening = pause.open("0.3.1");
  pause.later();
  await opening;
  await pass(60);
  expect(k.last).toBeNull();
  expect(k.calls).toEqual([]);
});

test("nothing is counted while the pause cannot be seen", async () => {
  const { k, pause } = setup([]);
  await pause.open("0.3.1");
  await pass(3);
  k.visible = false;
  await pass(60);
  expect(k.last).toMatchObject({ seconds: 7 });
  k.visible = true;
  await pass(1);
  expect(k.last).toMatchObject({ seconds: 6 });
});

test("with something at work in a lane it waits for the person, and does not count again by itself", async () => {
  const { k, pause } = setup([]);
  await pause.open("0.3.1");
  await pass(2);
  k.sessions = [lane("build", { foreground: "cargo" })];
  await pass(30);
  expect(k.last).toMatchObject({ seconds: null, working: ["build"] });
  k.sessions = [];
  await pass(30);
  expect(k.last).toMatchObject({ seconds: null, working: [] });
  expect(k.calls).toEqual([]);
  await pause.now();
  expect(k.calls).toEqual(["restart"]);
});

test("lanes that cannot be listed are no reason to restart by itself", async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  const { k, pause } = setup([]);
  k.sessions = new Error("no service");
  await pause.open("0.3.1");
  expect(k.last).toMatchObject({ seconds: null, terminals: null });
  await pass(60);
  expect(k.calls).toEqual([]);
});

test("an agent that worked since it saved is asked again, on Restart now and on coming back", async () => {
  const { k, pause } = setup([agent("a", "idle", 1)]);
  await pause.open("0.3.1");
  k.sessions = [agent("a", "idle", 3)];
  await pause.now();
  expect(k.calls).toEqual(["again"]);
  k.sessions = [agent("a", "idle", 3)];
  await pause.open("0.3.1");
  pause.later();
  k.sessions = [agent("a", "idle", 5)];
  await pause.back();
  expect(k.calls).toEqual(["again", "again"]);
  expect(k.last).toBeNull();
});

test("a lane whose own command is the program keeps Kyra from restarting by itself", async () => {
  const { k, pause } = setup([lane("a", { command: ["/bin/zsh", "-lc", "make all"], foreground: null })]);
  await pause.open("0.3.1");
  expect(k.last).toMatchObject({ seconds: null, working: ["a"] });
});

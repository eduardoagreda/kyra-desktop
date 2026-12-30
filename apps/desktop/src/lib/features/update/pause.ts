// The pause before the restart: the new version is signed and ready, and Kyra restarts when the count ends or when the
// person says so. Nothing is counted while something runs in a lane, nor while the pause is not on screen.

import type { SessionInfo } from "../../platform/protocol";
import type { ReviewTimers } from "../review/review";
import { laneAgents } from "./agents";

export const COUNT_FROM = 10;
const SECOND_MS = 1000;

export type Pause = {
  version: string;
  /** Null when Kyra does not restart by itself: it waits for the person. */
  seconds: number | null;
  /** How many terminals the restart closes; null while it is not known. */
  terminals: number | null;
  /** The lanes with something at work. */
  working: string[];
};

export type PauseDeps = {
  sessions: () => Promise<SessionInfo[]>;
  laneName: (session: SessionInfo) => string;
  timers: ReviewTimers;
  /** Whether the pause can be seen now: no other dialog is over it and the window is not hidden. */
  visible: () => boolean;
  show: (pause: Pause | null) => void;
  /** The agents that saved, with the number their status had then. */
  saved: () => ReadonlyMap<string, number>;
  restart: () => void;
  /** An agent worked since it saved: the steps with the agents again, which end in this pause. */
  again: () => void;
};

/** What each agent was at: another number, or another agent, means it worked since. */
const marks = (sessions: SessionInfo[]) =>
  new Map(sessions.filter((s) => s.status === "Running" && s.agent).map((s) => [s.id, s.agent!.change]));

export function createPause(deps: PauseDeps) {
  let version: string | null = null;
  let pause: Pause | null = null;
  /** The agents as they were when they had saved. */
  let saved = new Map<string, number>();
  let timer: unknown = null;
  /** What was asked of an earlier showing comes to nothing. */
  let round = 0;

  function put(next: Pause | null) {
    pause = next;
    deps.show(next);
  }
  function halt() {
    round++;
    if (timer !== null) deps.timers.clearTimer(timer);
    timer = null;
  }
  const look = () =>
    deps.sessions().catch((cause) => {
      console.error("session_list failed", cause);
      return null;
    });
  const worked = (sessions: SessionInfo[]) => [...marks(sessions)].some(([id, change]) => saved.get(id) !== change);

  function told(sessions: SessionInfo[] | null, seconds: number | null): Pause {
    // Not knowing what runs is no reason to end it.
    if (sessions === null) return { version: version!, seconds: null, terminals: pause?.terminals ?? null, working: pause?.working ?? [] };
    const working = laneAgents(sessions, deps.laneName)
      .filter((a) => a.kind !== "free")
      .map((a) => a.lane);
    return { version: version!, seconds: working.length > 0 ? null : seconds, terminals: sessions.filter((s) => s.status === "Running").length, working };
  }

  function next() {
    const mine = round;
    timer = deps.timers.setTimer(async () => {
      timer = null;
      if (!deps.visible()) return next();
      const sessions = await look();
      if (mine !== round || pause === null) return;
      const left = pause.seconds === null ? null : pause.seconds - 1;
      put(told(sessions, left));
      if (pause.seconds === 0) return end(sessions);
      next();
    }, SECOND_MS);
  }

  function begin(sessions: SessionInfo[] | null) {
    put(told(sessions, COUNT_FROM));
    next();
  }

  function end(sessions: SessionInfo[] | null) {
    halt();
    put(null);
    if (sessions !== null && worked(sessions)) deps.again();
    else deps.restart();
  }

  return {
    /** The new version is ready, and the agents have just saved. */
    async open(ready: string) {
      halt();
      const mine = round;
      version = ready;
      const sessions = await look();
      if (mine !== round) return;
      // Of one that was not seen to save, only what it does from now on is known.
      saved = new Map([...marks(sessions ?? []), ...deps.saved()]);
      begin(sessions);
    },
    /** The version stays ready: it opens when the person comes back to this, or when Kyra is opened again. */
    later() {
      if (pause === null) return;
      halt();
      put(null);
    },
    async now() {
      if (pause === null) return;
      halt();
      const mine = round;
      const sessions = await look();
      if (mine === round) end(sessions);
    },
    /** The person coming back after "Later". */
    async back() {
      if (version === null || pause !== null) return;
      halt();
      const mine = round;
      const sessions = await look();
      if (mine !== round) return;
      if (sessions !== null && worked(sessions)) deps.again();
      else begin(sessions);
    },
  };
}

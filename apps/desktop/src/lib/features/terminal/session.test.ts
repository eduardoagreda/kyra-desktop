import { expect, test } from "vitest";
import type { AttachEvent } from "../../platform/protocol";
import { encodeInput } from "./input";
import { createTerminalSession } from "./session";

const QUERY = "\x1b[c"; // DA1: xterm answers it through onData
const ANSWER = "\x1b[?1;2c";
const tick = () => new Promise((resolve) => setTimeout(resolve, 0));
const base64 = (text: string) => btoa(text);

/** A terminal that parses writes only when told to, answering queries the way xterm does: as input. */
function harness() {
  const writes: { data: Uint8Array | string; parsed?: () => void }[] = [];
  const inputs: string[] = [];
  const restoring: boolean[] = [];
  const timers: (() => void)[] = [];
  const streams: ((event: AttachEvent) => void)[] = [];
  const session = createTerminalSession({
    terminal: {
      write: (data, parsed) => void writes.push({ data, parsed }),
      size: () => ({ cols: 80, rows: 24 }),
    },
    backend: {
      attach: async (onEvent) => void streams.push(onEvent),
      detach: async () => {},
      input: async (bytes) => void inputs.push(new TextDecoder().decode(bytes)),
      resize: async () => {},
      exists: async () => true,
    },
    view: {
      problem: () => {},
      finished: () => {},
      restoring: (on) => void restoring.push(on),
      exited: () => {},
    },
    setTimer: (fn) => timers.push(fn),
    clearTimer: () => {},
  });
  const type = (text: string) => session.type(encodeInput(text));
  /** Parses every queued write in order, the way xterm drains its write buffer. */
  function parse() {
    while (writes.length > 0) {
      const { data, parsed } = writes.shift()!;
      const text = typeof data === "string" ? data : new TextDecoder().decode(data);
      if (text.includes(QUERY)) type(ANSWER);
      parsed?.();
    }
  }
  /** Sends a replay holding a query, then its end, on the newest stream. */
  function replay() {
    const emit = streams[streams.length - 1];
    emit({ event: "Message", data: { Replay: { id: "s", data: base64(`$ ${QUERY}`) } } });
    emit({ event: "Message", data: { ReplayEnd: { id: "s" } } });
  }
  return { session, type, parse, replay, inputs, restoring, timers, streams };
}

test("answers to a replayed query never reach the PTY; typing works once the replay is parsed", async () => {
  const h = harness();
  h.session.start();
  await tick();
  h.replay();
  h.type("early"); // before xterm has parsed the replay
  h.parse();
  h.type("ls\r");
  await tick();
  expect(h.inputs).toEqual(["ls\r"]);
  expect(h.restoring).toEqual([true, false]);
});

test("a reattach holds input from the drop until its own replay is parsed", async () => {
  const h = harness();
  h.session.start();
  await tick();
  h.replay();
  h.parse();
  h.streams[0]({ event: "Ended", data: { reason: "daemon restarted" } });
  await tick();
  h.type("during backoff");
  expect(h.timers.length).toBe(1);
  h.timers[0]();
  await tick();
  expect(h.streams.length).toBe(2);
  h.replay();
  h.type("during replay");
  h.parse();
  h.type("after\r");
  await tick();
  expect(h.inputs).toEqual(["after\r"]);
  expect(h.restoring).toEqual([true, false, true, false]);
});

import { expect, test } from "vitest";
import type { AttachEvent } from "../../platform/protocol";
import { encodeInput } from "./input";
import { createTerminalSession } from "./session";

const QUERY = "\x1b[c"; // DA1: xterm answers it through onData
const ANSWER = "\x1b[?1;2c";
const tick = () => new Promise((resolve) => setTimeout(resolve, 0));
const base64 = (text: string) => btoa(text);

/** A terminal that parses writes only when told to, answering queries the way xterm does: as input. */
function harness(options: { alreadyExited?: boolean; inputFails?: boolean } = {}) {
  const failInput: ((error: Error) => void)[] = [];
  const writes: { data: Uint8Array | string; parsed?: () => void }[] = [];
  const written: string[] = [];
  const inputs: string[] = [];
  const resizes: string[] = [];
  const problems: (string | null)[] = [];
  const restoring: boolean[] = [];
  const timers: (() => void)[] = [];
  const streams: ((event: AttachEvent) => void)[] = [];
  const session = createTerminalSession({
    terminal: {
      write: (data, parsed) => {
        writes.push({ data, parsed });
        written.push(typeof data === "string" ? data : new TextDecoder().decode(data));
      },
      size: () => ({ cols: 80, rows: 24 }),
    },
    backend: {
      attach: async (onEvent) => void streams.push(onEvent),
      detach: async () => {},
      input: (bytes) => {
        inputs.push(new TextDecoder().decode(bytes));
        return options.inputFails ? new Promise<void>((_, reject) => failInput.push(reject)) : Promise.resolve();
      },
      resize: async (cols, rows) => void resizes.push(`${cols}x${rows}`),
      exists: async () => true,
    },
    view: {
      problem: (text) => void problems.push(text),
      finished: () => {},
      restoring: (on) => void restoring.push(on),
      exited: () => {},
    },
    setTimer: (fn) => timers.push(fn),
    clearTimer: () => {},
    alreadyExited: options.alreadyExited ?? false,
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
  /** Sends `Exited` on the newest stream. */
  function exit(code: number | null) {
    streams[streams.length - 1]({ event: "Message", data: { Exited: { id: "s", code } } });
  }
  return { session, type, parse, replay, exit, failInput, inputs, resizes, problems, written, restoring, timers, streams };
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

test("Ctrl+C reaches the program while input is held, and nothing else does", async () => {
  const h = harness();
  h.session.start();
  await tick();
  h.type("\x03"); // the first replay has not come
  h.replay();
  h.parse();
  h.streams[0]({ event: "Ended", data: { reason: "the terminal fell behind" } });
  h.type("\x03");
  h.type("a\x03"); // a paste is not the key
  await tick();
  h.timers[0]();
  await tick();
  h.replay();
  h.type("\x03"); // the replay is not parsed yet
  h.type("\r");
  await tick();
  expect(h.inputs).toEqual(["\x03", "\x03", "\x03"]);
  expect(h.restoring).toEqual([true, false, true]);
});

test("after Exited, keys, a multi-char paste and a resize send nothing to the daemon", async () => {
  const h = harness();
  h.session.start();
  await tick();
  h.replay();
  h.parse();
  expect(h.resizes).toHaveLength(1); // the attach-time resize of a live session
  h.exit(0);
  h.parse();
  h.type("\r");
  h.type("pasted text with several chars");
  h.type("\x03");
  h.session.resize(100, 30);
  await tick();
  expect(h.inputs).toHaveLength(0);
  expect(h.resizes).toHaveLength(1);
  expect(h.problems.filter((p) => p !== null)).toHaveLength(0);
});

test("the exit line is written exactly once even when Exited arrives twice", async () => {
  const h = harness();
  h.session.start();
  await tick();
  h.replay();
  h.parse();
  h.exit(3);
  h.exit(3);
  expect(h.written.filter((w) => w.includes("[Process exited 3]"))).toHaveLength(1);
});

test("a session already listed as exited replays, shows its exit, and never sends input or a resize", async () => {
  const h = harness({ alreadyExited: true });
  h.session.start();
  await tick();
  h.replay();
  h.exit(null);
  h.parse();
  h.type("ls\r");
  h.session.resize(120, 40);
  await tick();
  expect(h.inputs).toHaveLength(0);
  expect(h.resizes).toHaveLength(0);
  expect(h.written.filter((w) => w.includes("[Process exited ?]"))).toHaveLength(1);
  expect(h.restoring).toEqual([true, false]);
});

const shown = (problems: (string | null)[]) => problems[problems.length - 1] ?? null;

test("a key that fails after the process died raises no banner once Exited has arrived", async () => {
  const h = harness({ inputFails: true });
  h.session.start();
  await tick();
  h.replay();
  h.parse();
  h.type("\r"); // typed while the process was dying, before Exited
  await tick();
  expect(h.failInput).toHaveLength(1);
  h.exit(0);
  h.failInput[0](new Error("daemon error io_error: session I/O failed"));
  await tick();
  expect(h.problems.filter((p) => p?.startsWith("input")).length).toBe(0);
  expect(shown(h.problems)).toBeNull();
});

test("an input error shown before Exited is cleared when the session exits", async () => {
  const h = harness({ inputFails: true });
  h.session.start();
  await tick();
  h.replay();
  h.parse();
  h.type("\r");
  await tick();
  h.failInput[0](new Error("daemon error io_error: session I/O failed"));
  await tick();
  expect(h.problems.filter((p) => p?.startsWith("input")).length).toBe(1);
  h.exit(0);
  expect(shown(h.problems)).toBeNull();
});

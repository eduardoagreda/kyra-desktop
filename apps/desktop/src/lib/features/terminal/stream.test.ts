import { expect, test } from "vitest";
import type { AttachEvent } from "../../platform/protocol";
import { backoffMs, createAttachStream, decodeBase64, MAX_REATTACH_ATTEMPTS, toTerminalWrite } from "./stream";

const b64 = (bytes: number[]) => btoa(String.fromCharCode(...bytes));
const replay = (bytes: number[]): AttachEvent => ({ event: "Message", data: { Replay: { id: "s", data: b64(bytes) } } });
const replayEnd: AttachEvent = { event: "Message", data: { ReplayEnd: { id: "s" } } };
const output = (bytes: number[]): AttachEvent => ({ event: "Message", data: { Output: { id: "s", data: b64(bytes) } } });
const exited = (code: number | null): AttachEvent => ({ event: "Message", data: { Exited: { id: "s", code } } });
const ended: AttachEvent = { event: "Ended", data: { reason: "frame I/O error" } };

function writes(actions: ReturnType<ReturnType<typeof createAttachStream>["handle"]>): number[][] {
  return actions.flatMap((a) => (a.kind === "write" ? [Array.from(a.bytes)] : []));
}

test("decodeBase64 returns the exact bytes, high and NUL included", () => {
  expect(Array.from(decodeBase64(b64([0, 1, 0x80, 0xff, 0xe2, 0x82, 0xac])))).toEqual([0, 1, 0x80, 0xff, 0xe2, 0x82, 0xac]);
  expect(decodeBase64("")).toHaveLength(0);
});

test("replay chunks then live output are written raw, in order, with attached after ReplayEnd", () => {
  const stream = createAttachStream({ resetOnFirst: false });
  const out: ReturnType<typeof stream.handle> = [];
  for (const ev of [replay([1, 2]), replay([3]), replayEnd, output([4, 5]), output([6])]) out.push(...stream.handle(ev));
  expect(writes(out)).toEqual([[1, 2], [3], [4, 5], [6]]);
  expect(out.filter((a) => a.kind === "attached")).toHaveLength(1);
  expect(out.findIndex((a) => a.kind === "attached")).toBe(2);
  expect(out.some((a) => a.kind === "reset")).toBe(false);
});

test("a reattach resets the terminal once, before the first replay byte, and not again", () => {
  const stream = createAttachStream({ resetOnFirst: true });
  const first = stream.handle(replay([9]));
  expect(first.map((a) => a.kind)).toEqual(["reset", "write"]);
  const rest = [...stream.handle(replay([8])), ...stream.handle(replayEnd), ...stream.handle(output([7]))];
  expect(rest.filter((a) => a.kind === "reset")).toHaveLength(0);
  expect(writes(rest)).toEqual([[8], [7]]);
});

test("a reattach with an empty replay still resets before ReplayEnd", () => {
  const stream = createAttachStream({ resetOnFirst: true });
  expect(stream.handle(replayEnd).map((a) => a.kind)).toEqual(["reset", "attached"]);
});

test("Ended asks for a reattach carrying the reason", () => {
  const stream = createAttachStream({ resetOnFirst: false });
  expect(stream.handle(ended)).toEqual([{ kind: "ended", reason: "frame I/O error" }]);
});

test("Exited is reported with its code and writes nothing", () => {
  const stream = createAttachStream({ resetOnFirst: false });
  expect(stream.handle(exited(3))).toEqual([{ kind: "exited", code: 3 }]);
  expect(stream.handle(exited(null))).toEqual([{ kind: "exited", code: null }]);
});

test("Ended after Exited is the normal close of a finished session, not a reattach request", () => {
  const stream = createAttachStream({ resetOnFirst: false });
  stream.handle(replayEnd);
  stream.handle(exited(0));
  expect(stream.handle(ended)).toEqual([]);
});

test("a daemon Error message becomes a visible error, never a write", () => {
  const stream = createAttachStream({ resetOnFirst: false });
  const ev: AttachEvent = { event: "Message", data: { Error: { code: "no_such_session", message: "gone" } } };
  expect(stream.handle(ev)).toEqual([{ kind: "error", message: "daemon error no_such_session: gone" }]);
});

test("backoff grows, is capped, and the attempts are bounded", () => {
  const delays = [0, 1, 2, 3, 4, 5, 6, 20].map(backoffMs);
  expect(delays[0]).toBe(250);
  for (let i = 1; i < delays.length; i++) expect(delays[i]).toBeGreaterThanOrEqual(delays[i - 1]);
  expect(Math.max(...delays)).toBe(5000);
  expect(MAX_REATTACH_ATTEMPTS).toBeGreaterThan(1);
  expect(MAX_REATTACH_ATTEMPTS).toBeLessThanOrEqual(20);
});

test("a reset travels in the write queue: old bytes, then RIS, then new bytes, in that order", () => {
  const stream = createAttachStream({ resetOnFirst: true });
  const actions = [
    { kind: "write", bytes: Uint8Array.of(1) } as const,
    ...stream.handle(replay([2])),
    ...stream.handle(replayEnd),
  ];
  const queue = actions.flatMap((a) => {
    const bytes = toTerminalWrite(a);
    return bytes ? [Array.from(bytes)] : [];
  });
  expect(queue).toEqual([[1], [0x1b, 0x63], [2]]);
  expect(toTerminalWrite({ kind: "attached" })).toBeNull();
});

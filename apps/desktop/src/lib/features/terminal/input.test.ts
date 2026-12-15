import { expect, test } from "vitest";
import { createInputGate, createInputQueue, encodeBinary, encodeInput } from "./input";

test("encodeInput passes control and multibyte input through untouched", () => {
  expect(Array.from(encodeInput("\x03\x1b[A€"))).toEqual([0x03, 0x1b, 0x5b, 0x41, 0xe2, 0x82, 0xac]);
});

test("encodeInput keeps carriage returns, trailing whitespace and NULs", () => {
  expect(Array.from(encodeInput("ls \r\n\0 "))).toEqual([0x6c, 0x73, 0x20, 0x0d, 0x0a, 0x00, 0x20]);
});

test("encodeBinary sends each char as one raw byte, high bytes included", () => {
  expect(Array.from(encodeBinary("\x1b[M\x80\xff"))).toEqual([0x1b, 0x5b, 0x4d, 0x80, 0xff]);
});

test("the input gate drops xterm's replies to a replay and forwards input once open", () => {
  const sent: string[] = [];
  const gate = createInputGate((data: string) => sent.push(data));
  gate.forward("\x1b[12;40R"); // xterm answering a replayed cursor-position query
  gate.open();
  gate.forward("ls\r");
  gate.close(); // a reattach replays again
  gate.forward("\x1b[1;1R");
  gate.open();
  gate.forward("\x03");
  expect(sent).toEqual(["ls\r", "\x03"]);
});

test("a sealed gate forwards nothing, even when opened again", () => {
  const sent: string[] = [];
  const gate = createInputGate((data: string) => sent.push(data));
  gate.open();
  gate.forward("a");
  gate.seal();
  gate.forward("b");
  gate.open();
  gate.forward("c");
  expect(sent).toHaveLength(1);
  expect(gate.sealed()).toBe(true);
});

test("the input queue sends one input at a time, in the order typed", async () => {
  const sent: string[] = [];
  const pending: (() => void)[] = [];
  let inFlight = 0;
  let maxInFlight = 0;
  const push = createInputQueue(
    (data: string) =>
      new Promise<void>((resolve) => {
        sent.push(data);
        maxInFlight = Math.max(maxInFlight, ++inFlight);
        pending.push(() => {
          inFlight--;
          resolve();
        });
      }),
    () => {},
  );
  const typed = Array.from({ length: 200 }, (_, i) => `k${i}`);
  typed.forEach(push);
  while (sent.length < typed.length || pending.length > 0) {
    await Promise.resolve();
    pending.shift()?.();
  }
  expect(sent).toEqual(typed);
  expect(maxInFlight).toBe(1);
});

test("a failed input is reported and the inputs after it still go out", async () => {
  const sent: string[] = [];
  const errors: unknown[] = [];
  const push = createInputQueue(
    async (data: string) => {
      sent.push(data);
      if (data === "b") throw new Error("broken pipe");
    },
    (error) => errors.push(error),
  );
  ["a", "b", "c"].forEach(push);
  await new Promise((resolve) => setTimeout(resolve, 0));
  expect(sent).toEqual(["a", "b", "c"]);
  expect(errors.map(String)).toEqual(["Error: broken pipe"]);
});

import { expect, test, vi } from "vitest";
import { inOrder } from "./startSteps";

test("each start step begins only after the one before it ends", async () => {
  const ran: string[] = [];
  let finish = () => {};
  const done = inOrder([
    () => new Promise<void>((resolve) => (finish = resolve)).then(() => void ran.push("first")),
    () => ran.push("second"),
  ]);
  await Promise.resolve();
  expect(ran).toEqual([]);
  finish();
  await done;
  expect(ran).toEqual(["first", "second"]);
});

test("a step that rejects or throws is logged and the next still runs", async () => {
  const logged = vi.spyOn(console, "error").mockImplementation(() => {});
  const rejected = new Error("rejected");
  const thrown = new Error("thrown");
  const last = vi.fn();
  await expect(
    inOrder([
      () => Promise.reject(rejected),
      () => {
        throw thrown;
      },
      last,
    ]),
  ).resolves.toBeUndefined();
  expect(last).toHaveBeenCalledOnce();
  expect(logged.mock.calls.map((call) => call[1])).toEqual([rejected, thrown]);
  logged.mockRestore();
});

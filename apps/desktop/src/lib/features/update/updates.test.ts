import { expect, test, vi } from "vitest";
import type { Offer } from "./offer";
import { createUpdates } from "./updates";

const offer = (version: string): Offer => ({ version, current: "0.2.9", notes: [], restartsService: false, canInstall: true });

function make(found: Offer | null, announced: string | null = null) {
  const deps = {
    check: vi.fn(async (_force: boolean): Promise<Offer | null> => found),
    announced: () => announced,
    save: vi.fn(),
    pend: vi.fn(),
    open: vi.fn(),
  };
  return { deps, updates: createUpdates(deps) };
}

test("by itself Kyra asks without forcing, keeps what it finds pending and announces it", async () => {
  const { deps, updates } = make(offer("0.3.0"));
  await updates.auto();
  expect(deps.check).toHaveBeenCalledWith(false);
  expect(deps.pend).toHaveBeenCalledWith(offer("0.3.0"));
  expect(deps.open).toHaveBeenCalledWith(true);
  // Opening is not announcing: that is recorded when the dialog is closed.
  expect(deps.save).not.toHaveBeenCalled();
});

test("a version already announced stays pending without opening the dialog", async () => {
  const { deps, updates } = make(offer("0.3.0"), "0.3.0");
  await updates.auto();
  expect(deps.pend).toHaveBeenCalledWith(offer("0.3.0"));
  expect(deps.open).not.toHaveBeenCalled();
});

test("finding nothing, or failing, takes nothing pending away and says nothing", async () => {
  const none = make(null);
  await none.updates.auto();
  await expect(none.updates.ask()).resolves.toBe(false);
  expect(none.deps.pend).not.toHaveBeenCalled();
  expect(none.deps.open).not.toHaveBeenCalled();

  none.deps.check.mockRejectedValue(new Error("no network"));
  const logged = vi.spyOn(console, "error").mockImplementation(() => {});
  await expect(none.updates.auto()).resolves.toBeUndefined();
  expect(none.deps.pend).not.toHaveBeenCalled();
  logged.mockRestore();
});

test("asked from Settings it forces the check and keeps what it finds pending, without opening the dialog", async () => {
  const { deps, updates } = make(offer("0.3.0"));
  await expect(updates.ask()).resolves.toBe(true);
  expect(deps.check).toHaveBeenCalledWith(true);
  expect(deps.pend).toHaveBeenCalledWith(offer("0.3.0"));
  expect(deps.open).not.toHaveBeenCalled();
});

test("a failure reaches who asked", async () => {
  const { deps, updates } = make(null);
  deps.check.mockRejectedValue(new Error("no network"));
  await expect(updates.ask()).rejects.toThrow("no network");
});

test("asking to see a version opens its dialog, announced or not", () => {
  const { deps, updates } = make(null, "0.3.0");
  updates.see(offer("0.3.0"));
  expect(deps.open).toHaveBeenCalledWith(true);
});

test("closing the dialog records the version as announced and leaves it pending", () => {
  const { deps, updates } = make(null);
  updates.close(offer("0.3.0"));
  expect(deps.save).toHaveBeenCalledWith({ announcedVersion: "0.3.0" });
  expect(deps.open).toHaveBeenCalledWith(false);
  expect(deps.pend).not.toHaveBeenCalled();
});

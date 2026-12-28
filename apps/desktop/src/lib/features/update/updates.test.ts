import { expect, test, vi } from "vitest";
import type { Offer } from "./offer";
import { createUpdates } from "./updates";

const offer = (version: string): Offer => ({ version, current: "0.2.9", notes: [], restartsService: false, canInstall: true });

function make(found: Offer | null, skipped: string | null = null) {
  const deps = {
    check: vi.fn(async (_force: boolean): Promise<Offer | null> => found),
    skipped: () => skipped,
    save: vi.fn(),
    show: vi.fn(),
  };
  return { deps, updates: createUpdates(deps) };
}

test("by itself Kyra asks without forcing, and shows what it finds", async () => {
  const { deps, updates } = make(offer("0.3.0"));
  await updates.auto();
  expect(deps.check).toHaveBeenCalledWith(false);
  expect(deps.show).toHaveBeenCalledWith(offer("0.3.0"));
});

test("by itself it leaves a version put off, and says nothing of a failure", async () => {
  const put = make(offer("0.3.0"), "0.3.0");
  await put.updates.auto();
  expect(put.deps.show).not.toHaveBeenCalled();

  const failed = make(null);
  failed.deps.check.mockRejectedValue(new Error("no network"));
  const logged = vi.spyOn(console, "error").mockImplementation(() => {});
  await expect(failed.updates.auto()).resolves.toBeUndefined();
  expect(failed.deps.show).not.toHaveBeenCalled();
  logged.mockRestore();
});

test("asked from Settings it forces the check and shows even a version put off", async () => {
  const { deps, updates } = make(offer("0.3.0"), "0.3.0");
  await expect(updates.ask()).resolves.toBe(true);
  expect(deps.check).toHaveBeenCalledWith(true);
  expect(deps.show).toHaveBeenCalledWith(offer("0.3.0"));
});

test("asked with nothing newer it answers so, and a failure reaches who asked", async () => {
  const { deps, updates } = make(null);
  await expect(updates.ask()).resolves.toBe(false);
  expect(deps.show).not.toHaveBeenCalled();
  deps.check.mockRejectedValue(new Error("no network"));
  await expect(updates.ask()).rejects.toThrow("no network");
});

test("Later saves the version offered and takes the dialog away", () => {
  const { deps, updates } = make(null);
  updates.later(offer("0.3.0"));
  expect(deps.save).toHaveBeenCalledWith({ skippedVersion: "0.3.0" });
  expect(deps.show).toHaveBeenCalledWith(null);
});

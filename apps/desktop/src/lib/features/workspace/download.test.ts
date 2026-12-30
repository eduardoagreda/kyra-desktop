// @vitest-environment happy-dom
import { flushSync, mount, unmount } from "svelte";
import { expect, it, vi } from "vitest";
import { DEFAULT_PREFERENCES } from "../../platform/preferences";
import * as tauri from "../../platform/tauri";
import Workspace from "./Workspace.svelte";

// The whole window: nothing it asks the app for is answered unless the test says so.
vi.mock("../../platform/tauri", async (original) => {
  const real = await original<Record<string, unknown>>();
  const unanswered = () => new Promise(() => {});
  return Object.fromEntries(Object.entries(real).map(([name, value]) => [name, typeof value === "function" ? vi.fn(unanswered) : value]));
});

const PAGE = "https://example.test/releases/tag/v9.9.9";

it("once the page of the release opened, the notice closes and the version stays pending", async () => {
  vi.mocked(tauri.preferencesLoad).mockResolvedValue({ ...DEFAULT_PREFERENCES, seenVersion: "0.6.0" });
  vi.mocked(tauri.preferencesSave).mockResolvedValue(undefined);
  vi.mocked(tauri.appVersion).mockResolvedValue("0.6.0");
  vi.mocked(tauri.sessionRestore).mockResolvedValue([]);
  vi.mocked(tauri.lostSessions).mockResolvedValue([]);
  vi.mocked(tauri.sessionList).mockResolvedValue([]);
  vi.mocked(tauri.updateOpened).mockResolvedValue({ undone: null, reopened: [] });
  vi.mocked(tauri.updateCheck).mockResolvedValue({ version: "9.9.9", current: "0.6.0", notes: [], canInstall: false, download: PAGE });
  let opened = () => {};
  vi.mocked(tauri.openUrl).mockReturnValue(new Promise((resolve) => (opened = () => resolve(undefined))));
  const app = mount(Workspace, { target: document.body });
  const dialog = () => document.querySelector("[role=dialog]");
  await vi.waitFor(() => expect(dialog()?.textContent ?? "").toContain("Kyra 9.9.9 is available"));

  [...dialog()!.querySelectorAll("button")].find((b) => b.textContent?.startsWith("Download"))!.click();
  flushSync();
  expect(tauri.openUrl).toHaveBeenCalledWith(PAGE);
  expect(dialog()).not.toBeNull();

  opened();
  await vi.waitFor(() => expect(dialog()).toBeNull());
  expect([...document.querySelectorAll("[role=status]")].map((s) => s.textContent?.trim())).toContain("Kyra 9.9.9 available");
  unmount(app);
});

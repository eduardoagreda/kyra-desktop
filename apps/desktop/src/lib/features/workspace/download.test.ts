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

// As on Linux: on Windows the window may ask for Git Bash first.
vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Mozilla/5.0 (X11; Linux x86_64)");

const PAGE = "https://example.test/releases/tag/v9.9.9";

/** The window with the notice of a new version, and its Download pressed: the browser is still opening. */
async function downloading() {
  vi.clearAllMocks();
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
  const press = (name: string) => {
    [...dialog()!.querySelectorAll("button")].find((b) => b.textContent?.startsWith(name))!.click();
    flushSync();
  };
  await vi.waitFor(() => expect(dialog()?.textContent ?? "").toContain("Kyra 9.9.9 is available"));
  press("Download");
  expect(tauri.openUrl).toHaveBeenCalledWith(PAGE);
  expect(dialog()).not.toBeNull();
  return { app, dialog, press, opened: () => opened() };
}

it("once the page of the release opened, the notice closes and the version stays pending", async () => {
  const { app, dialog, opened } = await downloading();
  opened();
  await vi.waitFor(() => expect(dialog()).toBeNull());
  expect([...document.querySelectorAll("[role=status]")].map((s) => s.textContent?.trim())).toContain("Kyra 9.9.9 available");
  unmount(app);
});

it("a notice closed while the browser was opening is not closed again", async () => {
  const { app, dialog, press, opened } = await downloading();
  press("Later");
  await vi.waitFor(() => expect(dialog()).toBeNull());
  await new Promise((done) => setTimeout(done));
  const saved = vi.mocked(tauri.preferencesSave).mock.calls.length;
  expect(saved).toBeGreaterThan(0);
  opened();
  await new Promise((done) => setTimeout(done));
  expect(tauri.preferencesSave).toHaveBeenCalledTimes(saved);
  unmount(app);
});

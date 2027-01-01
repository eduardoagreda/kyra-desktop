import { describe, expect, it } from "vitest";
import { createPreferences, DEFAULT_PREFERENCES } from "./preferences";
import type { Preferences } from "./protocol";

function harness(stored: Preferences | Error = DEFAULT_PREFERENCES) {
  const saves: Preferences[] = [];
  let loads = 0;
  let failSaves = 0;
  const gate: { wait: Promise<void> | null } = { wait: null };
  const preferences = createPreferences({
    load: async () => {
      loads++;
      if (stored instanceof Error) throw stored;
      return stored;
    },
    save: async (next) => {
      await gate.wait;
      if (failSaves > 0) {
        failSaves--;
        throw new Error("disk");
      }
      saves.push(next);
    },
  });
  return { preferences, saves, loads: () => loads, failNextSaves: (n: number) => (failSaves = n), gate };
}

describe("preferences", () => {
  it("the defaults are the ones the settings dialog promises", () => {
    expect(DEFAULT_PREFERENCES).toEqual({
      confirmQuit: true,
      stopAgents: true,
      reviewLayout: "side-by-side",
      docsShare: 0.45,
      terminalStripPx: 144,
      docTree: "popover",
      laneShows: "icons",
      windowOpacity: 100,
      seenVersion: null,
      language: "system",
      checkUpdates: true,
      prereleases: false,
      announcedVersion: null,
      saveRequest: null,
      shell: "git-bash",
      gitBashSkipped: false,
    });
  });

  it("an update saves the whole thing, with what was not asked for left as it was", async () => {
    const h = harness({ ...DEFAULT_PREFERENCES, reviewLayout: "one-at-a-time", docsShare: 0.6 });
    const next = await h.preferences.update({ confirmQuit: false });
    expect(next).toEqual({ ...DEFAULT_PREFERENCES, confirmQuit: false, reviewLayout: "one-at-a-time", docsShare: 0.6 });
    expect(h.saves).toEqual([next]);
  });

  it("two updates at once keep both, and are saved in the order they were asked", async () => {
    const h = harness();
    let release = () => {};
    h.gate.wait = new Promise<void>((resolve) => (release = resolve));
    const first = h.preferences.update({ confirmQuit: false });
    const second = h.preferences.update({ reviewLayout: "one-at-a-time" });
    release();
    await Promise.all([first, second]);
    expect(h.saves).toHaveLength(2);
    expect(h.saves[0]).toEqual({ ...DEFAULT_PREFERENCES, confirmQuit: false });
    expect(h.saves[1]).toEqual({ ...DEFAULT_PREFERENCES, confirmQuit: false, reviewLayout: "one-at-a-time" });
    expect(h.loads()).toBe(1);
  });

  it("a slow reading does not bring back what an update changed", async () => {
    let release = () => {};
    const slow = new Promise<void>((resolve) => (release = resolve));
    let loads = 0;
    const saves: Preferences[] = [];
    const preferences = createPreferences({
      load: async () => {
        if (loads++ === 0) await slow;
        return DEFAULT_PREFERENCES;
      },
      save: async (next) => void saves.push(next),
    });
    const reading = preferences.get();
    const update = preferences.update({ confirmQuit: false });
    await new Promise((resolve) => setTimeout(resolve));
    release();
    await Promise.all([reading, update]);
    await preferences.update({ docsShare: 0.6 });
    expect(saves.at(-1)).toEqual({ ...DEFAULT_PREFERENCES, confirmQuit: false, docsShare: 0.6 });
  });

  it("a file that could not be read is read again the next time", async () => {
    let fail = true;
    const preferences = createPreferences({
      load: async () => {
        if (fail) throw new Error("disk");
        return DEFAULT_PREFERENCES;
      },
      save: async () => {},
    });
    await expect(preferences.get()).rejects.toThrow("disk");
    fail = false;
    expect(await preferences.get()).toEqual(DEFAULT_PREFERENCES);
  });

  it("a failed save changes nothing for the next update, and does not stop the ones after it", async () => {
    const h = harness();
    h.failNextSaves(1);
    await expect(h.preferences.update({ confirmQuit: false })).rejects.toThrow("disk");
    expect(await h.preferences.get()).toEqual(DEFAULT_PREFERENCES);
    const next = await h.preferences.update({ stopAgents: false });
    expect(next).toEqual({ ...DEFAULT_PREFERENCES, stopAgents: false });
  });

  it.each([
    ["the shell", { shell: "powershell" }],
    ["the opacity", { windowOpacity: 70 }],
  ] as const)("the next save carries %s, chosen when its own save failed", async (_, choice) => {
    const h = harness();
    h.failNextSaves(2);
    // Asked before the first one failed, and failing too.
    const first = h.preferences.choose(choice);
    const second = h.preferences.choose({ docsShare: 0.6 });
    await expect(first).rejects.toThrow("disk");
    await expect(second).rejects.toThrow("disk");
    await h.preferences.update({ stopAgents: false });
    await h.preferences.update({ confirmQuit: false });
    const kept = { ...DEFAULT_PREFERENCES, ...choice, docsShare: 0.6, stopAgents: false };
    expect(h.saves).toEqual([kept, { ...kept, confirmQuit: false }]);
  });

  it("reads what the window shows after a save that failed: a choice stays, an update does not", async () => {
    const h = harness();
    h.failNextSaves(2);
    await expect(h.preferences.choose({ stopAgents: false })).rejects.toThrow("disk");
    await expect(h.preferences.update({ confirmQuit: false })).rejects.toThrow("disk");
    expect(await h.preferences.get()).toEqual({ ...DEFAULT_PREFERENCES, stopAgents: false });
    expect(h.saves).toHaveLength(0);
  });

  it("a choice made again replaces the one that could not be saved", async () => {
    const h = harness();
    h.failNextSaves(1);
    await expect(h.preferences.choose({ shell: "powershell" })).rejects.toThrow("disk");
    const next = await h.preferences.choose({ shell: "git-bash" });
    expect(next).toEqual(DEFAULT_PREFERENCES);
  });

  it("when the file cannot be read, nothing is saved over it", async () => {
    const h = harness(new Error("unreadable"));
    await expect(h.preferences.get()).rejects.toThrow("unreadable");
    await expect(h.preferences.update({ confirmQuit: false })).rejects.toThrow("unreadable");
    expect(h.saves).toHaveLength(0);
  });

  it("a field the file did not have comes with its default", async () => {
    const old = { confirmQuit: false, stopAgents: false } as Preferences;
    const h = harness(old);
    expect(await h.preferences.get()).toEqual({ ...DEFAULT_PREFERENCES, confirmQuit: false, stopAgents: false });
  });
});

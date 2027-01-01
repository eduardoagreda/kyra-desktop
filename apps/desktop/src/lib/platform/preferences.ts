// The app's preferences: one object, loaded once and saved whole, so that whoever changes one field (Cmd+Q's
// "Don't ask again", the settings dialog, a divider) never drops the others.

import type { Preferences } from "./protocol";

export const DEFAULT_PREFERENCES: Preferences = {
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
};

export type PreferencesDeps = { load(): Promise<Preferences>; save(preferences: Preferences): Promise<void> };

export function createPreferences(deps: PreferencesDeps) {
  /** The one reading of the file, and then what each save that worked left. */
  let known: Promise<Preferences> | null = null;
  /** Updates run one after another: each starts from what the one before left. */
  let queue: Promise<unknown> = Promise.resolve();

  function read(): Promise<Preferences> {
    if (known === null) {
      known = deps.load().then((stored) => ({ ...DEFAULT_PREFERENCES, ...stored }));
      known.catch(() => (known = null));
    }
    return known;
  }

  /** What was chosen and could not be saved: it stays for the session, so every save carries it. */
  let unsaved: Partial<Preferences> = {};

  /** Rejects, with nothing saved, when the file cannot be read or written. */
  function save(patch: Partial<Preferences>, stays: boolean): Promise<Preferences> {
    const run = queue.then(async () => {
      try {
        const next = { ...(await read()), ...unsaved, ...patch };
        await deps.save(next);
        known = Promise.resolve(next);
        unsaved = {};
        return { ...next };
      } catch (cause) {
        if (stays) unsaved = { ...unsaved, ...patch };
        throw cause;
      }
    });
    queue = run.catch(() => {});
    return run;
  }

  return {
    /** What the window shows. Rejects when the file cannot be read, so a caller never takes the defaults for what the
     * user chose. */
    get: (): Promise<Preferences> => read().then((preferences) => ({ ...preferences, ...unsaved })),

    /** A change that is dropped if its save fails. */
    update: (patch: Partial<Preferences>) => save(patch, false),

    /** A change the window shows already: if its save fails, the next one carries it. */
    choose: (patch: Partial<Preferences>) => save(patch, true),
  };
}

export type PreferencesStore = ReturnType<typeof createPreferences>;

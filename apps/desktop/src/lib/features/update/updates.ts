// Asking for a new version, by itself and from Settings, and when its dialog opens. By itself Kyra asks when it opens,
// when the network comes back and when its window comes to the front: nothing asks on a clock.

import type { ReviewTimers } from "../review/review";
import { announce, CHECK_RETRY_MS, LOOK_AGAIN_MS, onOffer, type Offer } from "./offer";

export type UpdatesDeps = {
  check: (force: boolean) => Promise<Offer | null>;
  /** Whether Kyra may ask by itself. */
  enabled: () => boolean;
  now: () => number;
  /** The last version whose dialog was closed. */
  announced: () => string | null;
  save: (patch: { announcedVersion: string }) => void;
  /** A newer version there is: it stays until the app closes. */
  pend: (offer: Offer) => void;
  /** Whether the dialog of the pending version is wanted on screen. */
  open: (open: boolean) => void;
  /** For the retries of a check of its own that failed. */
  timers: ReviewTimers;
};

export function createUpdates(deps: UpdatesDeps) {
  let waiting: unknown = null;
  /** Counts the rounds of retries: a check that fails after its round ended asks for no more. */
  let round = 0;
  /** The look of the start was asked for: until then neither the language nor the switch is known. */
  let started = false;
  /** A look of its own is under way. */
  let looking = false;
  /** The network came back during the look under way. */
  let cameBack = false;
  /** When the last look ended well, whoever asked. */
  let lookedAt: number | null = null;
  function stopRetries() {
    round++;
    if (waiting !== null) deps.timers.clearTimer(waiting);
    waiting = null;
  }

  /** The newer version there is now, kept as pending; finding none takes nothing away. An answer ends the retries. */
  async function look(force: boolean): Promise<Offer | null> {
    const offer = await deps.check(force);
    stopRetries();
    lookedAt = deps.now();
    if (offer) deps.pend(offer);
    return offer;
  }

  /** Kyra asking by itself; `retry` is how many times in a row it has asked again after a failure. */
  async function check(retry: number) {
    stopRetries();
    const mine = round;
    looking = true;
    cameBack = false;
    let again = false;
    try {
      const offer = await look(false);
      if (onOffer(offer, deps.announced(), false).show) deps.open(true);
    } catch (cause) {
      console.error("update_check failed", cause);
      const wait = CHECK_RETRY_MS[retry];
      again = mine === round && cameBack;
      if (!again && mine === round && wait !== undefined) waiting = deps.timers.setTimer(() => void check(retry + 1), wait);
    } finally {
      looking = false;
    }
    if (again) await check(0);
  }

  /** Whether a moment to look comes to something. With the clock set back, how long ago the last look was is not known. */
  function due(): boolean {
    if (!started || looking || !deps.enabled()) return false;
    const ago = lookedAt === null ? null : deps.now() - lookedAt;
    return ago === null || ago < 0 || ago >= LOOK_AGAIN_MS;
  }

  return {
    /** Kyra asking by itself, at start: a failure is not the person's to hear about, and is tried again. */
    async auto() {
      started = true;
      if (deps.enabled()) await check(0);
    },
    /** The network came back: a try that waits is made now, and one under way is made again if it fails. */
    async networkBack() {
      cameBack = looking;
      if (due()) await check(0);
    },
    /** The window came to the front. It happens often, so a try that waits is left to its time. */
    async cameToFront() {
      if (waiting === null && due()) await check(0);
    },
    /** No retry that waits, or that a running check would ask for, is made. */
    stopRetries,
    /** The person checking: whether there is a newer version; rejects with why it could not be checked. */
    ask: async () => (await look(true)) !== null,
    /** The person asking to see what a pending version changed. */
    see(offer: Offer) {
      deps.open(onOffer(offer, deps.announced(), true).show);
    },
    /** Closing decides nothing: the version stays pending. */
    close(offer: Offer) {
      deps.save(announce(offer));
      deps.open(false);
    },
  };
}

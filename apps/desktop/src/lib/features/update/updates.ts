// Asking for a new version, by itself and from Settings, and when its dialog opens.

import { announce, onOffer, type Offer } from "./offer";

export type UpdatesDeps = {
  check: (force: boolean) => Promise<Offer | null>;
  /** The last version whose dialog was closed. */
  announced: () => string | null;
  save: (patch: { announcedVersion: string }) => void;
  /** A newer version there is: it stays until the app closes. */
  pend: (offer: Offer) => void;
  /** Whether the dialog of the pending version is wanted on screen. */
  open: (open: boolean) => void;
};

export function createUpdates(deps: UpdatesDeps) {
  /** The newer version there is now, kept as pending; finding none takes nothing away. */
  async function look(force: boolean): Promise<Offer | null> {
    const offer = await deps.check(force);
    if (offer) deps.pend(offer);
    return offer;
  }

  return {
    /** Kyra asking by itself, at start and daily: a failure is not the person's to hear about. */
    async auto() {
      try {
        const offer = await look(false);
        if (onOffer(offer, deps.announced(), false).show) deps.open(true);
      } catch (cause) {
        console.error("update_check failed", cause);
      }
    },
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

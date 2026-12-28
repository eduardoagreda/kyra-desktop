// Asking for a new version, by itself and from Settings, and putting one off.

import { later, onOffer, type Offer } from "./offer";

export type UpdatesDeps = {
  check: (force: boolean) => Promise<Offer | null>;
  /** The version put off with "Later". */
  skipped: () => string | null;
  save: (patch: { skippedVersion: string }) => void;
  /** The offer of the dialog; null takes it away. */
  show: (offer: Offer | null) => void;
};

export function createUpdates(deps: UpdatesDeps) {
  /** Whether there was an offer to show. */
  async function look(asked: boolean): Promise<boolean> {
    const offer = await deps.check(asked);
    if (!onOffer(offer, deps.skipped(), asked).show) return false;
    deps.show(offer);
    return true;
  }

  return {
    /** Kyra asking by itself: a failure is not the person's to hear about. */
    async auto() {
      try {
        await look(false);
      } catch (cause) {
        console.error("update_check failed", cause);
      }
    },
    /** The person asking: rejects with why it could not be checked. */
    ask: () => look(true),
    later(offer: Offer) {
      deps.save(later(offer));
      deps.show(null);
    },
  };
}

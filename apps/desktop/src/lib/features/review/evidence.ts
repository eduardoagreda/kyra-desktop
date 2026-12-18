// The evidence of a checkout as the screen shows it: what to ask the backend for, and where the author was. No Svelte.

import { language, t } from "../../i18n/language.svelte";
import type { Evidence, EvidenceItem, EvidenceRun } from "../../platform/review";

/** Asks about the checkout named by `root`. */
export type EvidenceBackend = {
  list(root: string): Promise<Evidence>;
  /** A data URL, or null when there is nothing to show. */
  image(root: string, path: string): Promise<string | null>;
  play(root: string, path: string): Promise<void>;
};

export type EvidencePlace = {
  /** Evidence is on screen, and not a document. */
  open: boolean;
  /** The capture shown large. */
  capture: { run: string; path: string; at: number } | null;
  scrollTop: number;
};

const places = new Map<string, EvidencePlace>();

/** Where the author was in the evidence of `root`, while the app runs: going to another lane and back keeps it. */
export function placeIn(root: string): EvidencePlace {
  const known = places.get(root);
  if (known) return known;
  const place = { open: false, capture: null, scrollTop: 0 };
  places.set(root, place);
  return place;
}

/** One key per run: two places can hold runs of the same name. */
export const runKey = (run: EvidenceRun): string => `${run.place}/${run.name}`;

export const label = ({ sols }: Evidence): string =>
  sols.length === 0 ? t("evidence.label") : t("evidence.labelSols", { sols: sols.map((sol) => `SOL-${sol}`).join(", ") });

/** The captures of a run, with the test each is from, in the order they are shown. */
export const capturesOf = (run: EvidenceRun): { item: EvidenceItem; title: string | null }[] =>
  run.tests.flatMap(({ title, captures }) => captures.map((item) => ({ item, title })));

const count = (n: number, what: "capture" | "video") => t(n === 1 ? `evidence.${what}.one` : `evidence.${what}.many`, { n });
const days = new Map<string, Intl.DateTimeFormat>();
export const dayOf = (run: EvidenceRun): string => {
  const locale = language() === "es" ? "es" : "en-GB";
  if (!days.has(locale)) days.set(locale, new Intl.DateTimeFormat(locale, { day: "numeric", month: "short" }));
  return days.get(locale)!.format(run.latestMs);
};

/** `withPlace`: the runs are from more than one place, so each says its own. */
export function summary(run: EvidenceRun, withPlace: boolean): string {
  const captures = capturesOf(run).length;
  return [
    withPlace ? run.place : null,
    dayOf(run),
    captures > 0 ? count(captures, "capture") : null,
    run.videos.length > 0 ? count(run.videos.length, "video") : null,
  ]
    .filter((part) => part !== null)
    .join(" · ");
}

/** The one place every run is from, or null. */
export function onlyPlace({ runs }: Evidence): string | null {
  const all = new Set(runs.map(({ place }) => place));
  return all.size === 1 ? runs[0].place : null;
}

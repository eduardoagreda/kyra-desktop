// When a lane's session started, as one short label; pure so it is testable without a clock.

const DAY_MS = 24 * 60 * 60 * 1000;

export type StartedOptions = {
  locale?: string;
  timeZone?: string;
  /** Words the label around the date or the days; English ("Started …") when not given. */
  label?: (when: string) => string;
};

/**
 * Under a day old: the local start date and time ("Started Dec 14, 22:18"). From 24 hours on: whole
 * days, rounded down ("Started 3 days ago"). `Intl` does the formatting so a locale switch is one
 * parameter. Returns null when `createdAt` does not parse.
 */
export function formatStarted(createdAt: string, now: Date, options: StartedOptions = {}): string | null {
  const started = Date.parse(createdAt);
  if (Number.isNaN(started)) return null;
  const { locale = "en", timeZone, label = (when: string) => `Started ${when}` } = options;
  const age = now.getTime() - started;
  if (age >= DAY_MS) {
    const days = Math.floor(age / DAY_MS);
    return label(new Intl.RelativeTimeFormat(locale, { numeric: "always" }).format(-days, "day"));
  }
  const when = new Intl.DateTimeFormat(locale, {
    month: "short",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
    hourCycle: "h23",
    timeZone,
  }).format(started);
  return label(when);
}

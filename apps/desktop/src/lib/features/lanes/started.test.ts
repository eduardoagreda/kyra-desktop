import { expect, test } from "vitest";
import { formatStarted } from "./started";

const created = "2026-12-14T22:18:00Z";
const after = (ms: number) => new Date(Date.parse(created) + ms);
const HOUR = 3_600_000;
const DAY = 24 * HOUR;

test("a session younger than a day shows its start date and time", () => {
  expect(formatStarted(created, after(2 * HOUR), { timeZone: "UTC" })).toBe("Started Dec 14, 22:18");
});

test("the start time is shown in the given time zone, not UTC", () => {
  expect(formatStarted(created, after(HOUR), { timeZone: "America/Mexico_City" })).toBe("Started Dec 14, 16:18");
});

test("exactly 24 hours reads as one day ago", () => {
  expect(formatStarted(created, after(DAY), { timeZone: "UTC" })).toBe("Started 1 day ago");
});

test("days are counted in whole days, rounded down", () => {
  expect(formatStarted(created, after(3 * DAY + 20 * HOUR), { timeZone: "UTC" })).toBe("Started 3 days ago");
});

test("the locale is a parameter, so another language needs no code change", () => {
  expect(formatStarted(created, after(3 * DAY), { timeZone: "UTC", locale: "es-MX" })).toBe("Started hace 3 días");
});

test("an unparseable start time shows nothing instead of Invalid Date", () => {
  expect(formatStarted("not a date", after(HOUR), { timeZone: "UTC" })).toBeNull();
});

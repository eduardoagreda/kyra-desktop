import { expect, test } from "vitest";
import { announce, CHECK_RETRY_MS, checkStatus, LOOK_AGAIN_MS, mayOpenSettings, mayShowOffer, onOffer, wanted, type Offer } from "./offer";

const offer = (version: string): Offer => ({ version, current: "0.2.9", notes: [], canInstall: true, download: null });

test("with no offer there is nothing to show, asked or not", () => {
  expect(onOffer(null, null, false)).toEqual({ show: false });
  expect(onOffer(null, "0.3.0", true)).toEqual({ show: false });
});

test("a version not announced yet opens the dialog by itself", () => {
  expect(onOffer(offer("0.3.0"), null, false)).toEqual({ show: true });
});

test("a version already announced does not open it again, unless it is asked for", () => {
  expect(onOffer(offer("0.3.0"), "0.3.0", false)).toEqual({ show: false });
  expect(onOffer(offer("0.3.0"), "0.3.0", true)).toEqual({ show: true });
});

test("a newer version than the one announced opens it", () => {
  expect(onOffer(offer("0.3.1"), "0.3.0", false)).toEqual({ show: true });
});

test("closing the dialog records the version it announced", () => {
  expect(announce(offer("0.3.0"))).toEqual({ announcedVersion: "0.3.0" });
});

test("a pre-release is offered only to who wants them, and a version always", () => {
  expect(wanted(offer("0.7.2-rc.30"), false)).toBeNull();
  expect(wanted(offer("0.7.2-rc.30"), true)).toEqual(offer("0.7.2-rc.30"));
  expect(wanted(offer("0.7.2"), false)).toEqual(offer("0.7.2"));
  expect(wanted(offer("0.7.2+a-b"), false)).toEqual(offer("0.7.2+a-b"));
  expect(wanted(null, true)).toBeNull();
});

test("Kyra does not look by itself again within an hour", () => {
  expect(LOOK_AGAIN_MS).toBe(3_600_000);
});

test("a check that failed is tried again at 1, 5 and 30 minutes", () => {
  expect(CHECK_RETRY_MS).toEqual([60_000, 300_000, 1_800_000]);
});

const NONE = { news: false, settings: false, quit: false, close: false, restart: false };

test("the offer waits while any other dialog is on screen, what's new included", () => {
  expect(mayShowOffer(NONE)).toBe(true);
  for (const other of Object.keys(NONE)) expect(mayShowOffer({ ...NONE, [other]: true }), other).toBe(false);
});

test("the mark opens Settings unless a question is on screen", () => {
  const clear = { quit: false, close: false, restart: false };
  expect(mayOpenSettings(clear)).toBe(true);
  for (const question of Object.keys(clear)) expect(mayOpenSettings({ ...clear, [question]: true }), question).toBe(false);
});

test("before a check, and while one runs, the status says nothing of the check", () => {
  expect(checkStatus("none", null)).toEqual({ say: "nothing" });
  expect(checkStatus("checking", null)).toEqual({ say: "nothing" });
  // Empty while it runs, so that the same sentence said again is heard.
  expect(checkStatus("checking", "0.3.0")).toEqual({ say: "nothing" });
});

test("a check with nothing pending answers up to date, or why it failed", () => {
  expect(checkStatus("done", null)).toEqual({ say: "upToDate" });
  expect(checkStatus({ reason: "no network" }, null)).toEqual({ say: "failed", reason: "no network" });
});

test("with a version pending the answer is that version, however the check ended", () => {
  for (const check of ["none", "done", { reason: "no network" }] as const) {
    expect(checkStatus(check, "0.3.0")).toEqual({ say: "available", version: "0.3.0" });
  }
});

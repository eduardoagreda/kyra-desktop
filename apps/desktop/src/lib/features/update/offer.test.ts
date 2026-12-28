import { expect, test } from "vitest";
import { announce, CHECK_EVERY_MS, mayOpenSettings, mayShowOffer, onOffer, type Offer } from "./offer";

const offer = (version: string): Offer => ({ version, current: "0.2.9", notes: [], restartsService: false, canInstall: true });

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

test("Kyra asks again once a day", () => {
  expect(CHECK_EVERY_MS).toBe(86_400_000);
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

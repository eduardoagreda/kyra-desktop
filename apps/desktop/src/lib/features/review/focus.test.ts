import { expect, test } from "vitest";
import { focusAfter, isHeld, returnsToTerminal } from "./focus";

const code = { part: "code" } as const;
const file = (path: string) => ({ part: "list", path }) as const;
const now = (part: Partial<Parameters<typeof focusAfter>[2]> = {}) => ({
  code: true,
  paths: ["a.ts", "b.ts"],
  openPath: "b.ts",
  doc: false,
  ...part,
});

test("the body holding the focus means that nothing does", () => {
  const [body, input] = [{}, {}] as HTMLElement[];
  expect(isHeld({ activeElement: null, body })).toBe(false);
  expect(isHeld({ activeElement: body, body })).toBe(false);
  expect(isHeld({ activeElement: input, body })).toBe(true);
});

test("closing the review gives the keyboard to the terminal only when nothing else has it", () => {
  expect(returnsToTerminal({ open: false, held: false, dialog: false })).toBe(true);
  expect(returnsToTerminal({ open: false, held: true, dialog: false })).toBe(false);
  expect(returnsToTerminal({ open: false, held: false, dialog: true })).toBe(false);
  expect(returnsToTerminal({ open: true, held: false, dialog: false })).toBe(false);
});

test("the focus goes nowhere when it was not in the review or something holds it", () => {
  expect(focusAfter(null, false, now())).toBeNull();
  expect(focusAfter(code, true, now())).toBeNull();
  expect(focusAfter(file("a.ts"), true, now())).toBeNull();
});

test("the code of the next file takes the focus from the code of the one before", () => {
  expect(focusAfter(code, false, now())).toEqual(code);
});

test("a file that moves to the other group keeps the focus", () => {
  expect(focusAfter(file("a.ts"), false, now())).toEqual(file("a.ts"));
});

test("what is gone leaves the focus to the open file, and with nothing left to the terminal", () => {
  expect(focusAfter(file("gone.ts"), false, now())).toEqual(file("b.ts"));
  expect(focusAfter(file("gone.ts"), false, now({ openPath: "stale.ts" }))).toEqual(code);
  expect(focusAfter(code, false, now({ code: false }))).toEqual(file("b.ts"));
  expect(focusAfter(code, false, now({ code: false, paths: [], openPath: null }))).toBe("terminal");
  expect(focusAfter(file("a.ts"), false, now({ code: false, paths: [], openPath: null }))).toBe("terminal");
});

test("a document gives the keyboard to the next one, and with none to the terminal", () => {
  const doc = { part: "doc" } as const;
  expect(focusAfter(doc, false, now({ doc: true }))).toEqual(doc);
  expect(focusAfter(doc, false, now({ doc: false }))).toBe("terminal");
});

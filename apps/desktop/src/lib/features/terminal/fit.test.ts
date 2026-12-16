import { expect, test } from "vitest";
import { fitWhenVisible } from "./fit";

test("a hidden terminal is not fitted", () => {
  const fits = (width: number, height: number) => fitWhenVisible({ width, height });
  expect([fits(0, 0), fits(0, 300), fits(800, 0)]).toEqual([false, false, false]);
  expect(fits(800, 136)).toBe(true);
});

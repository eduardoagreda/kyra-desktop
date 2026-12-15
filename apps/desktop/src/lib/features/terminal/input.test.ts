import { expect, test } from "vitest";
import { encodeBinary, encodeInput } from "./input";

test("encodeInput passes control and multibyte input through untouched", () => {
  expect(Array.from(encodeInput("\x03\x1b[A€"))).toEqual([0x03, 0x1b, 0x5b, 0x41, 0xe2, 0x82, 0xac]);
});

test("encodeInput keeps carriage returns, trailing whitespace and NULs", () => {
  expect(Array.from(encodeInput("ls \r\n\0 "))).toEqual([0x6c, 0x73, 0x20, 0x0d, 0x0a, 0x00, 0x20]);
});

test("encodeBinary sends each char as one raw byte, high bytes included", () => {
  expect(Array.from(encodeBinary("\x1b[M\x80\xff"))).toEqual([0x1b, 0x5b, 0x4d, 0x80, 0xff]);
});

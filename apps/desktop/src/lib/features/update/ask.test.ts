import { afterEach, expect, test } from "vitest";
import { setLanguage } from "../../i18n/language.svelte";
import { askBytes } from "./ask";

afterEach(() => setLanguage("en"));

const text = (bytes: Uint8Array) => new TextDecoder().decode(bytes);

test("the request is one line, and its Enter goes apart", () => {
  const [line, enter, ...rest] = askBytes("Save it.");
  expect(text(line)).toBe("Save it.");
  expect([...enter]).toEqual([0x0d]);
  expect(rest).toEqual([]);
});

test("newlines and other control characters become spaces, so nothing is sent early or taken as a key", () => {
  expect(text(askBytes("  one\r\ntwo\n\nthree\tfour\x1b\x03five\u2028six  ")[0])).toBe("one two three four five six");
});

test("an empty text is the default request, in the language on screen", () => {
  const en = "Kyra is about to update. Save now what you learned in this session, with whatever memory you have, and reply when it is saved.";
  expect(text(askBytes("")[0])).toBe(en);
  expect(text(askBytes(" \n ")[0])).toBe(en);
  setLanguage("es");
  expect(text(askBytes("")[0])).toBe(
    "Kyra está por actualizarse. Guarda ahora lo que aprendiste en esta sesión, con la memoria que tengas, y responde cuando esté guardado.",
  );
});

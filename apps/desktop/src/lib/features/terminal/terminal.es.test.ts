// The terminal's own lines and problems in Spanish; the cause that comes from the backend stays as it came.
import { afterEach, expect, test } from "vitest";
import { setLanguage } from "../../i18n/language.svelte";
import { createAttachStream, exitLine } from "./stream";

afterEach(() => setLanguage("en"));

test("the exit line and a daemon error are worded in the language on screen", () => {
  expect(exitLine(1)).toBe("\r\n[Process exited 1]\r\n");
  setLanguage("es");
  expect(exitLine(1)).toBe("\r\n[Proceso terminado 1]\r\n");
  expect(exitLine(null)).toBe("\r\n[Proceso terminado ?]\r\n");
  const stream = createAttachStream({ resetOnFirst: false });
  expect(stream.handle({ event: "Message", data: { Error: { code: "no_session", message: "no such session" } } } as never)).toEqual([
    { kind: "error", message: "error del servicio no_session: no such session" },
  ]);
});

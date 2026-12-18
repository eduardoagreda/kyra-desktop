// @vitest-environment happy-dom
// The quit dialog and its notices in Spanish.
import { flushSync, mount, unmount } from "svelte";
import { afterEach, expect, test } from "vitest";
import { setLanguage } from "../../i18n/language.svelte";
import type { AgentInfo } from "../../platform/protocol";
import QuitDialog from "./QuitDialog.svelte";
import { stopLabel } from "./quit";

const agent = { session_id: "s", name: "claude", footprint_kib: 512 * 1024 } as AgentInfo;
let app: Record<string, unknown> | undefined;
afterEach(() => {
  if (app) unmount(app);
  app = undefined;
  setLanguage("en");
});

test("the dialog asks in Spanish and the agents line keeps the names and sizes", () => {
  setLanguage("es");
  app = mount(QuitDialog, { target: document.body, props: { agents: [agent], titleOf: () => "kyra", onConfirm() {}, onCancel() {} } });
  flushSync();
  expect(document.querySelector("h2")!.textContent).toBe("¿Salir de Kyra?");
  expect([...document.querySelectorAll("label")].map((l) => l.textContent!.trim())).toEqual([
    "Detener agentes (1 en ejecución, ~512 MB)",
    "No volver a preguntar",
  ]);
  expect(document.querySelector("li")!.textContent).toBe("kyra · claude · 512 MB");
  expect([...document.querySelectorAll("button")].map((b) => b.textContent)).toEqual(["Cancelar", "Salir"]);
});

test("the stop label is worded in the language on screen", () => {
  expect(stopLabel([agent])).toBe("Stop agents (1 running, ~512 MB)");
  setLanguage("es");
  expect(stopLabel([agent])).toBe("Detener agentes (1 en ejecución, ~512 MB)");
});

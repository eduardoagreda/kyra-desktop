// @vitest-environment happy-dom
// The lanes' texts in Spanish: what the list, the close dialog and the lost pane say once the language is Spanish.
import { flushSync, mount, unmount } from "svelte";
import { afterEach, expect, test } from "vitest";
import { setLanguage } from "../../i18n/language.svelte";
import CloseDialog from "./CloseDialog.svelte";
import type { Lane } from "./lanes";
import LaneList from "./LaneList.svelte";
import LostPane from "./LostPane.svelte";
import { laneStatus } from "./place";

const lane: Lane = {
  id: "a", command: ["/bin/zsh", "-l"], cwd: "/x/a", createdAt: "2026-12-14T00:00:00Z", status: "running",
  exitCode: null, liveCwd: null, foreground: "claude", git: null,
  agent: { state: "blocked", need: "permission", seen: false } as Lane["agent"],
  title: null,
};
let app: Record<string, unknown> | undefined;
afterEach(() => {
  if (app) unmount(app);
  app = undefined;
  setLanguage("en");
});

test("the list, its status and its buttons speak Spanish, and follow the language when it changes", () => {
  app = mount(LaneList, {
    target: document.body,
    props: { lanes: [lane], home: "/x", shownId: "a", shows: { a: { code: null, doc: true } }, onSelect() {}, onClose() {} },
  });
  flushSync();
  expect(document.querySelector("ul.lanes")!.getAttribute("aria-label")).toBe("Sessions");
  setLanguage("es");
  flushSync();
  expect(document.querySelector("ul.lanes")!.getAttribute("aria-label")).toBe("Sesiones");
  expect(document.querySelector(".status")!.textContent).toBe("claude · necesita permiso");
  expect(document.querySelector(".shows")!.getAttribute("aria-label")).toBe("Muestra claude, un documento");
  expect(document.querySelector(".forget")!.getAttribute("aria-label")).toBe("Cerrar sesión");
  expect(document.querySelector(".started")!.textContent).toMatch(/^Iniciada /);
});

test("a status is worded in the language on screen", () => {
  setLanguage("es");
  expect(laneStatus({ ...lane, status: "exited", exitCode: 1 })).toBe("terminó 1");
  expect(laneStatus({ ...lane, agent: null, foreground: "vim" })).toBe("en ejecución · vim");
});

test("the close dialog asks in Spanish, with the agent's name kept", () => {
  setLanguage("es");
  app = mount(CloseDialog, { target: document.body, props: { title: "kyra", agent: "claude", onConfirm() {}, onCancel() {} } });
  flushSync();
  expect(document.querySelector("h2")!.textContent).toBe("¿Cerrar kyra?");
  expect(document.querySelector("p")!.textContent).toBe(
    "claude se está ejecutando en esta terminal. Al cerrarla, se detiene claude y todo lo que estaba haciendo.",
  );
  expect([...document.querySelectorAll("button")].map((b) => b.textContent)).toEqual(["Cancelar", "Cerrar"]);
});

test("a lost terminal says so in Spanish", () => {
  setLanguage("es");
  app = mount(LostPane, { target: document.body, props: { folder: "~/kyra" } });
  flushSync();
  expect(document.querySelector("p")!.textContent).toBe(
    "Esta terminal se perdió cuando se detuvo su servicio de sesiones. Su pantalla no se guardó.",
  );
});

test("a state of the agent Kyra does not know yet is shown as it came, and an unknown need asks for you", () => {
  setLanguage("es");
  const of = (agent: unknown) => ({ ...lane, status: "running", foreground: "claude", agent }) as Lane;
  expect(laneStatus(of({ state: "thinking" }))).toBe("claude · thinking");
  expect(laneStatus(of({ state: "blocked", need: "coffee" }))).toBe("claude · te necesita");
});

// @vitest-environment happy-dom
import { flushSync, mount, unmount } from "svelte";
import { afterEach, expect, test, vi } from "vitest";
import { setLanguage } from "../../i18n/language.svelte";
import type { Lang } from "../../i18n/i18n";
import type { LaneAgent } from "./agents";
import type { Preparation } from "./preparing";
import type { Step } from "./prepare";
import PrepareDialog from "./PrepareDialog.svelte";

const AGENTS: LaneAgent[] = [
  { id: "a", lane: "api", name: "claude", kind: "busy" },
  { id: "b", lane: "web", name: "codex", kind: "busy" },
  { id: "u", lane: "docs", name: "claude", kind: "unknown" },
  { id: "f", lane: "cli", name: "claude", kind: "free" },
  { id: "v", lane: "notes", name: "vim", kind: "other" },
];
const KEPT = { asked: [], askedAt: {}, done: [], passed: [], seen: {}, interrupted: [], skipped: [], failed: [], leftOut: [] };
const choose = (more: Partial<Extract<Step, { at: "choose" }>> = {}): Step => ({ at: "choose", agents: AGENTS, kept: KEPT, ...more });
const saving = (more: Partial<Extract<Step, { at: "saving" }>> = {}): Step => ({ at: "saving", ...KEPT, pending: ["f"], late: [], unasked: [], agents: AGENTS, ...more });

let app: Record<string, unknown> | undefined;
afterEach(() => {
  if (app) unmount(app);
  app = undefined;
  setLanguage("en");
});

function open(step: Step, lang: Lang = "en", agents = AGENTS, needs = ["b"]) {
  if (app) unmount(app);
  setLanguage(lang);
  const calls = { onWait: vi.fn(), onStop: vi.fn(), onAskToo: vi.fn(), onGoOn: vi.fn(), onHide: vi.fn() };
  const view: Preparation = { step, agents, needs, shown: true };
  app = mount(PrepareDialog, { target: document.body, props: { view, ...calls } });
  flushSync();
  const dialog = document.querySelector<HTMLElement>("[role=dialog], [role=region]")!;
  const lines = () => [...dialog.querySelectorAll("li")].map((li) => li.textContent!.replace(/\s+/g, " ").trim());
  const buttons = () => [...dialog.querySelectorAll("button")].map((b) => b.textContent!.trim());
  const press = (text: string) => [...dialog.querySelectorAll("button")].find((b) => b.textContent!.trim() === text)!.click();
  const key = (name: string) => dialog.dispatchEvent(new KeyboardEvent("keydown", { key: name, bubbles: true, cancelable: true }));
  const called = () => Object.entries(calls).flatMap(([name, fn]) => fn.mock.calls.map(() => name));
  return { calls, dialog, lines, buttons, press, key, called, text: () => dialog.textContent! };
}

const COPY = {
  en: {
    title: "Agents are still working",
    lines: ["api · claude · working", "web · codex · needs an answer", "docs · claude · state unknown", "notes · vim · Not asked: Kyra cannot write to it."],
    background: "Agents a shell runs in the background cannot be seen from here, and are not asked.",
    buttons: ["Wait for them to finish", "Stop and install"],
  },
  es: {
    title: "Hay agentes trabajando",
    lines: ["api · claude · trabajando", "web · codex · espera una respuesta", "docs · claude · estado desconocido", "notes · vim · No se le pidió: Kyra no puede escribirle."],
    background: "Aquí no se ven los agentes que una terminal ejecuta en segundo plano, y no se les pide nada.",
    buttons: ["Esperar a que terminen", "Detener e instalar"],
  },
} as const;

for (const lang of ["en", "es"] as const) {
  const copy = COPY[lang];
  test(`choose lists who is working and offers both choices (${lang})`, () => {
    const d = open(choose(), lang);
    expect(d.dialog.querySelector("h2")!.textContent).toBe(copy.title);
    expect(d.lines()).toEqual(copy.lines);
    expect(d.text()).toContain(copy.background);
    expect(d.buttons()).toEqual(copy.buttons);
    d.press(copy.buttons[0]);
    d.press(copy.buttons[1]);
    expect(d.called()).toEqual(["onWait", "onStop"]);
  });
}

test("Enter never chooses, and Esc only waits", () => {
  const d = open(choose());
  d.key("Enter");
  expect(d.called()).toEqual([]);
  d.key("Escape");
  expect(d.called()).toEqual(["onWait"]);
});

for (const [lang, stopping, left, not] of [
  ["en", "Stopping api…", "web is not being interrupted.", "api did not stop."],
  ["es", "Deteniendo api…", "A web no se le interrumpe.", "api no se detuvo."],
] as const) {
  test(`choose names who is being stopped, who is not, and who did not stop (${lang})`, () => {
    const d = open(choose({ stopping: { ids: ["a"], notInterrupted: ["b"], until: 1 } }), lang);
    expect(d.text()).toContain(stopping);
    expect(d.text()).toContain(left);
    expect(d.text()).not.toContain(not);
    const after = open(choose({ notStopped: ["a"] }), lang);
    expect(after.text()).toContain(not);
    expect(after.text()).not.toContain(stopping);
  });
}

for (const [lang, title, late, unasked, ask, goOn, hide] of [
  ["en", "Saving what was learned…", "api · claude not finished", "docs · claude state unknown", "Ask it too", "Go on", "Hide"],
  ["es", "Guardando lo aprendido…", "api · claude sin terminar", "docs · claude estado desconocido", "Pedirle también", "Continuar", "Ocultar"],
] as const) {
  test(`saving names who is awaited, who is late and who was not asked (${lang})`, () => {
    const plain = open(saving(), lang);
    expect(plain.dialog.querySelector("h2")!.textContent).toBe(title);
    expect(plain.lines()).toContain(`cli · claude ${lang === "en" ? "saving" : "guardando"}`);
    expect(plain.buttons()).toEqual([hide]);
    // It blocks nothing: the person goes on using Kyra, keys included.
    expect(plain.dialog.getAttribute("role")).toBe("region");
    expect(document.querySelector("[aria-modal], .backdrop")).toBeNull();
    expect(plain.dialog.contains(document.activeElement)).toBe(false);
    plain.key("Enter");
    plain.key("Escape");
    expect(plain.called()).toEqual([]);

    const d = open(saving({ late: ["a"], unasked: ["u"] }), lang);
    expect(d.lines()).toContain(late);
    expect(d.lines()).toContain(`${unasked} ${ask}`);
    expect(d.buttons()).toEqual([ask, hide, goOn]);
    d.press(ask);
    d.press(hide);
    d.press(goOn);
    expect(d.called()).toEqual(["onAskToo", "onGoOn", "onHide"]);
    expect(d.calls.onAskToo).toHaveBeenCalledWith(["u"]);
  });
}

for (const [lang, done, failed, goOn] of [
  ["en", "saved", "could not be asked", ["Hide", "Go on"]],
  ["es", "listo", "no se le pudo pedir", ["Ocultar", "Continuar"]],
] as const) {
  test(`saving keeps who finished in the list, and offers to go on without who could not be asked (${lang})`, () => {
    const agents: LaneAgent[] = [
      { id: "x", lane: "api", name: "claude", kind: "free" },
      { id: "y", lane: "web", name: "claude", kind: "free" },
    ];
    // While it is tried again it is also pending: it is still named as the one that could not be asked.
    for (const pending of [[], ["y"]]) {
      const d = open(saving({ agents, pending, asked: ["x"], done: ["x"], failed: ["y"] }), lang, agents, []);
      expect(d.lines()).toEqual([`api · claude ${done}`, `web · claude ${failed}`]);
      expect(d.buttons()).toEqual(goOn);
    }
  });
}

test("a lane that could not be asked yet says so", () => {
  // It got busy right before the write: a later look asks it.
  expect(open(saving({ pending: [] })).lines()).toContain("cli · claude not asked yet");
  expect(open(saving({ pending: [] }), "es").lines()).toContain("cli · claude todavía sin pedir");
});

test("with only lanes not asked there is Go on", () => {
  expect(open(saving({ pending: [], unasked: ["u"] })).buttons()).toEqual(["Ask it too", "Hide", "Go on"]);
});

test("once everything is saved, or while it waits, there is no dialog: the install has its own", () => {
  for (const step of [{ at: "ready" }, { at: "waiting", until: 1, kept: KEPT }] as Step[]) {
    expect(open(step).dialog).toBeNull();
  }
});

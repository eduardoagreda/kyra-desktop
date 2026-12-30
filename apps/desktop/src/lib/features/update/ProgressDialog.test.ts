// @vitest-environment happy-dom
import { flushSync, mount, unmount } from "svelte";
import { afterEach, expect, test, vi } from "vitest";
import { setLanguage } from "../../i18n/language.svelte";
import type { Lang } from "../../i18n/i18n";
import { downloaded, failed, installed, reported, saved, startProgress, type Progress } from "./progress";
import ProgressDialog, { REPORT_HOLD_MS } from "./ProgressDialog.svelte";

let app: Record<string, unknown> | undefined;
afterEach(() => {
  if (app) unmount(app);
  app = undefined;
  setLanguage("en");
});

function open(view: Progress, lang: Lang = "en") {
  setLanguage(lang);
  const onHide = vi.fn();
  const onClose = vi.fn();
  app = mount(ProgressDialog, { target: document.body, props: { view, onHide, onClose } });
  flushSync();
  const dialog = document.querySelector<HTMLElement>("[role=dialog], [role=region]")!;
  const lines = () => [...dialog.querySelectorAll("li")].map((li) => li.textContent!.replace(/\s+/g, " ").trim());
  const buttons = () => [...dialog.querySelectorAll("button")];
  const key = (name: string) => dialog.dispatchEvent(new KeyboardEvent("keydown", { key: name, bubbles: true, cancelable: true }));
  return { onHide, onClose, dialog, lines, buttons, key, title: () => dialog.querySelector("h2")!.textContent };
}

const MB = 1024 * 1024;
const downloading = () => reported(startProgress("0.3.1"), { step: "download", done: 1.5 * MB, total: 12 * MB });

const COPY = {
  en: {
    title: "Updating to Kyra 0.3.1",
    lines: ["Download in progress 1.5 of 12.0 MB", "Save what was learned waiting", "Sign waiting", "Get ready waiting"],
    between: ["Download done 12.0 MB", "Save what was learned done", "Sign waiting", "Get ready waiting"],
    all: ["Download done 12.0 MB", "Save what was learned done", "Sign done", "Get ready done"],
    hide: "Hide",
    close: "Close",
    failedTitle: "Kyra was not updated",
    failedLines: ["Download failed", "Save what was learned waiting", "Sign waiting", "Get ready waiting"],
    why: "The new version could not be downloaded. Check the network connection.",
    unchanged: "Your Kyra is as it was.",
  },
  es: {
    title: "Actualizando a Kyra 0.3.1",
    lines: ["Descargar en curso 1,5 de 12,0 MB", "Guardar lo aprendido pendiente", "Firmar pendiente", "Preparar pendiente"],
    between: ["Descargar hecho 12,0 MB", "Guardar lo aprendido hecho", "Firmar pendiente", "Preparar pendiente"],
    all: ["Descargar hecho 12,0 MB", "Guardar lo aprendido hecho", "Firmar hecho", "Preparar hecho"],
    hide: "Ocultar",
    close: "Cerrar",
    failedTitle: "Kyra no se actualizó",
    failedLines: ["Descargar falló", "Guardar lo aprendido pendiente", "Firmar pendiente", "Preparar pendiente"],
    why: "No se pudo descargar la versión nueva. Revisa la conexión a la red.",
    unchanged: "Tu Kyra quedó como estaba.",
  },
} as const;

for (const lang of ["en", "es"] as const) {
  const copy = COPY[lang];

  test(`it draws the four steps, with how far the download is (${lang})`, () => {
    const { title, lines, dialog, buttons } = open(downloading(), lang);
    expect(title()).toBe(copy.title);
    expect(lines()).toEqual(copy.lines);
    const bar = dialog.querySelector("progress")!;
    expect([bar.max, bar.value]).toEqual([12 * MB, 1.5 * MB]);
    expect(buttons().map((b) => b.textContent)).toEqual([copy.hide]);
    expect(dialog.querySelector("[role=alert]")).toBeNull();
  });

  test(`steps that ended say so, and only the running download has a bar (${lang})`, () => {
    const between = open(saved(downloaded(downloading())), lang);
    expect(between.lines()).toEqual(copy.between);
    expect(between.dialog.querySelector("progress")).toBeNull();
    unmount(app!);
    app = undefined;
    document.body.innerHTML = "";
    expect(open(installed(downloading()), lang).lines()).toEqual(copy.all);
  });

  test(`a failure says why and that Kyra is unchanged, never what Rust said, and only closes (${lang})`, () => {
    const view = failed(downloading(), { message: "update.failed.network", code: "network", detail: "the download failed: offline" });
    const { title, lines, dialog, buttons, onClose, onHide } = open(view, lang);
    expect(title()).toBe(copy.failedTitle);
    expect(lines()).toEqual(copy.failedLines);
    expect(dialog.querySelector("[role=alert]")!.textContent).toBe(copy.why);
    expect(dialog.textContent).not.toContain("the download failed: offline");
    expect(dialog.textContent).toContain(copy.unchanged);
    expect(buttons().map((b) => b.textContent)).toEqual([copy.close]);
    buttons()[0].click();
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(onHide).not.toHaveBeenCalled();
  });
}

test("a download of unknown size has a bar with no end and no figures", () => {
  const view = reported(startProgress("0.3.1"), { step: "download", done: 1024, total: 0 });
  const { dialog, lines } = open(view);
  expect(dialog.querySelector("progress")!.hasAttribute("value")).toBe(false);
  expect(lines()[0]).toBe("Download in progress");
});

test("while it runs it blocks nothing: it takes no focus and no key, and only its button hides it", () => {
  const { dialog, buttons, key, onHide, onClose } = open(downloading());
  expect(dialog.getAttribute("role")).toBe("region");
  expect(document.querySelector("[aria-modal], .backdrop")).toBeNull();
  expect(dialog.contains(document.activeElement)).toBe(false);
  key("Escape");
  key("Enter");
  expect(onHide).not.toHaveBeenCalled();
  buttons()[0].click();
  expect(onHide).toHaveBeenCalledTimes(1);
  expect(onClose).not.toHaveBeenCalled();
});

test("a failure is a dialog of its own, over the rest", () => {
  const { dialog } = open(failed(downloading(), { message: "update.failed.other", code: "other", detail: null }));
  expect([dialog.getAttribute("role"), dialog.getAttribute("aria-modal")]).toEqual(["dialog", "true"]);
  expect(document.activeElement).toBe(dialog);
});

test("Esc closes it once it failed, and Enter, which can be meant for a terminal, does not", () => {
  const { key, onHide, onClose } = open(failed(downloading(), { message: "update.failed.other", code: "other", detail: null }));
  key("Enter");
  expect(onClose).not.toHaveBeenCalled();
  key("Escape");
  expect(onClose).toHaveBeenCalledTimes(1);
  expect(onHide).not.toHaveBeenCalled();
});

const REPORT = {
  en: { button: "Report this failure", hint: "It opens a GitHub issue already written, for you to read and send.", failed: "The issue could not be opened in the browser." },
  es: { button: "Reportar este fallo", hint: "Abre un issue de GitHub ya escrito, para que lo leas y lo envíes.", failed: "No se pudo abrir el issue en el navegador." },
} as const;

function openFailed(lang: Lang, onReport?: () => Promise<void>) {
  setLanguage(lang);
  const onClose = vi.fn();
  const view = failed(downloading(), { message: "update.failed.network", code: "network", detail: "offline" });
  app = mount(ProgressDialog, { target: document.body, props: { view, onHide: vi.fn(), onClose, onReport } });
  flushSync();
  const dialog = document.querySelector<HTMLElement>("[role=dialog]")!;
  return { dialog, onClose, buttons: () => [...dialog.querySelectorAll("button")] };
}

for (const lang of ["en", "es"] as const) {
  test(`a failure that can be reported has its button and says what it does, and stays open (${lang})`, async () => {
    const onReport = vi.fn(() => Promise.resolve());
    const { dialog, buttons, onClose } = openFailed(lang, onReport);
    expect(buttons().map((b) => b.textContent)).toEqual([REPORT[lang].button, COPY[lang].close]);
    expect(dialog.textContent).toContain(REPORT[lang].hint);
    buttons()[0].click();
    await Promise.resolve();
    flushSync();
    expect(onReport).toHaveBeenCalledTimes(1);
    expect(onClose).not.toHaveBeenCalled();
    expect(dialog.textContent).not.toContain(REPORT[lang].failed);
  });

  test(`an issue that could not be opened is told (${lang})`, async () => {
    const { dialog, buttons } = openFailed(lang, () => Promise.reject(new Error("no browser")));
    buttons()[0].click();
    await Promise.resolve();
    await Promise.resolve();
    flushSync();
    expect(dialog.textContent).toContain(REPORT[lang].failed);
    expect(dialog.textContent).not.toContain("no browser");
  });
}

test("with nothing to report with, a failure only closes", () => {
  const { dialog, buttons } = openFailed("en");
  expect(buttons().map((b) => b.textContent)).toEqual(["Close"]);
  expect(dialog.textContent).not.toContain(REPORT.en.hint);
});

test("an update that runs has no report button", () => {
  const { buttons } = open(downloading());
  expect(buttons().map((b) => b.textContent)).toEqual(["Hide"]);
});

test("a report that fails at once is told as one that could not be opened", async () => {
  const { dialog, buttons } = openFailed("en", () => {
    throw new Error("no browser");
  });
  buttons()[0].click();
  await new Promise((resolve) => setTimeout(resolve));
  flushSync();
  expect(dialog.textContent).toContain(REPORT.en.failed);
});

test("pressing again while the issue is being opened opens no second one", async () => {
  let opened!: () => void;
  const onReport = vi.fn(() => new Promise<void>((resolve) => (opened = resolve)));
  const { buttons } = openFailed("en", onReport);
  buttons()[0].click();
  buttons()[0].click();
  expect(onReport).toHaveBeenCalledTimes(1);
  opened();
  await new Promise((resolve) => setTimeout(resolve));
  buttons()[0].click();
  expect(onReport).toHaveBeenCalledTimes(2);
});

test("a report slow to open its issue opens no second one while it is pending", async () => {
  vi.useFakeTimers();
  try {
    const onReport = vi.fn(() => new Promise<void>((resolve) => setTimeout(resolve, 6_000)));
    const { buttons } = openFailed("en", onReport);
    buttons()[0].click();
    await vi.advanceTimersByTimeAsync(5_500);
    buttons()[0].click();
    await vi.advanceTimersByTimeAsync(500);
    expect(onReport).toHaveBeenCalledTimes(1);
  } finally {
    vi.useRealTimers();
  }
});

test("a report that never ends does not leave the button dead", () => {
  vi.useFakeTimers();
  try {
    const onReport = vi.fn(() => new Promise<void>(() => {}));
    const { buttons } = openFailed("en", onReport);
    buttons()[0].click();
    buttons()[0].click();
    expect(onReport).toHaveBeenCalledTimes(1);
    vi.advanceTimersByTime(REPORT_HOLD_MS);
    buttons()[0].click();
    expect(onReport).toHaveBeenCalledTimes(2);
  } finally {
    vi.useRealTimers();
  }
});

test("a report given up on says nothing over the one pressed after it", async () => {
  vi.useFakeTimers();
  try {
    const ends: ((cause: Error) => void)[] = [];
    const onReport = vi.fn(() => new Promise<void>((_, reject) => ends.push(reject)));
    const { dialog, buttons } = openFailed("en", onReport);
    buttons()[0].click();
    vi.advanceTimersByTime(REPORT_HOLD_MS);
    buttons()[0].click();
    ends[0](new Error("late"));
    await vi.advanceTimersByTimeAsync(0);
    flushSync();
    expect(dialog.textContent).not.toContain(REPORT.en.failed);
    // The second one still holds the button.
    buttons()[0].click();
    expect(onReport).toHaveBeenCalledTimes(2);
  } finally {
    vi.useRealTimers();
  }
});

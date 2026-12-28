// @vitest-environment happy-dom
import { flushSync, mount, unmount } from "svelte";
import { afterEach, expect, test, vi } from "vitest";
import { setLanguage } from "../../i18n/language.svelte";
import type { Lang } from "../../i18n/i18n";
import type { UpdateIdentity } from "../../platform/protocol";
import type { Offer } from "./offer";
import UpdateDialog from "./UpdateDialog.svelte";

const OFFER: Offer = {
  version: "0.3.1",
  current: "0.2.9",
  notes: [
    { version: "0.3.1", en: "- The newer fix.", es: "- El arreglo nuevo." },
    { version: "0.3.0", en: "- The older change.", es: "- El cambio anterior." },
  ],
  restartsService: false,
  canInstall: true,
};

let app: Record<string, unknown> | undefined;
afterEach(() => {
  if (app) unmount(app);
  app = undefined;
  setLanguage("en");
});

function open(lang: Lang = "en", offer: Partial<Offer> = {}, installs = false, identity: UpdateIdentity | null = null) {
  setLanguage(lang);
  const onClose = vi.fn();
  const onUpdate = vi.fn();
  app = mount(UpdateDialog, { target: document.body, props: { offer: { ...OFFER, ...offer }, lang, installs, identity, onClose, onUpdate } });
  flushSync();
  const dialog = document.querySelector<HTMLElement>("[role=dialog]")!;
  return { onClose, onUpdate, dialog, buttons: [...dialog.querySelectorAll("button")] };
}

const versions = (dialog: HTMLElement) => [...dialog.querySelectorAll("section")].map((s) => s.textContent!.replace(/\s+/g, " ").trim());

test("it names both versions and shows the notes of each one, newest first", () => {
  const { dialog, buttons } = open();
  expect(dialog.querySelector("h2")!.textContent).toBe("Kyra 0.3.1 is available");
  expect(dialog.textContent).toContain("You have 0.2.9.");
  expect(versions(dialog)).toEqual(["0.3.1 The newer fix.", "0.3.0 The older change."]);
  expect(buttons.map((b) => b.textContent)).toEqual(["Later"]);
});

test("it does so in Spanish", () => {
  const { dialog, buttons } = open("es");
  expect(dialog.querySelector("h2")!.textContent).toBe("Kyra 0.3.1 está disponible");
  expect(dialog.textContent).toContain("Tienes la 0.2.9.");
  expect(versions(dialog)).toEqual(["0.3.1 El arreglo nuevo.", "0.3.0 El cambio anterior."]);
  expect(buttons.map((b) => b.textContent)).toEqual(["Más tarde"]);
});

for (const [lang, warning, noInstall] of [
  ["en", "This version restarts the session service: your terminals will be closed.", "Kyra cannot install this version by itself on this computer."],
  ["es", "Esta versión reinicia el servicio de sesiones: tus terminales se cerrarán.", "Kyra no puede instalar esta versión por sí sola en este equipo."],
] as const) {
  test(`the warning shows only when the service restarts (${lang})`, () => {
    expect(open(lang).dialog.textContent).not.toContain(warning);
    unmount(app!);
    expect(open(lang, { restartsService: true }).dialog.textContent).toContain(warning);
  });

  test(`where Kyra cannot install, it says so and has no button to (${lang})`, () => {
    expect(open(lang).dialog.textContent).not.toContain(noInstall);
    unmount(app!);
    const { dialog, buttons } = open(lang, { canInstall: false });
    expect(dialog.textContent).toContain(noInstall);
    expect(buttons).toHaveLength(1);
  });
}

test("Later, Esc and Enter only close it, and nothing updates", () => {
  const { dialog, buttons, onClose, onUpdate } = open();
  expect(document.activeElement).toBe(dialog);
  buttons[0].click();
  dialog.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
  dialog.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
  expect(onClose).toHaveBeenCalledTimes(3);
  expect(onUpdate).not.toHaveBeenCalled();
});

test("notes are text from the release: no markup of theirs reaches the page", () => {
  const body = '<img src=x onerror="window.pwned=1"><script>window.pwned=2</script> [a](javascript:alert(1)) ![b](https://example.com/b.png)';
  const { dialog } = open("en", { notes: [{ version: "0.3.1", en: body, es: body }] });
  expect(dialog.querySelector("img, script, [src], [onerror], a[href^=javascript]")).toBeNull();
  expect(dialog.textContent).toContain("<script>window.pwned=2</script>");
});

test("a version that came twice does not break it", () => {
  const twice = [OFFER.notes[0], OFFER.notes[0]];
  const { dialog } = open("en", { notes: twice });
  expect(versions(dialog)).toHaveLength(2);
});

for (const [lang, written, update, later] of [
  ["en", "Every agent in a lane will be written to, to save what it learned.", "Update", "Later"],
  ["es", "Se le escribirá a cada agente en un carril para que guarde lo aprendido.", "Actualizar", "Más tarde"],
] as const) {
  test(`where the steps before installing exist, it says agents will be written to and Update starts them (${lang})`, () => {
    expect(open(lang).dialog.textContent).not.toContain(written);
    unmount(app!);
    const { dialog, buttons, onUpdate, onClose } = open(lang, {}, true);
    expect(dialog.textContent).toContain(written);
    expect(buttons.map((b) => b.textContent)).toEqual([later, update]);
    dialog.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
    expect(onUpdate).not.toHaveBeenCalled();
    buttons[1].click();
    expect(onUpdate).toHaveBeenCalledTimes(1);
    expect(onClose).toHaveBeenCalledTimes(1);
  });
}

test("where Kyra cannot install there is no Update and no line about the agents", () => {
  const { dialog, buttons } = open("en", { canInstall: false }, true);
  expect(buttons.map((b) => b.textContent)).toEqual(["Later"]);
  expect(dialog.textContent).not.toContain("written to");
});

for (const [lang, asksAgain] of [
  ["en", "macOS will ask for Kyra's permissions once more after this update, and not after the next ones."],
  ["es", "macOS volverá a pedir los permisos de Kyra una vez después de esta actualización, y no después de las siguientes."],
] as const) {
  test(`it says macOS will ask again only for an identity it has not seen for Kyra (${lang})`, () => {
    for (const identity of [null, "named", "own"] as const) {
      expect(open(lang, {}, true, identity).dialog.textContent).not.toContain(asksAgain);
      unmount(app!);
      app = undefined;
      document.body.innerHTML = "";
    }
    expect(open(lang, {}, true, "new").dialog.textContent).toContain(asksAgain);
  });
}

test("without the steps to install, nothing is said about permissions", () => {
  const line = "ask for Kyra's permissions";
  expect(open("en", {}, false, "new").dialog.textContent).not.toContain(line);
  unmount(app!);
  app = undefined;
  document.body.innerHTML = "";
  expect(open("en", { canInstall: false }, true, "new").dialog.textContent).not.toContain(line);
});

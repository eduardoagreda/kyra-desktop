// @vitest-environment happy-dom
import { flushSync, mount, unmount } from "svelte";
import { afterEach, expect, test, vi } from "vitest";
import { setLanguage } from "../../i18n/language.svelte";
import type { Lang } from "../../i18n/i18n";
import type { UpdateIdentity } from "../../platform/protocol";
import type { Offer } from "./offer";
import UpdateDialog from "./UpdateDialog.svelte";

// As on Linux, which has the .deb: on Windows, Download speaks of the installer.
vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Mozilla/5.0 (X11; Linux x86_64)");

const OFFER: Offer = {
  version: "0.3.1",
  current: "0.2.9",
  notes: [
    { version: "0.3.1", en: "- The newer fix.", es: "- El arreglo nuevo." },
    { version: "0.3.0", en: "- The older change.", es: "- El cambio anterior." },
  ],
  canInstall: true,
  download: null,
};

let app: Record<string, unknown> | undefined;
afterEach(() => {
  if (app) unmount(app);
  app = undefined;
  setLanguage("en");
});

function open(lang: Lang = "en", offer: Partial<Offer> = {}, identity: UpdateIdentity | null = null) {
  setLanguage(lang);
  const onClose = vi.fn();
  const onUpdate = vi.fn();
  const onDownload = vi.fn();
  app = mount(UpdateDialog, { target: document.body, props: { offer: { ...OFFER, ...offer }, lang, identity, onClose, onUpdate, onDownload } });
  flushSync();
  const dialog = document.querySelector<HTMLElement>("[role=dialog]")!;
  return { onClose, onUpdate, onDownload, dialog, buttons: [...dialog.querySelectorAll("button")] };
}

const versions = (dialog: HTMLElement) => [...dialog.querySelectorAll("section")].map((s) => s.textContent!.replace(/\s+/g, " ").trim());

test("it names both versions and shows the notes of each one, newest first", () => {
  const { dialog, buttons } = open();
  expect(dialog.querySelector("h2")!.textContent).toBe("Kyra 0.3.1 is available");
  expect(dialog.textContent).toContain("You have 0.2.9.");
  expect(versions(dialog)).toEqual(["0.3.1 The newer fix.", "0.3.0 The older change."]);
  expect(buttons.map((b) => b.textContent)).toEqual(["Later", "Update"]);
});

test("it does so in Spanish", () => {
  const { dialog, buttons } = open("es");
  expect(dialog.querySelector("h2")!.textContent).toBe("Kyra 0.3.1 está disponible");
  expect(dialog.textContent).toContain("Tienes la 0.2.9.");
  expect(versions(dialog)).toEqual(["0.3.1 El arreglo nuevo.", "0.3.0 El cambio anterior."]);
  expect(buttons.map((b) => b.textContent)).toEqual(["Más tarde", "Actualizar"]);
});

for (const [lang, warning, noInstall] of [
  ["en", "Before it restarts, Kyra tells you: the restart closes your terminals and opens them again in the same folders.", "Kyra cannot install this version by itself on this computer."],
  ["es", "Kyra te avisa antes de reiniciarse: el reinicio cierra tus terminales y las vuelve a abrir en las mismas carpetas.", "Kyra no puede instalar esta versión por sí sola en este equipo."],
] as const) {
  test(`it says that the restart closes the terminals only where Kyra installs (${lang})`, () => {
    expect(open(lang, { canInstall: false }).dialog.textContent).not.toContain(warning);
    unmount(app!);
    expect(open(lang).dialog.textContent).toContain(warning);
  });

  test(`where Kyra cannot install, it says so and has no button to (${lang})`, () => {
    expect(open(lang).dialog.textContent).not.toContain(noInstall);
    unmount(app!);
    const { dialog, buttons } = open(lang, { canInstall: false });
    expect(dialog.textContent).toContain(noInstall);
    expect(buttons).toHaveLength(1);
  });
}

test("Later and Esc only close it, and Enter does nothing: it comes up by itself, maybe while the person types", () => {
  const { dialog, buttons, onClose, onUpdate } = open();
  expect(document.activeElement).toBe(dialog);
  buttons[0].click();
  dialog.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
  dialog.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
  expect(onClose).toHaveBeenCalledTimes(2);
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
  test(`it says agents will be written to, and Update starts it (${lang})`, () => {
    const { dialog, buttons, onUpdate, onClose } = open(lang);
    expect(dialog.textContent).toContain(written);
    expect(buttons.map((b) => b.textContent)).toEqual([later, update]);
    dialog.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
    expect(onUpdate).not.toHaveBeenCalled();
    buttons[1].click();
    expect(onUpdate).toHaveBeenCalledTimes(1);
    expect(onClose).not.toHaveBeenCalled();
  });
}

test("where Kyra cannot install there is no Update and no line about the agents", () => {
  const { dialog, buttons } = open("en", { canInstall: false });
  expect(buttons.map((b) => b.textContent)).toEqual(["Later"]);
  expect(dialog.textContent).not.toContain("written to");
});

for (const [lang, asksAgain] of [
  ["en", "macOS will ask for Kyra's permissions once more after this update, and not after the next ones."],
  ["es", "macOS volverá a pedir los permisos de Kyra una vez después de esta actualización, y no después de las siguientes."],
] as const) {
  test(`it says macOS will ask again only for an identity it has not seen for Kyra (${lang})`, () => {
    for (const identity of [null, "named", "own"] as const) {
      expect(open(lang, {}, identity).dialog.textContent).not.toContain(asksAgain);
      unmount(app!);
      app = undefined;
      document.body.innerHTML = "";
    }
    expect(open(lang, {}, "new").dialog.textContent).toContain(asksAgain);
  });
}

test("where Kyra cannot install, nothing is said about permissions", () => {
  expect(open("en", { canInstall: false }, "new").dialog.textContent).not.toContain("ask for Kyra's permissions");
});

const PAGE = "https://github.com/eduardoagreda/kyra-desktop/releases/tag/v0.3.1";

for (const [lang, buttonTexts, how, noInstall] of [
  ["en", ["Later", "Download"], "Download the .deb, install it, then close Kyra and open it again. Your terminals stay open meanwhile.", "Kyra cannot install this version by itself on this computer."],
  ["es", ["Más tarde", "Descargar"], "Descarga el .deb, instálalo, cierra Kyra y vuelve a abrirla. Tus terminales siguen abiertas mientras tanto.", "Kyra no puede instalar esta versión por sí sola en este equipo."],
] as const) {
  test(`a Kyra from a .deb has Download, which says how to update (${lang})`, () => {
    const { dialog, buttons, onDownload, onUpdate, onClose } = open(lang, { canInstall: false, download: PAGE });
    expect(buttons.map((b) => b.textContent)).toEqual(buttonTexts);
    expect(dialog.textContent).toContain(how);
    expect(dialog.textContent).not.toContain(noInstall);
    dialog.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
    expect(onDownload).not.toHaveBeenCalled();
    buttons[1].click();
    expect(onDownload).toHaveBeenCalledTimes(1);
    expect(onUpdate).not.toHaveBeenCalled();
    expect(onClose).not.toHaveBeenCalled();
  });

  test(`with no .deb to download, nothing speaks of one (${lang})`, () => {
    const { dialog, buttons } = open(lang, { canInstall: false });
    expect(buttons.map((b) => b.textContent)).toEqual([buttonTexts[0]]);
    expect(dialog.textContent).toContain(noInstall);
    expect(dialog.textContent).not.toContain(how);
  });
}

const settled = async () => {
  await new Promise((resolve) => setTimeout(resolve));
  flushSync();
};

for (const [lang, said] of [
  ["en", "The download page could not be opened in the browser. Open it yourself:"],
  ["es", "No se pudo abrir la página de descarga en el navegador. Ábrela tú:"],
] as const) {
  test(`when the browser does not open, the dialog says so with the address, until a try that works (${lang})`, async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const { dialog, buttons, onDownload, onClose } = open(lang, { canInstall: false, download: PAGE });
    expect(dialog.textContent).not.toContain(said);
    onDownload.mockRejectedValueOnce(new Error("no opener"));
    buttons[1].click();
    await settled();
    const notice = dialog.querySelector("[role=alert]")!;
    expect(notice.textContent).toContain(said);
    expect(notice.querySelector(".address")!.textContent).toBe(PAGE);
    expect(onClose).not.toHaveBeenCalled();
    buttons[1].click();
    await settled();
    expect(dialog.querySelector("[role=alert]")).toBeNull();
  });
}

test("a click while the page is being opened does nothing", async () => {
  const { buttons, onDownload } = open("en", { canInstall: false, download: PAGE });
  let opened = () => {};
  onDownload.mockImplementationOnce(() => new Promise<void>((resolve) => (opened = resolve)));
  buttons[1].click();
  buttons[1].click();
  expect(onDownload).toHaveBeenCalledTimes(1);
  opened();
  await settled();
  buttons[1].click();
  expect(onDownload).toHaveBeenCalledTimes(2);
});

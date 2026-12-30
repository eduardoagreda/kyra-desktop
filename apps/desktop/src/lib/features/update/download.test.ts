import { afterEach, expect, test, vi } from "vitest";
import { setLanguage } from "../../i18n/language.svelte";
import { openDownload } from "./download";

const PAGE = "https://github.com/eduardoagreda/kyra-desktop/releases/tag/v0.3.1";

afterEach(() => {
  setLanguage("en");
  vi.restoreAllMocks();
});

const make = (open: () => Promise<void>) => ({ open: vi.fn(open), close: vi.fn(), notify: vi.fn() });

test("the page opens in the browser and then the dialog closes", async () => {
  const deps = make(async () => {});
  await openDownload(PAGE, deps);
  expect(deps.open).toHaveBeenCalledWith(PAGE);
  expect(deps.close).toHaveBeenCalledTimes(1);
  expect(deps.notify).not.toHaveBeenCalled();
});

for (const [lang, said] of [
  ["en", `The download page could not be opened in the browser. Open it yourself: ${PAGE}`],
  ["es", `No se pudo abrir la página de descarga en el navegador. Ábrela tú: ${PAGE}`],
] as const) {
  test(`when the browser does not open, a notice that stays says the address and the dialog stays (${lang})`, async () => {
    setLanguage(lang);
    vi.spyOn(console, "error").mockImplementation(() => {});
    const deps = make(() => Promise.reject(new Error("no opener")));
    await openDownload(PAGE, deps);
    expect(deps.notify).toHaveBeenCalledWith(said, { sticky: true });
    expect(deps.close).not.toHaveBeenCalled();
  });
}

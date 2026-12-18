import { describe, expect, it } from "vitest";
import { resolveLanguage, translate } from "./i18n";
import { en, es } from "./messages";

describe("resolveLanguage", () => {
  it("takes the language chosen in Settings", () => {
    expect(resolveLanguage("es", ["en-US"])).toBe("es");
    expect(resolveLanguage("en", ["es-MX"])).toBe("en");
  });

  it("follows the system when nothing was chosen, Spanish of any country included", () => {
    expect(resolveLanguage("system", ["es-MX", "en"])).toBe("es");
    expect(resolveLanguage("system", ["ES"])).toBe("es");
    expect(resolveLanguage("system", ["fr-FR", "es-ES"])).toBe("es");
    expect(resolveLanguage("system", ["en-GB"])).toBe("en");
  });

  it("falls back to English for a system language Kyra does not have", () => {
    expect(resolveLanguage("system", ["fr-FR", "de"])).toBe("en");
    expect(resolveLanguage("system", [])).toBe("en");
  });
});

describe("translate", () => {
  it("gives the text of the language, with its values in place", () => {
    expect(translate("en", "whatsNew.title", { version: "0.3.0" })).toBe("What's new in Kyra 0.3.0");
    expect(translate("es", "whatsNew.title", { version: "0.3.0" })).toBe("Novedades de Kyra 0.3.0");
  });

  it("names each language in the language on screen", () => {
    expect([translate("es", "settings.language.en"), translate("es", "settings.language.es")]).toEqual(["Inglés", "Español"]);
    expect([translate("en", "settings.language.en"), translate("en", "settings.language.es")]).toEqual(["English", "Spanish"]);
  });

  it("leaves a value that was not given as it is written, so a mistake shows", () => {
    expect(translate("en", "whatsNew.title")).toBe("What's new in Kyra {version}");
  });
});

describe("the Spanish texts", () => {
  it("have every key of the English ones, none empty, with the same values to fill", () => {
    const values = (text: string) => [...text.matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort();
    for (const key of Object.keys(en) as (keyof typeof en)[]) {
      expect(es[key], key).toBeTruthy();
      expect(values(es[key]), key).toEqual(values(en[key]));
    }
    expect(Object.keys(es).sort()).toEqual(Object.keys(en).sort());
  });
});

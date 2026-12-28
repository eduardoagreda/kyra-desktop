import { expect, test } from "vitest";
import { translate } from "../../i18n/i18n";
import { CommandFailed, CommandRefused } from "../../platform/errors";
import { updateFailure } from "./errors";

// One row per variant of `UpdateError` in src-tauri/src/update/error.rs.
const VARIANTS = [
  ["network", "The new version could not be downloaded. Check the network connection.", "No se pudo descargar la versión nueva. Revisa la conexión a la red."],
  ["not_verified", "The downloaded package is not the one the release published.", "El paquete descargado no es el que publicó la versión."],
  ["no_identity", "The identity that signed your Kyra is no longer in the keychain.", "La identidad que firmó tu Kyra ya no está en el llavero."],
  ["no_permission", "Kyra has no permission to write in the folder it is installed in.", "Kyra no tiene permiso para escribir en la carpeta donde está instalada."],
  ["unpack", "The downloaded package could not be unpacked.", "No se pudo desempaquetar el paquete descargado."],
  ["sign", "The new version could not be signed.", "No se pudo firmar la versión nueva."],
  ["swap", "The new version could not be put in place.", "No se pudo poner la versión nueva en su lugar."],
  ["state", "Kyra's saved files could not be copied or put back.", "No se pudieron copiar ni restaurar los archivos guardados de Kyra."],
  ["busy", "An update is already being installed.", "Ya se está instalando una actualización."],
  ["no_key", "This build cannot check an update.", "Esta versión compilada no puede comprobar una actualización."],
] as const;

test.each(VARIANTS)("a %s refusal has its sentence in both languages and keeps what Rust said", (code, en, es) => {
  const failure = updateFailure(new CommandRefused("update_download", code, "what Rust said"));
  const { message, detail } = failure;
  expect(failure.code).toBe(code);
  expect(translate("en", message)).toBe(en);
  expect(translate("es", message)).toBe(es);
  expect(detail).toBe("what Rust said");
});

test.each([
  ["a code it does not know", new CommandRefused("update_install", "toString", "why"), "why"],
  ["a plain failure", new CommandFailed("update_install", "a background task panicked"), "a background task panicked"],
  ["anything else", new Error("boom"), "boom"],
  ["a thrown string", "boom", "boom"],
])("%s is told as an update that could not be installed", (_name, cause, detail) => {
  const failure = updateFailure(cause);
  expect(translate("en", failure.message)).toBe("The update could not be installed.");
  expect(translate("es", failure.message)).toBe("No se pudo instalar la actualización.");
  expect(failure.detail).toBe(detail);
  expect(failure.code).toBe("other");
});

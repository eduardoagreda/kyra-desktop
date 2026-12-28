// The dialog that offers a new version.

export const en = {
  "update.title": "Kyra {version} is available",
  "update.current": "You have {current}.",
  "update.mark": "Kyra {version} available",
  "update.later": "Later",
  "update.install": "Update",
  "update.restartsService": "This version restarts the session service: your terminals will be closed.",
  "update.cannotInstall": "Kyra cannot install this version by itself on this computer.",
} as const;

export const es: Record<keyof typeof en, string> = {
  "update.title": "Kyra {version} está disponible",
  "update.current": "Tienes la {current}.",
  "update.mark": "Kyra {version} disponible",
  "update.later": "Más tarde",
  "update.install": "Actualizar",
  "update.restartsService": "Esta versión reinicia el servicio de sesiones: tus terminales se cerrarán.",
  "update.cannotInstall": "Kyra no puede instalar esta versión por sí sola en este equipo.",
};

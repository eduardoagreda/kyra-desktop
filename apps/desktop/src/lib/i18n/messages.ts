// The texts of the interface. English is the source: every key is written here first, and Spanish must have them all
// (its type says so). `{name}` is a value filled in when the text is shown.
//
// Screens move here one at a time; until they do, their texts stay in English in their own files.

export const en = {
  "dialog.done": "Done",

  "settings.title": "Settings",
  "settings.language": "Language",
  "settings.language.system": "Same as the system",
  "settings.reviewLayout": "Review layout",
  "settings.reviewLayout.sideBySide": "Side by side",
  "settings.reviewLayout.oneAtATime": "One at a time",
  "settings.docTree": "Tree of documents",
  "settings.docTree.popover": "Over the document, when its name is clicked",
  "settings.docTree.beside": "Beside the document",
  "settings.docTree.sidebar": "In the left column",
  "settings.laneShows": "What each lane shows",
  "settings.laneShows.icons": "Icons beside its name",
  "settings.laneShows.line": "A line with icons and names",
  "settings.windowOpacity": "Window opacity",
  "settings.confirmQuit": "Ask before quitting",
  "settings.stopAgents": "Stop agents when quitting",

  "whatsNew.title": "What's new in Kyra {version}",
} as const;

export type MessageKey = keyof typeof en;

export const es: Record<MessageKey, string> = {
  "dialog.done": "Listo",

  "settings.title": "Configuración",
  "settings.language": "Idioma",
  "settings.language.system": "El mismo que el sistema",
  "settings.reviewLayout": "Disposición de la revisión",
  "settings.reviewLayout.sideBySide": "Lado a lado",
  "settings.reviewLayout.oneAtATime": "Una a la vez",
  "settings.docTree": "Árbol de documentos",
  "settings.docTree.popover": "Sobre el documento, al hacer clic en su nombre",
  "settings.docTree.beside": "Junto al documento",
  "settings.docTree.sidebar": "En la columna izquierda",
  "settings.laneShows": "Qué muestra cada carril",
  "settings.laneShows.icons": "Íconos junto a su nombre",
  "settings.laneShows.line": "Una línea con íconos y nombres",
  "settings.windowOpacity": "Opacidad de la ventana",
  "settings.confirmQuit": "Preguntar antes de salir",
  "settings.stopAgents": "Detener los agentes al salir",

  "whatsNew.title": "Novedades de Kyra {version}",
};

/** The name of each language in itself, as the list in Settings shows it whatever the language on screen. */
export const LANGUAGE_NAMES = { en: "English", es: "Español" } as const;

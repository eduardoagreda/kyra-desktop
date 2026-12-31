// The texts of the interface, one file per area under `messages/`. English is the source: every key is written there
// first, and Spanish must have them all (its type says so). `{name}` is a value filled in when the text is shown.

import * as common from "./messages/common";
import * as documents from "./messages/documents";
import * as gitbash from "./messages/gitbash";
import * as review from "./messages/review";
import * as settings from "./messages/settings";
import * as update from "./messages/update";
import * as workspace from "./messages/workspace";

export const en = { ...common.en, ...settings.en, ...workspace.en, ...review.en, ...documents.en, ...update.en, ...gitbash.en } as const;

export type MessageKey = keyof typeof en;

export const es: Record<MessageKey, string> = {
  ...common.es,
  ...settings.es,
  ...workspace.es,
  ...review.es,
  ...documents.es,
  ...update.es,
  ...gitbash.es,
};

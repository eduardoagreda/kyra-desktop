// Why an update ended: the sentence to show, and what Rust said, which the dialog does not show.

import type { MessageKey } from "../../i18n/messages";
import { CommandFailed, CommandRefused } from "../../platform/errors";

/** `code` is the kind of failure, as a report names it: the code of the refusal, or `other`. */
export type Failure = { message: MessageKey; code: string; detail: string | null };

/** By the code of the refusal: one for each `UpdateError` of src-tauri/src/update/error.rs. */
const SENTENCES = new Map<string, MessageKey>([
  ["network", "update.failed.network"],
  ["not_verified", "update.failed.notVerified"],
  ["no_identity", "update.failed.noIdentity"],
  ["no_permission", "update.failed.noPermission"],
  ["unpack", "update.failed.unpack"],
  ["sign", "update.failed.sign"],
  ["swap", "update.failed.swap"],
  ["state", "update.failed.state"],
  ["busy", "update.failed.busy"],
  ["no_key", "update.failed.noKey"],
]);

/** A failure that is not such a refusal is still told, with what there is to say of it. */
export function updateFailure(cause: unknown): Failure {
  const code = cause instanceof CommandRefused && SENTENCES.has(cause.code) ? cause.code : "other";
  const known = SENTENCES.get(code);
  const detail = cause instanceof CommandFailed ? cause.detail : cause instanceof Error ? cause.message : String(cause);
  return { message: known ?? "update.failed.other", code, detail };
}

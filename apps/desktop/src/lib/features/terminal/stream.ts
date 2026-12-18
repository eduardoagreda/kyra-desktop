// Attach-stream state machine: daemon events in, terminal actions out. Pure, no xterm or Tauri.

import type { AttachEvent } from "../../platform/protocol";
import { t } from "../../i18n/language.svelte";

export type StreamAction =
  | { kind: "reset" }
  | { kind: "write"; bytes: Uint8Array }
  | { kind: "attached" }
  | { kind: "exited"; code: number | null }
  | { kind: "ended"; reason: string }
  | { kind: "error"; message: string };

/** ESC c (RIS): xterm's full reset, sent in-band so it keeps its place behind earlier writes. */
const RESET_BYTES = Uint8Array.of(0x1b, 0x63);

/** The bytes an action puts on xterm's single write queue; `null` for actions that do not write. */
export function toTerminalWrite(action: StreamAction): Uint8Array | null {
  if (action.kind === "reset") return RESET_BYTES;
  if (action.kind === "write") return action.bytes;
  return null;
}

/** The line a terminal ends with once its process exited; `?` when the daemon has no code. */
export function exitLine(code: number | null): string {
  return `\r\n${t("terminal.exited", { code: code ?? "?" })}\r\n`;
}

export const MAX_REATTACH_ATTEMPTS = 8;

/** Delay before reattach attempt `attempt` (0-based): 250 ms doubling, capped at 5 s. */
export function backoffMs(attempt: number): number {
  return Math.min(250 * 2 ** attempt, 5000);
}

export function decodeBase64(text: string): Uint8Array {
  return Uint8Array.from(atob(text), (char) => char.charCodeAt(0));
}

/**
 * One instance per attach. A reattach replays the whole scrollback, so `resetOnFirst` clears the
 * terminal before the first byte of that replay lands, keeping output from doubling.
 */
export function createAttachStream(options: { resetOnFirst: boolean }) {
  let pendingReset = options.resetOnFirst;
  let exited = false;

  function withReset(actions: StreamAction[]): StreamAction[] {
    if (!pendingReset) return actions;
    pendingReset = false;
    return [{ kind: "reset" }, ...actions];
  }

  function handle(event: AttachEvent): StreamAction[] {
    // The daemon closes the socket after `Exited`: that end is final, not a drop to recover from.
    if (event.event === "Ended") return exited ? [] : [{ kind: "ended", reason: event.data.reason }];
    const message = event.data;
    if (message === "Ok") return [];
    if ("Replay" in message) return withReset([{ kind: "write", bytes: decodeBase64(message.Replay.data) }]);
    if ("ReplayEnd" in message) return withReset([{ kind: "attached" }]);
    if ("Output" in message) return [{ kind: "write", bytes: decodeBase64(message.Output.data) }];
    if ("Exited" in message) {
      exited = true;
      return [{ kind: "exited", code: message.Exited.code }];
    }
    if ("Error" in message) {
      return [{ kind: "error", message: t("terminal.error.daemon", { code: message.Error.code, message: message.Error.message }) }];
    }
    return [];
  }

  return { handle };
}

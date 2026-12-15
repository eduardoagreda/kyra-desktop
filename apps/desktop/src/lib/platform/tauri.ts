// The only module that imports @tauri-apps/api: typed wrappers over the session commands.

import { Channel, invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { commandError } from "./errors";
import type { AttachEvent, Defaults, SessionInfo, SpawnSpec } from "./protocol";

export { CommandFailed, CommandRefused } from "./errors";
export type * from "./protocol";

async function call<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  try {
    return await invoke<T>(command, args);
  } catch (error) {
    throw commandError(command, error);
  }
}

export const appDefaults = () => call<Defaults>("app_defaults");
export const sessionCreate = (spec: SpawnSpec) => call<SessionInfo>("session_create", { spec });
export const sessionList = () => call<SessionInfo[]>("session_list");
/** Every session the daemon holds, exited ones included, oldest first. */
export const sessionRestore = () => call<SessionInfo[]>("session_restore");
export const sessionDetach = (id: string) => call<void>("session_detach", { id });
export const sessionKill = (id: string) => call<void>("session_kill", { id });
/** Drops an exited session from the daemon for good; the daemon refuses a running one. */
export const sessionForget = (id: string) => call<void>("session_forget", { id });
/** Folders that complete what was typed, as the text the field should become; never rejects for a bad path. */
export const folderSuggestions = (input: string) => call<string[]>("folder_suggestions", { input });
export const sessionResize = (id: string, cols: number, rows: number) =>
  call<void>("session_resize", { id, cols, rows });

/** `Vec<u8>` crosses as a JSON number array: a Uint8Array inside an argument object would not. */
export const sessionInput = (id: string, data: Uint8Array) =>
  call<void>("session_input", { id, data: Array.from(data) });

/** Opens the attach stream; resolves once the backend registered it, events follow on `onEvent`. */
export function sessionAttach(id: string, onEvent: (event: AttachEvent) => void): Promise<void> {
  const channel = new Channel<AttachEvent>();
  channel.onmessage = onEvent;
  return call<void>("session_attach", { id, channel });
}

/** The app menu's Close item (Cmd+W) emits this instead of closing the window. */
export const CLOSE_VIEW_EVENT = "close-view";

/** Calls `handler` on every Cmd+W; resolves to the function that stops listening. */
export const onCloseView = (handler: () => void): Promise<UnlistenFn> => listen(CLOSE_VIEW_EVENT, () => handler());

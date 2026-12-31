// The only module that imports @tauri-apps/api: typed wrappers over the session commands.

import { getVersion } from "@tauri-apps/api/app";
import { Channel, invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { Effect, EffectState, getCurrentWindow } from "@tauri-apps/api/window";
import { commandError } from "./errors";
import type { AgentInfo, AttachEvent, Defaults, GitBashStep, Offer, Preferences, SessionInfo, SpawnSpec, UpdateIdentity } from "./protocol";
import type { Changes, DocEntry, DocSource, DocView, LooseDoc, Evidence, FileView, InMain, Neighbour, Repo, ShownFile, Sol, Work, WorktreeMemory } from "./review";

export { CommandFailed, CommandRefused } from "./errors";
export type * from "./protocol";
export type * from "./review";

async function call<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  try {
    return await invoke<T>(command, args);
  } catch (error) {
    throw commandError(command, error);
  }
}

export const appDefaults = () => call<Defaults>("app_defaults");
/** Whether this computer has Git Bash now. */
export const shellFound = () => call<{ gitBash: boolean; gitInstalling: boolean }>("shell_found");
/** Downloads and installs Git for Windows, telling `onStep` each step; the last one is `ready` or `failed`. Call it
 * only when the person asked. */
export function gitBashInstall(onStep: (step: GitBashStep) => void): Promise<void> {
  const channel = new Channel<GitBashStep>();
  channel.onmessage = onStep;
  return call<void>("git_bash_install", { channel });
}
/** The version of this build, `x.y.z`, from tauri.conf.json. */
export const appVersion = () => getVersion();
/** Puts the native menu in the language of the interface. */
export const menuLanguage = (lang: "en" | "es") => call<void>("menu_language", { lang });
export const sessionCreate = (spec: SpawnSpec) => call<SessionInfo>("session_create", { spec });
export const sessionList = () => call<SessionInfo[]>("session_list");
/** Every session the daemon holds, exited ones included, oldest first. */
export const sessionRestore = () => call<SessionInfo[]>("session_restore");
export const sessionDetach = (id: string) => call<void>("session_detach", { id });
export const sessionKill = (id: string) => call<void>("session_kill", { id });
/** Drops an exited session from the daemon for good; the daemon refuses a running one. */
export const sessionForget = (id: string) => call<void>("session_forget", { id });
/** The user saw the status numbered `change`; a later one stays unseen. */
export const sessionSeen = (id: string, change: number) => call<void>("session_seen", { id, change });
/** Terminals that were running when the session service last stopped and that it no longer has. */
export const lostSessions = () => call<SessionInfo[]>("lost_sessions");
/** Removes a lost terminal for good; it does not come back when Kyra reopens. */
export const lostDismiss = (id: string) => call<void>("lost_dismiss", { id });
/** The running session service's version (0: too old to say) and the one this build carries. */
export const serviceVersion = () => call<{ running: number; expected: number }>("service_version");
/** Ends the session service, with every terminal, and starts this build's; `daemon-restarted` follows. */
export const serviceRestart = () => call<void>("service_restart");
/** Whether this build can install an update, known with no version offered. */
export const updateInstallable = () => call<boolean>("update_installable");
/** An update that was put back: the version, and why. */
export type Undone = { version: string; reason: string };
/** `was`, a lane the restart of an update closed, is now the terminal `now`. */
export type Reopened = { was: string; now: SessionInfo };
export type Opening = { undone: Undone | null; reopened: Reopened[] };
/** The window is drawn and the lanes listed; answers the update that was undone, once, and the lanes an update closed
 * and opened again. */
export const updateOpened = () => call<Opening>("update_opened");
/** The steps of installing an update, in their order. */
export type UpdateStep = "download" | "check" | "sign" | "install";
/** How far a step is; `done` and `total` are bytes of the download. */
export type UpdateProgressEvent = { step: UpdateStep; done: number; total: number };
export const UPDATE_PROGRESS_EVENT = "update-progress";
/** Calls `handler` on every step an update reports; resolves to the function that stops listening. */
export const onUpdateProgress = (handler: (progress: UpdateProgressEvent) => void): Promise<UnlistenFn> =>
  listen<UpdateProgressEvent>(UPDATE_PROGRESS_EVENT, (event) => handler(event.payload));
/** Downloads the package of `version` and checks it; resolves once it is ready to be installed. */
export const updateDownload = (version: string) => call<void>("update_download", { version });
/** Signs the downloaded version and leaves it ready: it opens with `updateInstall`, or the next time Kyra does. */
export const updatePrepare = (version: string) => call<void>("update_prepare", { version });
/** Puts the ready version in place; Kyra ends and opens again. */
export const updateInstall = () => call<void>("update_install");
/** Folders that complete what was typed, as the text the field should become; never rejects for a bad path. */
export const folderSuggestions = (input: string) => call<string[]>("folder_suggestions", { input });
export const sessionResize = (id: string, cols: number, rows: number) =>
  call<void>("session_resize", { id, cols, rows });

/**
 * Writes to a session, whether its stream is attached or not. `Vec<u8>` crosses as a JSON number array: a Uint8Array
 * inside an argument object would not.
 */
export const sessionWrite = (id: string, data: Uint8Array) =>
  call<void>("session_write", { id, data: Array.from(data) });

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

/** The app menu's New Terminal item (Cmd+T) emits this. */
export const NEW_TERMINAL_EVENT = "new-terminal";

/** Calls `handler` on every Cmd+T (a new terminal where the shown one is); resolves to the function that stops listening. */
export const onNewTerminal = (handler: () => void): Promise<UnlistenFn> =>
  listen(NEW_TERMINAL_EVENT, () => handler());

/** The app menu's Go to Folder item (Cmd+L) emits this. */
export const FOCUS_FOLDER_EVENT = "focus-folder";

/** Calls `handler` on every Cmd+L; resolves to the function that stops listening. */
export const onFocusFolder = (handler: () => void): Promise<UnlistenFn> =>
  listen(FOCUS_FOLDER_EVENT, () => handler());

/** The app menu's Review item (Cmd+D) emits this. */
export const TOGGLE_REVIEW_EVENT = "toggle-review";

/** Calls `handler` on every Cmd+D; resolves to the function that stops listening. */
export const onToggleReview = (handler: () => void): Promise<UnlistenFn> =>
  listen(TOGGLE_REVIEW_EVENT, () => handler());

/** The app menu's Settings… item (Cmd+,) emits this. */
export const OPEN_SETTINGS_EVENT = "open-settings";

/** Calls `handler` on every Cmd+,; resolves to the function that stops listening. */
export const onOpenSettings = (handler: () => void): Promise<UnlistenFn> =>
  listen(OPEN_SETTINGS_EVENT, () => handler());

/** The backend found the session service gone and started a new one; earlier sessions are lost. */
export const DAEMON_RESTARTED_EVENT = "daemon-restarted";

/** Calls `handler` on every restart of the session service; resolves to the function that stops listening. */
export const onDaemonRestarted = (handler: () => void): Promise<UnlistenFn> =>
  listen(DAEMON_RESTARTED_EVENT, () => handler());

/** Whether there is a network, each time that changes. Only macOS sends it: the events of its window do not come. */
export const NETWORK_EVENT = "network";

/** Calls `handler` each time the network goes or comes back; resolves to the function that stops listening. */
export const onNetwork = (handler: (up: boolean) => void): Promise<UnlistenFn> =>
  listen<boolean>(NETWORK_EVENT, (event) => handler(event.payload));
/** Whether there is no network now, for a window that opened after it was told. Never on Linux, where it is not known. */
export const networkGone = () => call<boolean>("network_gone");

/** Running sessions with an agent (`claude`, `codex`) in front, and what each weighs. */
export const agentSummary = () => call<AgentInfo[]>("agent_summary");
/** Stops the agent in front of `id` and its processes; the lane's shell keeps running. */
export const agentStop = (id: string) => call<void>("agent_stop", { id });
/** The newer version there is, or null. `force` is the person asking: it asks with the check off too, and rejects with why. */
export const updateCheck = (force: boolean) => call<Offer | null>("update_check", { force });
/** What will sign the next version of the installed app; changes nothing. */
export const updateIdentity = () => call<UpdateIdentity>("update_identity");
export const preferencesLoad = () => call<Preferences>("preferences_load");
export const preferencesSave = (preferences: Preferences) => call<void>("preferences_save", { preferences });

/** What Kyra remembers about worktrees; an empty memory when there is none or it is damaged. */
export const worktreeMemoryLoad = () => call<WorktreeMemory>("worktree_memory_load");
export const worktreeMemorySave = (memory: WorktreeMemory) => call<void>("worktree_memory_save", { memory });

/** The repo around each folder, in the same order; null where there is none. */
export const reviewRepos = (folders: string[]) => call<(Repo | null)[]>("review_repos", { folders });
/** The repos beside the one `roots` are checkouts of. */
export const reviewNeighbours = (roots: string[]) => call<Neighbour[]>("review_neighbours", { roots });
/** The SOL of the document at `path`, or else of the checkouts `roots`, and where its code is. */
export const reviewSol = (roots: string[], path: string | null) => call<Sol>("review_sol", { roots, path });
/** What there is to review in each of `roots`, in the same order; null where it could not be read. */
export const reviewWork = (roots: string[]) => call<(Work | null)[]>("review_work", { roots });
/** What is left to review in `root`, the top folder of a checkout; `whole`: every change of its branch, marked as reviewed or not. */
export const reviewChanges = (root: string, whole: boolean) => call<Changes>("review_changes", { root, whole });
/** How much of the branch of `root` is in the main branch, or null when there is nothing to say. */
export const reviewInMain = (root: string) => call<InMain | null>("review_in_main", { root });
/**
 * Marks as reviewed what `reviewChanges` gave and the screen showed: `head` and the uncommitted `files` as shown. Only
 * what was shown is marked; what changed or came after stays to be read. Rejects a `head` that is not `HEAD` or one of
 * its ancestors.
 */
export const reviewMark = (root: string, head: string | null, files: ShownFile[]) =>
  call<void>("review_mark", { root, head, files });
/** One file of `reviewChanges`, with the `base.commit`, `path` and `oldPath` it gave. */
export const reviewFile = (root: string, base: string, path: string, oldPath: string | null) =>
  call<FileView>("review_file", { root, base, path, oldPath });
/** The documents of a checkout, the likeliest first. Uses the list `reviewChanges` just made for `root`. */
export const reviewDocs = (root: string) => call<DocEntry[]>("review_docs", { root });
/** The text of one document of `reviewDocs`, with the `path` and `source` it gave. */
export const reviewDoc = (root: string, path: string, source: DocSource) => call<DocView>("review_doc", { root, path, source });
/**
 * An image a document refers to, as a data URL. `href` is as the document wrote it; it is read from the folder of
 * `docPath` in the checkout `source` names, and null means there is nothing to show (missing, too big, not an image,
 * or outside that checkout).
 */
export const reviewImage = (root: string, source: DocSource, docPath: string, href: string) =>
  call<string | null>("review_image", { root, source, docPath, href });
/** The documents `written` names for someone in `folder`, in the same order; null where there is none. Opens no file. */
export const docFind = (folder: string, written: string[]) => call<(string | null)[]>("review_find_docs", { folder, written });
/** The document at `path`; null when it is still as `seen`, the stamp of an earlier answer. */
export const docRead = (path: string, seen: string | null) => call<LooseDoc | null>("review_read_doc", { path, seen });
/** An image the document at `path` refers to, as `reviewImage` gives it. */
export const docImage = (path: string, href: string) => call<string | null>("review_loose_image", { path, href });
/** What the end-to-end tests of the SOL of `root` left on disk. Empty when its branch and worktree name no SOL. */
export const reviewEvidence = (root: string) => call<Evidence>("review_evidence", { root });
/** A capture of the last `reviewEvidence` of `root`, as a data URL; null when there is nothing to show. */
export const reviewEvidenceImage = (root: string, path: string) =>
  call<string | null>("review_evidence_image", { root, path });
/** Opens a video of the last `reviewEvidence` of `root` in the user's player. */
export const reviewEvidencePlay = (root: string, path: string) => call<void>("review_evidence_play", { root, path });
/** Opens an `http` or `https` address in the browser; the backend refuses any other. */
export const openUrl = (url: string) => call<void>("open_url", { url });

let lastWatchCall: Promise<unknown> = Promise.resolve();
let silenceWatch = () => {};

/** One at a time: the backend runs commands in parallel, and an earlier one could take effect last. */
function afterLastWatchCall(command: string, args?: Record<string, unknown>): Promise<void> {
  const result = lastWatchCall.then(() => call<void>(command, args));
  lastWatchCall = result.catch(() => {});
  return result;
}

/**
 * Calls `onChange` whenever the review of `root` may have changed, until the next `reviewWatch` or `reviewUnwatch`,
 * also when that one fails. Resolves once it watches: read after that, and no change is missed.
 */
export function reviewWatch(root: string, onChange: () => void): Promise<void> {
  silenceWatch();
  const channel = new Channel<null>();
  channel.onmessage = onChange;
  // A message may still be on its way when the backend has already stopped.
  silenceWatch = () => (channel.onmessage = () => {});
  return afterLastWatchCall("review_watch", { root, channel });
}

export function reviewUnwatch(): Promise<void> {
  silenceWatch();
  return afterLastWatchCall("review_unwatch");
}

/** Exits the app; the sessions keep running in the daemon. */
export const appQuit = () => call<void>("app_quit");

/** While listened to, the window is not closed by its button or Alt+F4: `handler` is told instead. */
export const onCloseRequested = (handler: () => void): Promise<UnlistenFn> =>
  getCurrentWindow().onCloseRequested((event) => {
    event.preventDefault();
    handler();
  });

/** The app menu's Quit item (Cmd+Q) emits this instead of quitting. */
export const QUIT_REQUESTED_EVENT = "quit-requested";

/** Calls `handler` on every Cmd+Q; resolves to the function that stops listening. */
export const onQuitRequested = (handler: () => void): Promise<UnlistenFn> =>
  listen(QUIT_REQUESTED_EVENT, () => handler());

/** The window's glass: Liquid Glass on macOS 26 and later, the older blur before it; nothing on Linux. */
export const glassWindow = {
  glass: () =>
    getCurrentWindow().setEffects({ effects: [Effect.LiquidGlassRegular, Effect.UnderWindowBackground], state: EffectState.Active }),
  clear: () => getCurrentWindow().clearEffects(),
};

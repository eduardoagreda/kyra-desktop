// One terminal view's link to its session: attach, replay, reattach and the input path. No xterm,
// Svelte or Tauri here; the view injects them, so the wiring is testable.

import type { AttachEvent } from "../../platform/protocol";
import { t } from "../../i18n/language.svelte";
import { createInputGate, createInputQueue, isInterrupt } from "./input";
import { createReattacher } from "./reattach";
import { createAttachStream, exitLine, toTerminalWrite, type StreamAction } from "./stream";

export type TerminalSessionDeps = {
  terminal: {
    /** xterm's `write`: `parsed` runs once everything written before it has been parsed. */
    write: (data: Uint8Array | string, parsed?: () => void) => void;
    size: () => { cols: number; rows: number };
  };
  backend: {
    attach: (onEvent: (event: AttachEvent) => void) => Promise<void>;
    detach: () => Promise<void>;
    /** Reaches the session whether or not its stream is attached: Ctrl+C is sent between two streams too. */
    input: (bytes: Uint8Array) => Promise<void>;
    resize: (cols: number, rows: number) => Promise<void>;
    exists: () => Promise<boolean>;
  };
  view: {
    problem: (text: string | null) => void;
    finished: (text: string) => void;
    /** True while input is held back (a replay is being parsed, or the stream is reconnecting). */
    restoring: (on: boolean) => void;
    exited: (code: number | null) => void;
  };
  setTimer: (fn: () => void, ms: number) => unknown;
  clearTimer: (handle: unknown) => void;
  /** The lane was already exited when this view opened: the terminal is read-only from the start. */
  alreadyExited: boolean;
};

const describe = (error: unknown) => (error instanceof Error ? error.message : String(error));

export function createTerminalSession(deps: TerminalSessionDeps) {
  const { terminal, backend, view } = deps;
  let disposed = false;
  let held = false;
  // Counts attach calls: events of a superseded stream are dropped instead of written twice.
  let generations = 0;

  const report = (key: "terminal.error.input" | "terminal.error.resize" | "terminal.error.list") => (error: unknown) =>
    view.problem(t(key, { error: describe(error) }));
  // A key typed while the process was dying fails once it is gone; a read-only terminal shows no error for it.
  const reportInput = (error: unknown) => {
    if (!gate.sealed()) report("terminal.error.input")(error);
  };
  const gate = createInputGate(createInputQueue(backend.input, reportInput), isInterrupt);
  if (deps.alreadyExited) gate.seal();
  let exitShown = false;

  function hold() {
    gate.close();
    if (!held) view.restoring((held = true));
  }

  function release(generation: number) {
    if (disposed || generation !== generations) return;
    gate.open();
    if (held) view.restoring((held = false));
  }

  // An exited session is read-only: its PTY is gone, so a resize has nothing to reach.
  function resize(cols: number, rows: number) {
    if (gate.sealed()) return;
    backend.resize(cols, rows).catch(report("terminal.error.resize"));
  }

  function apply(actions: StreamAction[], generation: number) {
    for (const action of actions) {
      if (disposed || generation !== generations) return;
      switch (action.kind) {
        case "reset":
        case "write":
          terminal.write(toTerminalWrite(action)!);
          break;
        case "attached": {
          // xterm parses writes later; this callback runs once the whole replay has been parsed.
          terminal.write("", () => release(generation));
          reattacher.attached();
          view.problem(null);
          const { cols, rows } = terminal.size();
          resize(cols, rows);
          break;
        }
        case "exited":
          gate.seal();
          view.problem(null);
          if (exitShown) break;
          exitShown = true;
          terminal.write(exitLine(action.code));
          view.exited(action.code);
          break;
        case "error":
          view.problem(action.message);
          break;
        case "ended":
          hold();
          void reattacher.schedule(action.reason);
          break;
      }
    }
  }

  function attach(resetOnFirst: boolean) {
    if (disposed) return;
    const generation = ++generations;
    hold();
    const stream = createAttachStream({ resetOnFirst });
    backend
      .attach((event) => apply(stream.handle(event), generation))
      .then(() => {
        // An attach that landed after dispose would otherwise outlive the view.
        if (disposed) backend.detach().catch((error) => console.error("session_detach failed", error));
      })
      .catch((error) => {
        if (!disposed && generation === generations) void reattacher.schedule(String(error));
      });
  }

  const reattacher = createReattacher({
    sessionExists: backend.exists,
    attach: () => attach(true),
    setTimer: deps.setTimer,
    clearTimer: deps.clearTimer,
    notify: (note) => {
      if (note.kind === "gone") view.finished(t("terminal.gone"));
      else if (note.kind === "gave-up") view.finished(t("terminal.gaveUp", { reason: note.reason }));
      else if (note.kind === "list-failed") report("terminal.error.list")(note.error);
      else view.problem(t("terminal.reconnecting", { reason: note.reason }));
    },
  });

  return {
    start: () => attach(false),
    /** xterm's `onData`/`onBinary`, already encoded. */
    type: (bytes: Uint8Array) => gate.forward(bytes),
    resize,
    dispose: () => {
      disposed = true;
      reattacher.dispose();
      // The session keeps running; only this view's stream is closed.
      backend.detach().catch((error) => console.error("session_detach failed", error));
    },
  };
}

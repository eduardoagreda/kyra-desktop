// How an update goes: its four steps, how far the download is, why it failed, and whether its dialog is on screen.

import { t } from "../../i18n/language.svelte";
import type { UpdateProgressEvent, UpdateStep } from "../../platform/tauri";
import type { ToastOptions } from "../toasts/toasts";
import { updateFailure, type Failure } from "./errors";

export const UPDATE_STEPS: readonly UpdateStep[] = ["download", "check", "sign", "install"];

export type StepState = "done" | "running" | "pending" | "failed";

export type Progress = {
  version: string;
  /** How many steps are done, in their order. */
  completed: number;
  /** Null between the download and the install, and once it ended. */
  running: UpdateStep | null;
  /** The agents saved what they learned, or the person went on without them. */
  saved: boolean;
  /** Bytes of the download; a `total` of 0 is one not known. */
  done: number;
  total: number;
  failure: Failure | null;
  hidden: boolean;
};

export const startProgress = (version: string): Progress => ({
  version,
  completed: 0,
  running: "download",
  saved: false,
  done: 0,
  total: 0,
  failure: null,
  hidden: false,
});

export const finished = (p: Progress): boolean => p.completed === UPDATE_STEPS.length;

const over = (p: Progress) => p.failure !== null || finished(p);

/** An `update-progress` event. One of a step already passed came late. */
export function reported(p: Progress, event: UpdateProgressEvent): Progress {
  const at = UPDATE_STEPS.indexOf(event.step);
  if (over(p) || at < p.completed) return p;
  const bytes = event.step === "download" ? { done: event.done, total: event.total } : {};
  return { ...p, ...bytes, completed: at, running: event.step };
}

/** `update_download` resolved: the package is here and checked. */
export const downloaded = (p: Progress): Progress => (over(p) ? p : { ...p, completed: Math.max(p.completed, UPDATE_STEPS.indexOf("sign")), running: null });

/** The steps with the agents are through. */
export const saved = (p: Progress): Progress => (over(p) ? p : { ...p, saved: true });

/** `update_prepare` resolved: the new version is ready. */
export const installed = (p: Progress): Progress => (over(p) ? p : { ...p, completed: UPDATE_STEPS.length, running: null });

/** A failure is always told: a hidden dialog comes back. The first one stays, and what finished cannot fail. */
export const failed = (p: Progress, failure: Failure): Progress => (over(p) ? p : { ...p, running: null, failure, hidden: false });

export const steps = (p: Progress): { step: UpdateStep; state: StepState }[] =>
  UPDATE_STEPS.map((step, i) => {
    if (i < p.completed) return { step, state: "done" };
    if (p.failure && i === p.completed) return { step, state: "failed" };
    return { step, state: p.running === step ? "running" : "pending" };
  });

export type Row = "download" | "save" | "sign" | "install";

/** What is drawn: the check is part of the download, and the agents saving stands between the download and the signing. */
export function rows(p: Progress): { row: Row; state: StepState }[] {
  const [download, check, sign, install] = steps(p).map((s) => s.state);
  const here = check === "done";
  const through = p.saved || sign === "running" || sign === "done";
  const save: StepState = through ? "done" : !here ? "pending" : p.failure ? "failed" : "running";
  return [
    { row: "download", state: here ? "done" : download === "failed" || check === "failed" ? "failed" : "running" },
    { row: "save", state: save },
    { row: "sign", state: save === "failed" ? "pending" : sign },
    { row: "install", state: install },
  ];
}

export type ProgressDeps = {
  show: (progress: Progress | null) => void;
  toast: (message: string, options: ToastOptions) => number;
  dismiss: (id: number) => void;
  /** The person asked to see it, from the toast or with "Update". */
  shown?: () => void;
};

/** The one update under way. While its dialog is hidden, a toast that stays brings it back. */
export function createProgress(deps: ProgressDeps) {
  let progress: Progress | null = null;
  let toast: number | null = null;

  function dropToast() {
    if (toast !== null) deps.dismiss(toast);
    toast = null;
  }

  function set(next: Progress | null) {
    progress = next;
    if (next === null || !next.hidden || finished(next)) dropToast();
    deps.show(next);
  }

  const change = (to: (p: Progress) => Progress) => {
    if (progress !== null) set(to(progress));
  };

  function show() {
    if (progress === null) return;
    change((p) => ({ ...p, hidden: false }));
    deps.shown?.();
  }

  /** The agents' card is on screen, and says how it goes: no toast is needed to come back. */
  function reveal() {
    if (progress?.hidden) set({ ...progress, hidden: false });
  }

  return {
    current: () => progress,
    start(version: string) {
      set(startProgress(version));
    },
    /** The package is here already: the agents are what is left. */
    resume(version: string) {
      set(downloaded(startProgress(version)));
    },
    report: (event: UpdateProgressEvent) => change((p) => reported(p, event)),
    downloaded: () => change(downloaded),
    saved: () => change(saved),
    installed: () => change(installed),
    /** What `update_download`, `update_prepare` or `update_install` rejected with. */
    fail: (cause: unknown) => change((p) => failed(p, updateFailure(cause))),
    hide() {
      if (progress === null || progress.hidden || over(progress)) return;
      set({ ...progress, hidden: true });
      const action = { label: t("update.progress.show"), run: show };
      toast = deps.toast(t("update.progress.toast", { version: progress.version }), { sticky: true, action });
    },
    show,
    reveal,
    close: () => set(null),
  };
}

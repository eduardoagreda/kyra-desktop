import { afterEach, expect, test, vi } from "vitest";
import { setLanguage } from "../../i18n/language.svelte";
import { CommandRefused } from "../../platform/errors";
import type { ToastOptions } from "../toasts/toasts";
import { createProgress, downloaded, failed, finished, installed, reported, rows, saved, startProgress, steps, type Progress } from "./progress";

const states = (p: Progress) => steps(p).map((s) => `${s.step}:${s.state}`);
const failure = { message: "update.failed.sign", code: "sign", detail: "why" } as const;

afterEach(() => setLanguage("en"));

test("it starts at the download, with the four steps in order", () => {
  const p = startProgress("0.3.1");
  expect(states(p)).toEqual(["download:running", "check:pending", "sign:pending", "install:pending"]);
  expect(p).toMatchObject({ version: "0.3.1", done: 0, total: 0, failure: null, hidden: false });
  expect(finished(p)).toBe(false);
});

test("an event says which step runs, and the download says how far it is", () => {
  let p = reported(startProgress("0.3.1"), { step: "download", done: 5, total: 20 });
  expect(p).toMatchObject({ done: 5, total: 20 });
  p = reported(p, { step: "check", done: 0, total: 0 });
  expect(states(p)).toEqual(["download:done", "check:running", "sign:pending", "install:pending"]);
  expect(p).toMatchObject({ done: 5, total: 20 });
});

test("an event of a step already passed changes nothing", () => {
  const p = reported(startProgress("0.3.1"), { step: "sign", done: 0, total: 0 });
  expect(reported(p, { step: "download", done: 1, total: 2 })).toEqual(p);
});

test("once downloaded and checked, nothing runs until the install reports", () => {
  let p = downloaded(startProgress("0.3.1"));
  expect(states(p)).toEqual(["download:done", "check:done", "sign:pending", "install:pending"]);
  p = reported(p, { step: "install", done: 0, total: 0 });
  expect(states(p)).toEqual(["download:done", "check:done", "sign:done", "install:running"]);
});

const drawn = (p: Progress) => rows(p).map((r) => `${r.row}:${r.state}`);

test("what is drawn has the saving between the download, its check included, and the signing", () => {
  let p = startProgress("0.3.1");
  expect(drawn(p)).toEqual(["download:running", "save:pending", "sign:pending", "install:pending"]);
  p = reported(p, { step: "check", done: 0, total: 0 });
  expect(drawn(p)).toEqual(["download:running", "save:pending", "sign:pending", "install:pending"]);
  p = downloaded(p);
  expect(drawn(p)).toEqual(["download:done", "save:running", "sign:pending", "install:pending"]);
  p = saved(p);
  expect(drawn(p)).toEqual(["download:done", "save:done", "sign:pending", "install:pending"]);
  p = reported(p, { step: "sign", done: 0, total: 0 });
  expect(drawn(p)).toEqual(["download:done", "save:done", "sign:running", "install:pending"]);
  p = reported(p, { step: "install", done: 0, total: 0 });
  expect(drawn(p)).toEqual(["download:done", "save:done", "sign:done", "install:running"]);
  expect(drawn(installed(p))).toEqual(["download:done", "save:done", "sign:done", "install:done"]);
});

test("a failure is drawn at what was going on", () => {
  const at = (p: Progress) => drawn(failed(p, failure)).filter((row) => row.endsWith(":failed"));
  const start = startProgress("0.3.1");
  expect(at(start)).toEqual(["download:failed"]);
  expect(at(reported(start, { step: "check", done: 0, total: 0 }))).toEqual(["download:failed"]);
  expect(at(downloaded(start))).toEqual(["save:failed"]);
  expect(at(saved(downloaded(start)))).toEqual(["sign:failed"]);
  expect(at(reported(saved(downloaded(start)), { step: "install", done: 0, total: 0 }))).toEqual(["install:failed"]);
});

test("installed, every step is done and it is finished", () => {
  const p = installed(startProgress("0.3.1"));
  expect(states(p)).toEqual(["download:done", "check:done", "sign:done", "install:done"]);
  expect(finished(p)).toBe(true);
  expect(reported(p, { step: "install", done: 0, total: 0 })).toEqual(p);
});

test("a failure marks the step it ended in, shows itself again and takes no more events", () => {
  const running = reported(startProgress("0.3.1"), { step: "check", done: 0, total: 0 });
  const p = failed({ ...running, hidden: true }, failure);
  expect(states(p)).toEqual(["download:done", "check:failed", "sign:pending", "install:pending"]);
  expect(p).toMatchObject({ failure, hidden: false });
  expect(finished(p)).toBe(false);
  for (const after of [reported(p, { step: "sign", done: 0, total: 0 }), downloaded(p), installed(p)]) expect(after).toEqual(p);
});

test("a failure between the download and the install marks the step that was next", () => {
  expect(states(failed(downloaded(startProgress("0.3.1")), failure))[2]).toBe("sign:failed");
});

function controller() {
  const shown: (Progress | null)[] = [];
  const toasts: { message: string; options: ToastOptions }[] = [];
  const dismiss = vi.fn();
  const progress = createProgress({ show: (p) => shown.push(p), toast: (message, options) => toasts.push({ message, options }), dismiss });
  return { progress, toasts, dismiss, last: () => shown.at(-1) };
}

for (const [lang, message, label] of [
  ["en", "Updating to Kyra 0.3.1…", "Show"],
  ["es", "Actualizando a Kyra 0.3.1…", "Mostrar"],
] as const) {
  test(`hiding leaves a toast that stays and brings the dialog back (${lang})`, () => {
    setLanguage(lang);
    const { progress, toasts, dismiss, last } = controller();
    progress.start("0.3.1");
    progress.hide();
    progress.hide();
    expect(last()).toMatchObject({ hidden: true });
    expect(toasts).toHaveLength(1);
    expect(toasts[0]).toMatchObject({ message, options: { sticky: true, action: { label } } });
    progress.report({ step: "check", done: 0, total: 0 });
    expect(last()).toMatchObject({ hidden: true, running: "check" });
    toasts[0].options.action!.run();
    expect(last()).toMatchObject({ hidden: false, running: "check" });
    expect(dismiss).toHaveBeenCalledExactlyOnceWith(1);
  });
}

test("a failure while hidden takes the toast away and shows the dialog with why", () => {
  const { progress, dismiss, last } = controller();
  progress.start("0.3.1");
  progress.hide();
  progress.fail(new CommandRefused("update_download", "network", "offline"));
  expect(dismiss).toHaveBeenCalledExactlyOnceWith(1);
  expect(last()).toMatchObject({ hidden: false, failure: { message: "update.failed.network", detail: "offline" } });
});

test("the end of the download is shown, and so is the end of the install, with no toast left", () => {
  const { progress, toasts, dismiss, last } = controller();
  progress.start("0.3.1");
  progress.downloaded();
  expect(last()).toMatchObject({ completed: 2, running: null });
  progress.hide();
  progress.installed();
  expect(last()).toMatchObject({ completed: 4 });
  expect(dismiss).toHaveBeenCalledExactlyOnceWith(1);
  expect(toasts).toHaveLength(1);
});

test("closing forgets it, and what comes later is not of any update", () => {
  const { progress, dismiss, last } = controller();
  progress.start("0.3.1");
  progress.hide();
  progress.close();
  expect(last()).toBeNull();
  expect(progress.current()).toBeNull();
  expect(dismiss).toHaveBeenCalledExactlyOnceWith(1);
  progress.report({ step: "sign", done: 0, total: 0 });
  progress.show();
  expect(progress.current()).toBeNull();
});

test("starting again takes away what the last one left", () => {
  const { progress, dismiss, last } = controller();
  progress.start("0.3.1");
  progress.hide();
  progress.start("0.3.2");
  expect(dismiss).toHaveBeenCalledExactlyOnceWith(1);
  expect(last()).toMatchObject({ version: "0.3.2", hidden: false, completed: 0 });
});

test("what ended is not failed again: the first cause stays, and a finished one has none", () => {
  const first = failed(startProgress("0.3.1"), failure);
  expect(failed(first, { message: "update.failed.other", code: "other", detail: null })).toEqual(first);
  const done = installed(startProgress("0.3.1"));
  expect(failed(done, failure)).toEqual(done);
});

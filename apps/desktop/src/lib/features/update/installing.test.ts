import { expect, test, vi } from "vitest";
import { CommandRefused } from "../../platform/errors";
import type { ToastOptions } from "../toasts/toasts";
import { createInstalling, progressOnScreen } from "./installing";
import type { Preparation } from "./preparing";
import { startProgress, type Progress } from "./progress";

const at = (step: Preparation["step"]["at"]) => ({ step: { at: step }, agents: [], needs: [], shown: true }) as unknown as Preparation;
const refusal = (command: string, code: string) => new CommandRefused(command, code, "why");

/** A promise the test ends when it says so. */
function held() {
  let resolve!: () => void;
  let reject!: (cause: unknown) => void;
  const promise = new Promise<void>((yes, no) => {
    resolve = yes;
    reject = no;
  });
  return { promise, resolve, reject };
}

const settled = () => new Promise<void>((resolve) => setTimeout(resolve));

function controller(over: Partial<Parameters<typeof createInstalling>[0]["preparing"]> = {}) {
  const calls: string[] = [];
  const downloads: ReturnType<typeof held>[] = [];
  const installs: ReturnType<typeof held>[] = [];
  const shown: (Progress | null)[] = [];
  const toasts: ToastOptions[] = [];
  const dismissed: number[] = [];
  const installing = createInstalling({
    download: (version) => {
      calls.push(`download ${version}`);
      downloads.push(held());
      return downloads.at(-1)!.promise;
    },
    install: (version) => {
      calls.push(`install ${version}`);
      installs.push(held());
      return installs.at(-1)!.promise;
    },
    preparing: {
      start: async () => void calls.push("prepare"),
      close: () => void calls.push("close preparation"),
      ...over,
    },
    show: (progress) => shown.push(progress),
    toast: (_message, options) => toasts.push(options),
    dismiss: (id) => void dismissed.push(id),
  });
  return { installing, calls, downloads, installs, toasts, dismissed, last: () => shown.at(-1)! };
}

/** Downloaded, with the look at the agents under way. */
async function preparing() {
  const c = controller();
  void c.installing.update("0.3.1");
  c.downloads[0].resolve();
  await settled();
  return c;
}

test("Update downloads first, and only then looks at the agents", async () => {
  const c = controller();
  void c.installing.update("0.3.1");
  expect(c.calls).toEqual(["download 0.3.1"]);
  expect(c.last()).toMatchObject({ version: "0.3.1", running: "download" });
  c.installing.report({ step: "download", done: 3, total: 9 });
  expect(c.last()).toMatchObject({ done: 3, total: 9 });
  c.downloads[0].resolve();
  await settled();
  expect(c.calls).toEqual(["download 0.3.1", "prepare"]);
  expect(c.last()).toMatchObject({ completed: 2, failure: null });
});

test("a download that fails is told, looks at no agent, and Update tries again", async () => {
  const c = controller();
  void c.installing.update("0.3.1");
  c.installing.hide();
  c.downloads[0].reject(refusal("update_download", "network"));
  await settled();
  expect(c.last()).toMatchObject({ hidden: false, failure: { message: "update.failed.network" } });
  expect(c.calls).toEqual(["download 0.3.1"]);
  void c.installing.update("0.3.1");
  expect(c.calls).toEqual(["download 0.3.1", "download 0.3.1"]);
  expect(c.last()).toMatchObject({ failure: null, running: "download" });
});

test("Update while it downloads shows it and starts no other", () => {
  const c = controller();
  void c.installing.update("0.3.1");
  c.installing.hide();
  void c.installing.update("0.3.1");
  expect(c.calls).toEqual(["download 0.3.1"]);
  expect(c.last()).toMatchObject({ hidden: false });
});

test("Update, or Show on the toast, while the agents are looked at brings that back", async () => {
  const c = controller();
  void c.installing.update("0.3.1");
  c.installing.hide();
  c.downloads[0].resolve();
  await settled();
  c.toasts[0].action!.run();
  expect(c.calls).toEqual(["download 0.3.1", "prepare", "prepare"]);
  void c.installing.update("0.3.1");
  expect(c.calls).toEqual(["download 0.3.1", "prepare", "prepare", "prepare"]);
});

test("ready closes the preparation and installs, once", async () => {
  const c = await preparing();
  c.installing.prepared(at("choose"));
  c.installing.prepared(null);
  await settled();
  expect(c.calls).toEqual(["download 0.3.1", "prepare"]);
  c.installing.prepared(at("ready"));
  c.installing.prepared(at("ready"));
  await settled();
  expect(c.calls).toEqual(["download 0.3.1", "prepare", "close preparation", "install 0.3.1"]);
  // Under way: Update shows it and starts nothing.
  void c.installing.update("0.3.1");
  expect(c.calls).toHaveLength(4);
  c.installing.report({ step: "install", done: 0, total: 0 });
  expect(c.last()).toMatchObject({ running: "install" });
  c.installs[0].resolve();
  await settled();
  expect(c.last()).toMatchObject({ completed: 4 });
});

test("a progress that was hidden comes back once the agents saved, as the install starts", async () => {
  const c = controller();
  void c.installing.update("0.3.1");
  c.installing.hide();
  c.downloads[0].resolve();
  await settled();
  expect(c.last()).toMatchObject({ hidden: true });
  c.installing.prepared({ ...at("saving"), shown: false });
  expect(c.last()).toMatchObject({ hidden: true });
  c.installing.prepared(at("ready"));
  await settled();
  expect(c.last()).toMatchObject({ hidden: false });
  // Coming back is not a new look at the agents.
  expect(c.calls).toEqual(["download 0.3.1", "prepare", "close preparation", "install 0.3.1"]);
  // It can be hidden again while it installs.
  c.installing.hide();
  expect(c.last()).toMatchObject({ hidden: true });
});

test("the agents coming on screen take the toast of a hidden progress away, and hiding them leaves one", async () => {
  const c = controller();
  void c.installing.update("0.3.1");
  c.installing.hide();
  c.downloads[0].resolve();
  await settled();
  expect(c.dismissed).toEqual([]);
  c.installing.prepared(at("saving"));
  expect(c.last()).toMatchObject({ hidden: false });
  expect(c.dismissed).toEqual([1]);
  c.installing.prepared({ ...at("saving"), shown: false });
  c.installing.hide();
  expect(c.toasts).toHaveLength(2);
  // Its "Show" looks at the agents, whose card is what comes back.
  c.toasts[1].action!.run();
  expect(c.calls).toEqual(["download 0.3.1", "prepare", "prepare"]);
});

test("an install that fails brings the dialog back with why, and Update starts over", async () => {
  const c = await preparing();
  c.installing.prepared(at("ready"));
  await settled();
  c.installing.hide();
  c.installs[0].reject(refusal("update_install", "sign"));
  await settled();
  expect(c.last()).toMatchObject({ hidden: false, failure: { message: "update.failed.sign" } });
  c.installing.close();
  expect(c.last()).toBeNull();
  void c.installing.update("0.3.1");
  expect(c.calls.at(-1)).toBe("download 0.3.1");
});

test("the dialog of the progress is never on screen with the one of the agents", () => {
  const running = startProgress("0.3.1");
  expect(progressOnScreen(running, null)).toBe(true);
  expect(progressOnScreen(null, null)).toBe(false);
  expect(progressOnScreen({ ...running, hidden: true }, null)).toBe(false);
  for (const step of ["choose", "saving", "waiting", "ready"] as const) expect(progressOnScreen(running, at(step))).toBe(false);
  // A failure is told whatever else was going on.
  expect(progressOnScreen({ ...running, failure: { message: "update.failed.sign", code: "sign", detail: null } }, at("waiting"))).toBe(true);
});

test("a look at the agents that fails is told, and Update starts over", async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  const start = vi.fn().mockRejectedValue(new Error("no service"));
  const c = controller({ start });
  void c.installing.update("0.3.1");
  c.downloads[0].resolve();
  await settled();
  expect(c.last()).toMatchObject({ hidden: false, failure: { message: "update.failed.other", detail: "no service" } });
  void c.installing.update("0.3.1");
  expect(c.calls).toEqual(["download 0.3.1", "download 0.3.1"]);
});

test("a look that fails as the dialog is brought back is told too", async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  const start = vi.fn().mockResolvedValueOnce(undefined).mockRejectedValue(new Error("no service"));
  const c = controller({ start });
  void c.installing.update("0.3.1");
  c.downloads[0].resolve();
  await settled();
  void c.installing.update("0.3.1");
  await settled();
  expect(c.last()).toMatchObject({ failure: { message: "update.failed.other" } });
});

test("a preparation that cannot be closed is told, and Update starts over", async () => {
  const close = vi.fn(() => {
    throw new Error("stuck");
  });
  const c = controller({ close });
  void c.installing.update("0.3.1");
  c.downloads[0].resolve();
  await settled();
  c.installing.prepared(at("ready"));
  await settled();
  expect(c.last()).toMatchObject({ failure: { detail: "stuck" } });
  void c.installing.update("0.3.1");
  expect(c.calls.at(-1)).toBe("download 0.3.1");
});

test("nothing is installed for steps that say ready while no update is at them", async () => {
  const c = controller();
  c.installing.prepared(at("ready"));
  void c.installing.update("0.3.1");
  c.installing.prepared(at("ready"));
  await settled();
  expect(c.calls).toEqual(["download 0.3.1"]);
});

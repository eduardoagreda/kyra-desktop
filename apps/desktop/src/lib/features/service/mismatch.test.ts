import { afterEach, describe, expect, it, vi } from "vitest";
import { setLanguage } from "../../i18n/language.svelte";
import type { ToastOptions } from "../toasts/toasts";
import { createServiceMismatch, serviceNotice } from "./mismatch";

afterEach(() => {
  setLanguage("en");
  vi.useRealTimers();
  vi.restoreAllMocks();
});

/** A version read that fails until `service.up`. */
function flaky() {
  vi.useFakeTimers();
  vi.spyOn(console, "error").mockImplementation(() => {});
  const service = { up: false };
  const made = setup({
    version: async () => {
      if (!service.up) throw new Error("not yet");
      return { running: 0, expected: 1 };
    },
  });
  return { ...made, read: service };
}

describe("serviceNotice", () => {
  it("says nothing for the same version and differs for any other", () => {
    expect(serviceNotice({ running: 2, expected: 2 })).toBe("none");
    expect(serviceNotice({ running: 1, expected: 2 })).toBe("differs");
    expect(serviceNotice({ running: 3, expected: 2 })).toBe("differs");
    expect(serviceNotice({ running: 0, expected: 2 })).toBe("differs");
  });
});

function setup(overrides: { running?: number; version?: () => Promise<{ running: number; expected: number }>; restart?: () => Promise<void> } = {}) {
  const pushed: { message: string; options?: ToastOptions }[] = [];
  const dismissed: number[] = [];
  const asking: boolean[] = [];
  const busy: [number, boolean][] = [];
  const dialog = { open: false };
  const service = { running: overrides.running ?? 0 };
  const version = vi.fn(overrides.version ?? (async () => ({ running: service.running, expected: 1 })));
  // A restart that works leaves this build's service running.
  const restart = vi.fn(overrides.restart ?? (async () => void (service.running = 1)));
  const mismatch = createServiceMismatch({
    version,
    restart,
    toast: (message, options) => pushed.push({ message, options }),
    dismiss: (id) => dismissed.push(id),
    asking: (open) => asking.push(open),
    busy: (id, on) => busy.push([id, on]),
    blocked: () => dialog.open,
  });
  const press = () => pushed[0].options!.action!.run();
  return { mismatch, pushed, dismissed, asking, busy, dialog, service, version, restart, press };
}

describe("the session service mismatch notice", () => {
  it("is pushed once per app start, sticky, with the restart action", async () => {
    const { mismatch, pushed, version, restart } = setup();
    await Promise.all([mismatch.check(), mismatch.check()]);
    await mismatch.check();
    expect(version).toHaveBeenCalledTimes(1);
    expect(pushed).toHaveLength(1);
    expect(pushed[0].message).toBe("Kyra's session service is from another version. Terminals keep working.");
    expect(pushed[0].options?.sticky).toBe(true);
    expect(pushed[0].options?.action?.label).toBe("Restart it (closes the terminals)");
    expect(restart).not.toHaveBeenCalled();
  });

  it("speaks Spanish when the interface does", async () => {
    setLanguage("es");
    const { mismatch, pushed } = setup();
    await mismatch.check();
    expect(pushed[0].message).toBe("El servicio de sesiones de Kyra es de otra versión. Las terminales siguen funcionando.");
    expect(pushed[0].options?.action?.label).toBe("Reiniciarlo (cierra las terminales)");
  });

  it("is not pushed when the versions are equal", async () => {
    const { mismatch, pushed } = setup({ running: 1 });
    await mismatch.check();
    expect(pushed).toHaveLength(0);
  });

  it("is not pushed when the version cannot be read", async () => {
    const error = vi.spyOn(console, "error").mockImplementation(() => {});
    vi.useFakeTimers();
    const { mismatch, pushed } = setup({ version: () => Promise.reject(new Error("no service")) });
    const checking = mismatch.check();
    await vi.runAllTimersAsync();
    await expect(checking).resolves.toBeUndefined();
    expect(pushed).toHaveLength(0);
    error.mockRestore();
  });

  it("asks first and restarts only on yes", async () => {
    const { mismatch, asking, dismissed, restart, press } = setup();
    await mismatch.check();
    press();
    expect(asking).toEqual([true]);
    expect(restart).not.toHaveBeenCalled();
    mismatch.cancel();
    expect(asking).toEqual([true, false]);
    await mismatch.confirm();
    expect(restart).not.toHaveBeenCalled();
    expect(dismissed).toEqual([]);
    press();
    await mismatch.confirm();
    expect(restart).toHaveBeenCalledTimes(1);
    expect(asking).toEqual([true, false, true, false]);
    expect(dismissed).toEqual([1]);
  });

  it("ignores the action while a restart runs", async () => {
    let finish!: () => void;
    const { mismatch, asking, restart, press } = setup({ restart: () => new Promise<void>((resolve) => (finish = resolve)) });
    await mismatch.check();
    press();
    const running = mismatch.confirm();
    press();
    await mismatch.confirm();
    expect(asking).toEqual([true, false]);
    expect(restart).toHaveBeenCalledTimes(1);
    finish();
    await running;
  });

  it("says why a restart failed, keeps the notice and lets it be tried again", async () => {
    const { mismatch, pushed, dismissed, restart, press } = setup({ restart: () => Promise.reject(new Error("boom")) });
    await mismatch.check();
    press();
    await mismatch.confirm();
    expect(pushed[1].message).toBe("restarting the session service: boom");
    expect(dismissed).toEqual([]);
    press();
    await mismatch.confirm();
    expect(restart).toHaveBeenCalledTimes(2);
  });

  it("shows the action busy while a restart runs, and free after it", async () => {
    let finish!: () => void;
    const { mismatch, busy, press } = setup({ restart: () => new Promise<void>((resolve) => (finish = resolve)) });
    await mismatch.check();
    press();
    const running = mismatch.confirm();
    expect(busy).toEqual([[1, true]]);
    finish();
    await running;
    expect(busy).toEqual([[1, true], [1, false]]);
  });

  it("keeps the one notice when the versions still differ after a restart", async () => {
    const { mismatch, pushed, dismissed, busy, press } = setup({ restart: async () => {} });
    await mismatch.check();
    press();
    await mismatch.confirm();
    await mismatch.recheck();
    expect(pushed).toHaveLength(1);
    expect(dismissed).toEqual([]);
    expect(busy.at(-1)).toEqual([1, false]);
  });

  it("goes, with its question, when a restarted service is this build's", async () => {
    const { mismatch, asking, dismissed, service, restart, press } = setup();
    await mismatch.check();
    press();
    service.running = 1;
    await mismatch.recheck();
    expect(dismissed).toEqual([1]);
    expect(asking).toEqual([true, false]);
    await mismatch.confirm();
    expect(restart).not.toHaveBeenCalled();
  });

  it("stays when the version cannot be read after a restart", async () => {
    const error = vi.spyOn(console, "error").mockImplementation(() => {});
    let fail = false;
    const { mismatch, dismissed } = setup({
      version: async () => {
        if (fail) throw new Error("no service");
        return { running: 0, expected: 1 };
      },
    });
    await mismatch.check();
    fail = true;
    await mismatch.recheck();
    expect(dismissed).toEqual([]);
    error.mockRestore();
  });

  it("a restart while nothing was said reads nothing and says nothing", async () => {
    const { mismatch, pushed, version } = setup({ running: 1 });
    await mismatch.check();
    await mismatch.recheck();
    expect(version).toHaveBeenCalledTimes(1);
    expect(pushed).toHaveLength(0);
  });

  it("reads again when the service restarts while the first answer is on its way", async () => {
    const answers: ((v: { running: number; expected: number }) => void)[] = [];
    const { mismatch, pushed } = setup({ version: () => new Promise((resolve) => answers.push(resolve)) });
    const checking = mismatch.check();
    await mismatch.recheck();
    answers[0]({ running: 0, expected: 1 });
    await vi.waitFor(() => expect(answers).toHaveLength(2));
    answers[1]({ running: 1, expected: 1 });
    await checking;
    expect(pushed).toHaveLength(0);
  });

  it("reads again after 1 s, 5 s and 30 s when it fails, and says it once", async () => {
    const { mismatch, pushed, version, read } = flaky();
    const checking = mismatch.check();
    await vi.advanceTimersByTimeAsync(999);
    expect(version).toHaveBeenCalledTimes(1);
    await vi.advanceTimersByTimeAsync(1);
    expect(version).toHaveBeenCalledTimes(2);
    read.up = true;
    await vi.advanceTimersByTimeAsync(5000);
    await checking;
    expect(version).toHaveBeenCalledTimes(3);
    expect(pushed).toHaveLength(1);
    await vi.advanceTimersByTimeAsync(60_000);
    await mismatch.check();
    expect(version).toHaveBeenCalledTimes(3);
    expect(pushed).toHaveLength(1);
  });

  it("gives up after the third retry, silently, and reads again when the service restarts", async () => {
    const { mismatch, pushed, version, read } = flaky();
    const checking = mismatch.check();
    await vi.advanceTimersByTimeAsync(120_000);
    await checking;
    expect(version).toHaveBeenCalledTimes(4);
    expect(pushed).toHaveLength(0);
    read.up = true;
    await mismatch.recheck();
    await mismatch.recheck();
    expect(pushed).toHaveLength(1);
  });

  it("a restart during the wait between retries reads at once, and the retry adds nothing", async () => {
    const { mismatch, pushed, version, read } = flaky();
    const checking = mismatch.check();
    await vi.advanceTimersByTimeAsync(0);
    read.up = true;
    await mismatch.recheck();
    expect(pushed).toHaveLength(1);
    await vi.advanceTimersByTimeAsync(120_000);
    await checking;
    expect(version).toHaveBeenCalledTimes(2);
    expect(pushed).toHaveLength(1);
  });

  it("does not open the question over another dialog; the action works once it is closed", async () => {
    const { mismatch, asking, dialog, press } = setup();
    await mismatch.check();
    dialog.open = true;
    press();
    expect(asking).toEqual([]);
    dialog.open = false;
    press();
    expect(asking).toEqual([true]);
  });
});

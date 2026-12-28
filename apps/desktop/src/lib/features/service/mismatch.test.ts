import { afterEach, describe, expect, it, vi } from "vitest";
import { setLanguage } from "../../i18n/language.svelte";
import type { ToastOptions } from "../toasts/toasts";
import { createServiceMismatch, serviceNotice } from "./mismatch";

afterEach(() => setLanguage("en"));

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
  const version = vi.fn(overrides.version ?? (async () => ({ running: overrides.running ?? 0, expected: 1 })));
  const restart = vi.fn(overrides.restart ?? (async () => {}));
  const mismatch = createServiceMismatch({
    version,
    restart,
    toast: (message, options) => pushed.push({ message, options }),
    dismiss: (id) => dismissed.push(id),
    asking: (open) => asking.push(open),
  });
  const press = () => pushed[0].options!.action!.run();
  return { mismatch, pushed, dismissed, asking, version, restart, press };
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
    const { mismatch, pushed } = setup({ version: () => Promise.reject(new Error("no service")) });
    await expect(mismatch.check()).resolves.toBeUndefined();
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
});

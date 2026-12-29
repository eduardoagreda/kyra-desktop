import { afterEach, describe, expect, it, vi } from "vitest";
import { setLanguage } from "../../i18n/language.svelte";
import { afterOpening, OPENED_BY_MS, OPENED_RETRY_MS, sayOpened, undoneMessage, type OpenedDeps } from "./opened";

const report = { version: "0.3.0", reason: "did-not-open" };

function deps(over: Partial<OpenedDeps> = {}) {
  const waits: number[] = [];
  const calls: string[] = [];
  const made: OpenedDeps = {
    list: vi.fn(async () => void calls.push("list")),
    drawn: vi.fn(async () => void calls.push("drawn")),
    opened: vi.fn(async () => (calls.push("opened"), null)),
    undone: vi.fn(),
    timers: {
      setTimer: (fn, ms) => (waits.push(ms), queueMicrotask(fn)),
      clearTimer: () => {},
    },
    ...over,
  };
  return { made, waits, calls };
}

describe("sayOpened", () => {
  afterEach(() => vi.restoreAllMocks());

  it("says it opened once the lanes are listed and drawn", async () => {
    const { made, calls } = deps();
    await sayOpened(made);
    expect(calls).toEqual(["list", "drawn", "opened"]);
    expect(made.undone).not.toHaveBeenCalled();
  });

  it("tells of the update that was undone", async () => {
    const { made } = deps({ opened: async () => report });
    await sayOpened(made);
    expect(made.undone).toHaveBeenCalledExactlyOnceWith(report);
  });

  it("waits for the lanes to be listed before saying it opened", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const list = vi.fn().mockRejectedValueOnce("no service").mockResolvedValue([]);
    const { made, waits } = deps({ list });
    await sayOpened(made);
    expect(list).toHaveBeenCalledTimes(2);
    expect(waits).toEqual([OPENED_RETRY_MS]);
    expect(made.opened).toHaveBeenCalledOnce();
  });

  // What the watcher gives a new version from its launch (`Watcher::seconds` in `update/first_open.rs`).
  const WATCHER_MS = 60_000;

  it.each([
    ["at once", 0, 0],
    ["slowly, after a slow start", 1_500, 8_000],
  ])("stops trying inside the watcher's minute when the lanes cannot be listed (%s)", async (_, listing, startUp) => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    let clock = startUp;
    const tries: number[] = [];
    const { made } = deps({
      list: async () => {
        tries.push(clock);
        clock += listing;
        throw "no service";
      },
      now: () => clock,
      timers: { setTimer: (fn, ms) => ((clock += ms), queueMicrotask(fn)), clearTimer: () => {} },
    });
    await sayOpened(made);
    expect(made.opened).not.toHaveBeenCalled();
    const last = tries.at(-1)!;
    expect(last).toBeLessThanOrEqual(OPENED_BY_MS);
    // It does not give up early either: the next try would have started too late.
    expect(last + listing + OPENED_RETRY_MS).toBeGreaterThan(OPENED_BY_MS);
    // Room is left to draw the window and to say it.
    expect(WATCHER_MS - OPENED_BY_MS).toBeGreaterThanOrEqual(10_000);
  });

  it("does not say it opened when the window is not drawn, and names that as the cause", async () => {
    const error = vi.spyOn(console, "error").mockImplementation(() => {});
    const { made } = deps({ drawn: () => Promise.reject("no frame") });
    await expect(sayOpened(made)).resolves.toBeUndefined();
    expect(made.opened).not.toHaveBeenCalled();
    expect(error).toHaveBeenCalledExactlyOnceWith("the window was not drawn", "no frame");
  });

  it("keeps a failure to say it opened to itself", async () => {
    const error = vi.spyOn(console, "error").mockImplementation(() => {});
    const { made } = deps({ opened: () => Promise.reject("locked") });
    await expect(sayOpened(made)).resolves.toBeUndefined();
    expect(error).toHaveBeenCalledWith("update_opened failed", "locked");
  });
});

describe("undoneMessage", () => {
  afterEach(() => setLanguage("system"));

  const say = (language: "en" | "es", reason: string) => {
    setLanguage(language);
    return undoneMessage({ version: "0.3.0", reason });
  };

  it("says the version that did not open, and that Kyra is as it was", () => {
    expect(say("en", "did-not-open")).toBe("The update to Kyra 0.3.0 was undone: the new version did not open. Your Kyra is as it was.");
    expect(say("es", "did-not-open")).toBe("La actualización a Kyra 0.3.0 se deshizo: la versión nueva no se abrió. Tu Kyra quedó como estaba.");
  });

  it("says when the new version was never installed", () => {
    expect(say("en", "not-put-in-place")).toBe("The update to Kyra 0.3.0 was undone: the new version was not installed. Your Kyra is as it was.");
    expect(say("es", "not-put-in-place")).toBe("La actualización a Kyra 0.3.0 se deshizo: la versión nueva no se instaló. Tu Kyra quedó como estaba.");
  });

  it("does not say all is as it was when a saved file was not put back", () => {
    expect(say("en", "state-not-restored")).toBe(
      "The update to Kyra 0.3.0 was undone: the new version did not open. Some of Kyra's saved files could not be put back; their copies are in the update/state folder of Kyra's data.",
    );
    expect(say("es", "state-not-restored")).toBe(
      "La actualización a Kyra 0.3.0 se deshizo: la versión nueva no se abrió. No se pudieron restaurar algunos archivos guardados de Kyra; sus copias están en la carpeta update/state de los datos de Kyra.",
    );
  });

  it.each(["something else", "toString", "constructor"])("shows a reason it does not know as it is (%s)", (reason) => {
    expect(say("en", reason)).toBe(`The update to Kyra 0.3.0 was undone: ${reason}. Your Kyra is as it was.`);
  });
});

describe("afterOpening", () => {
  afterEach(() => vi.restoreAllMocks());

  const settled = () => new Promise((resolve) => setTimeout(resolve));
  const run = async (before: Promise<unknown>[], say: () => Promise<void>) => {
    const calls: string[] = [];
    void afterOpening(before, () => (calls.push("say"), say()), [() => calls.push("mismatch"), () => calls.push("check")]);
    await settled();
    return calls;
  };

  it("says it opened once all before it settled, and only then runs what follows", async () => {
    expect(await run([Promise.resolve(), Promise.resolve()], async () => {})).toEqual(["say", "mismatch", "check"]);
  });

  it("runs what follows when saying it opened rejects", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    expect(await run([], () => Promise.reject("x"))).toEqual(["say", "mismatch", "check"]);
  });

  it("runs what follows, without saying it opened, when what comes before rejects", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    expect(await run([Promise.reject("no lanes"), Promise.resolve()], async () => {})).toEqual(["mismatch", "check"]);
  });

  it("names the step that failed: Kyra's start, or saying it opened", async () => {
    const error = vi.spyOn(console, "error").mockImplementation(() => {});
    await run([Promise.reject("no lanes")], async () => {});
    expect(error).toHaveBeenCalledExactlyOnceWith("Kyra's start failed, so it is not said to have opened", "no lanes");
    error.mockClear();
    await run([Promise.resolve()], () => Promise.reject("x"));
    expect(error).toHaveBeenCalledExactlyOnceWith("saying that Kyra opened failed", "x");
  });

  it("runs each of what follows even when one fails", async () => {
    const error = vi.spyOn(console, "error").mockImplementation(() => {});
    const second = vi.fn();
    void afterOpening([], async () => {}, [() => Promise.reject("x"), second]);
    await settled();
    expect(second).toHaveBeenCalledOnce();
    expect(error).toHaveBeenCalledWith("a start step failed", "x");
  });
});

// @vitest-environment happy-dom
// What the interface does differently on Windows, where the review of changes is not made yet.
import { flushSync, mount, unmount } from "svelte";
import { afterEach, describe, expect, it, vi } from "vitest";
import { setLanguage } from "../i18n/language.svelte";
import { folderLabel } from "../features/workspace/folderLabel";
import { laneFolderName, shortenHome } from "../features/lanes/place";
import type { Lane } from "../features/lanes/lanes";
import SettingsDialog from "../features/settings/SettingsDialog.svelte";
import UpdateDialog from "../features/update/UpdateDialog.svelte";
import Workspace from "../features/workspace/Workspace.svelte";
import { createWorkspace } from "../features/workspace/workspace";
import { commandError } from "./errors";
import { DEFAULT_PREFERENCES } from "./preferences";
import type { SpawnSpec } from "./protocol";
import * as tauri from "./tauri";
import { system, terminalFont } from "./theme";

// Nothing the window asks the app for is answered unless a test says so.
vi.mock("./tauri", async (original) => {
  const real = await original<Record<string, unknown>>();
  const unanswered = () => new Promise(() => {});
  return Object.fromEntries(Object.entries(real).map(([name, value]) => [name, typeof value === "function" ? vi.fn(unanswered) : value]));
});

// xterm draws on a canvas, which this page does not have.
vi.mock("../features/terminal/Terminal.svelte", () => ({ default: () => {} }));

const AGENTS = {
  windows: "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/140.0 Safari/537.36 Edg/140.0",
  linux: "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/605.1.15 (KHTML, like Gecko)",
  macos: "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko)",
};
const on = (name: keyof typeof AGENTS) => vi.spyOn(navigator, "userAgent", "get").mockReturnValue(AGENTS[name]);

let app: Record<string, unknown> | undefined;
afterEach(() => {
  if (app) unmount(app);
  app = undefined;
  document.body.innerHTML = "";
  vi.restoreAllMocks();
  setLanguage("en");
});

const lane = (cwd: string) => ({ liveCwd: null, cwd }) as Lane;

describe("the system", () => {
  it("is told apart by what the webview says of itself", () => {
    for (const name of ["windows", "linux", "macos"] as const) {
      on(name);
      expect(system()).toBe(name);
    }
  });

  it("has the fonts of Windows on Windows alone", () => {
    on("windows");
    expect(terminalFont.fontFamily).toBe('"SF Mono", Menlo, Monaco, "Cascadia Mono", Consolas, monospace');
    for (const name of ["linux", "macos"] as const) {
      on(name);
      expect(terminalFont.fontFamily).toBe('"SF Mono", Menlo, Monaco, monospace');
    }
  });
});

describe("a folder of Windows", () => {
  const home = "C:\\Users\\Ana";

  it("is named by its last part, whichever bar the path is written with", () => {
    on("windows");
    expect(laneFolderName(lane("C:\\Users\\Ana\\code\\kyra"), home)).toBe("kyra");
    expect(laneFolderName(lane("C:\\Users\\Ana\\code/kyra\\"), home)).toBe("kyra");
    expect(laneFolderName(lane("C:\\Users\\Ana\\"), home)).toBe("~");
    expect(laneFolderName(lane("C:\\"), home)).toBe("C:\\");
  });

  it("is shortened to ~ under the home folder", () => {
    on("windows");
    expect(shortenHome("C:\\Users\\Ana\\code", home)).toBe("~\\code");
    expect(shortenHome("C:\\Users\\Anabel\\code", home)).toBe("C:\\Users\\Anabel\\code");
    expect(folderLabel("C:\\Users\\Ana\\code\\kyra\\", home)).toEqual({ name: "kyra\\", parent: "~\\code\\" });
    expect(folderLabel("~\\code\\", home)).toEqual({ name: "code\\", parent: "~\\" });
  });

  it("is the home folder however Git Bash writes it, with other bars and capitals", () => {
    on("windows");
    expect(laneFolderName(lane("C:/Users/Ana"), home)).toBe("~");
    expect(laneFolderName(lane("c:/users/ana/"), home)).toBe("~");
    expect(shortenHome("C:/Users/Ana", home)).toBe("~");
    expect(shortenHome("C:/Users/Ana/code", home)).toBe("~/code");
    expect(shortenHome("C:/Users/Anabel/code", home)).toBe("C:/Users/Anabel/code");
  });

  it("keeps the capitals apart on macOS", () => {
    on("macos");
    expect(shortenHome("/users/x/code", "/Users/x")).toBe("/users/x/code");
    expect(laneFolderName(lane("/users/x"), "/Users/x")).toBe("x");
  });

  it("keeps a backslash as part of a name on macOS", () => {
    on("macos");
    expect(laneFolderName(lane("/Users/ana/a\\b"), "/Users/ana")).toBe("a\\b");
  });
});

describe("a new terminal", () => {
  async function started(name: keyof typeof AGENTS) {
    on(name);
    const commands: string[][] = [];
    const backend = {
      create: async (spec: SpawnSpec) => {
        commands.push(spec.command);
        return new Promise<never>(() => {});
      },
    } as unknown as Parameters<typeof createWorkspace>[0];
    void createWorkspace(backend, () => {}, () => {}).newTerminal("the-shell", "/tmp");
    await Promise.resolve();
    return commands;
  }

  it("asks no login shell of Windows, and one of the others", async () => {
    expect(await started("windows")).toEqual([["the-shell"]]);
    expect(await started("macos")).toEqual([["the-shell", "-l"]]);
  });
});

describe("the review on Windows", () => {
  /** The window with one terminal, once it listed it. */
  async function opened(name: keyof typeof AGENTS) {
    on(name);
    vi.mocked(tauri.sessionRestore).mockResolvedValue([
      { id: "a", command: ["sh"], cwd: "/tmp/repo", created_at: "2026-12-30T00:00:00Z", status: "Running" },
    ]);
    vi.mocked(tauri.lostSessions).mockResolvedValue([]);
    app = mount(Workspace, { target: document.body });
    await vi.waitFor(() => expect(document.body.textContent).toContain("repo"));
    flushSync();
  }

  it("looks at no folder for it", async () => {
    await opened("windows");
    expect(tauri.reviewRepos).not.toHaveBeenCalled();
  });

  it("looks at the folders of the terminals elsewhere", async () => {
    await opened("macos");
    await vi.waitFor(() => expect(tauri.reviewRepos).toHaveBeenCalled());
  });

  it("has no choices of its own in Settings", () => {
    const open = () =>
      mount(SettingsDialog, {
        target: document.body,
        props: {
          preferences: DEFAULT_PREFERENCES,
          onChange: () => {},
          onClose: () => {},
          pending: null,
          onCheck: async () => false,
          onSee: () => {},
        },
      });
    const choices = () => [...document.querySelectorAll("fieldset input")].map((input) => input.getAttribute("name"));
    on("windows");
    app = open();
    expect(new Set(choices())).toEqual(new Set(["language", "shell", "laneShows"]));
    unmount(app);
    on("macos");
    app = open();
    expect(new Set(choices())).toEqual(new Set(["language", "reviewLayout", "docTree", "laneShows"]));
  });

  it("is said to be missing in the person's language by a command that reaches it", () => {
    const refusal = { code: "review_not_on_windows", message: "The review of changes is not available on Windows yet." };
    expect(commandError("review_changes", refusal).message).toBe(refusal.message);
    setLanguage("es");
    expect(commandError("review_changes", refusal).message).toBe("La revisión de cambios todavía no está disponible en Windows.");
  });
});

describe("the shell in Settings", () => {
  const radios = () => [...document.querySelectorAll<HTMLInputElement>('input[name="shell"]')];
  function open(shell: "git-bash" | "powershell", onChange: (patch: unknown) => void = () => {}) {
    app = mount(SettingsDialog, {
      target: document.body,
      props: {
        preferences: { ...DEFAULT_PREFERENCES, shell },
        onChange,
        onClose: () => {},
        pending: null,
        onCheck: async () => false,
        onSee: () => {},
      },
    });
    flushSync();
  }

  it.each([
    ["en", "Shell", "For new terminals. Those already open keep theirs."],
    ["es", "Shell", "Para las terminales nuevas. Las que ya están abiertas siguen con la suya."],
  ] as const)("is Git Bash or PowerShell, for new terminals (%s)", (lang, title, note) => {
    on("windows");
    setLanguage(lang);
    const patches: unknown[] = [];
    open("git-bash", (patch) => patches.push(patch));
    const fieldset = radios()[0].closest("fieldset")!;
    expect(fieldset.querySelector("legend")!.textContent).toBe(title);
    expect([...fieldset.querySelectorAll("label")].map((label) => label.textContent!.trim())).toEqual(["Git Bash", "PowerShell"]);
    expect(fieldset.textContent).toContain(note);
    expect(radios().map((radio) => radio.checked)).toEqual([true, false]);
    radios()[1].click();
    expect(patches).toEqual([{ shell: "powershell" }]);
  });

  it("shows PowerShell as chosen when it was", () => {
    on("windows");
    open("powershell");
    expect(radios().map((radio) => radio.checked)).toEqual([false, true]);
  });

  it.each(["macos", "linux"] as const)("is not there on %s", (name) => {
    on(name);
    open("git-bash");
    expect(radios()).toEqual([]);
    expect(document.body.textContent).not.toContain("PowerShell");
  });
});

describe("a new version on Windows", () => {
  it.each([
    ["en", "Download the installer, quit Kyra and run it. Your terminals end when it installs."],
    ["es", "Descarga el instalador, sal de Kyra y ejecútalo. Tus terminales se cierran al instalar."],
  ] as const)("is downloaded with the installer (%s)", (lang, said) => {
    on("windows");
    setLanguage(lang);
    const offer = { version: "9.0.0", current: "1.0.0", notes: [], canInstall: false, download: "https://example.com" };
    app = mount(UpdateDialog, {
      target: document.body,
      props: { offer, lang, onClose: () => {}, onUpdate: () => {}, onDownload: async () => {} },
    });
    flushSync();
    expect(document.body.textContent).toContain(said);
    expect(document.body.textContent).not.toContain(".deb");
  });
});

// @vitest-environment happy-dom
// Git Bash is missing on Windows: what is told, when, and that nothing is downloaded before the person asks.
import { flushSync, mount, unmount } from "svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { setLanguage } from "../../i18n/language.svelte";
import { DEFAULT_PREFERENCES } from "../../platform/preferences";
import type { GitBashStep, Preferences } from "../../platform/protocol";
import * as tauri from "../../platform/tauri";
import Workspace from "../workspace/Workspace.svelte";

// Nothing the window asks the app for is answered unless a test says so.
vi.mock("../../platform/tauri", async (original) => {
  const real = await original<Record<string, unknown>>();
  const unanswered = () => new Promise(() => {});
  const made = Object.fromEntries(Object.entries(real).map(([name, value]) => [name, typeof value === "function" ? vi.fn(unanswered) : value]));
  // There is no window of Tauri's to make glassy.
  return { ...made, glassWindow: { glass: async () => {}, clear: async () => {} } };
});

// xterm draws on a canvas, which this page does not have.
vi.mock("../terminal/Terminal.svelte", () => ({ default: () => {} }));

const AGENTS = {
  windows: "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/140.0 Safari/537.36 Edg/140.0",
  linux: "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/605.1.15 (KHTML, like Gecko)",
  macos: "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko)",
};

let app: Record<string, unknown> | undefined;
/** The preferences the window saved, one after another. */
let saved: Preferences[] = [];
/** How the install the window asked for is told each step. */
let tell: (step: GitBashStep) => void;
let settingsAsked: () => void;
let quitAsked: () => void;
/** The window's close button, while Kyra listens for it. */
let closeAsked: (() => void) | null;

beforeEach(() => {
  saved = [];
  // Asked before Git Bash is looked for, to tell what is new.
  vi.mocked(tauri.appVersion).mockResolvedValue("0.0.1");
  vi.mocked(tauri.preferencesSave).mockImplementation(async (preferences) => void saved.push(preferences));
  vi.mocked(tauri.gitBashInstall).mockImplementation((onStep) => {
    tell = onStep;
    return new Promise(() => {});
  });
  closeAsked = null;
  vi.mocked(tauri.onQuitRequested).mockImplementation(async (handler) => {
    quitAsked = handler;
    return () => {};
  });
  vi.mocked(tauri.onCloseRequested).mockImplementation(async (handler) => {
    closeAsked = handler;
    return () => void (closeAsked = null);
  });
  vi.mocked(tauri.onOpenSettings).mockImplementation(async (handler) => {
    settingsAsked = handler;
    return () => {};
  });
});
afterEach(() => {
  if (app) unmount(app);
  app = undefined;
  document.body.innerHTML = "";
  vi.restoreAllMocks();
  vi.mocked(tauri.gitBashInstall).mockClear();
  vi.mocked(tauri.shellFound).mockClear();
  setLanguage("en");
});

/** The window, once it read its preferences and, on Windows, asked for Git Bash. */
async function opened({ system = "windows" as keyof typeof AGENTS, gitBash = false, gitInstalling = false, preferences = {} as Partial<Preferences> } = {}) {
  vi.spyOn(navigator, "userAgent", "get").mockReturnValue(AGENTS[system]);
  vi.mocked(tauri.shellFound).mockResolvedValue({ gitBash, gitInstalling });
  vi.mocked(tauri.preferencesLoad).mockResolvedValue({ ...DEFAULT_PREFERENCES, language: "en", ...preferences });
  app = mount(Workspace, { target: document.body });
  await settled();
}
const settled = async () => {
  await new Promise((resolve) => setTimeout(resolve, 0));
  flushSync();
};
const dialog = () => document.querySelector<HTMLElement>('[role="alertdialog"]');
const card = () => document.querySelector<HTMLElement>('[role="region"]');
const button = (name: string) => [...document.querySelectorAll("button")].find((b) => b.textContent!.trim() === name || b.getAttribute("aria-label") === name);
const click = async (name: string) => {
  expect(button(name), name).toBeDefined();
  button(name)!.click();
  await settled();
};
const step = async (next: GitBashStep) => {
  tell(next);
  await settled();
};

describe("when Git Bash is missing", () => {
  it.each([
    [
      "en",
      "Git Bash is needed",
      "Kyra's terminals use Git Bash, and it is not installed on this computer. Kyra can download and install the latest version of Git for Windows.",
      ["Skip and use PowerShell", "Install"],
    ],
    [
      "es",
      "Hace falta Git Bash",
      "Las terminales de Kyra usan Git Bash, y no está instalado en esta computadora. Kyra puede descargar e instalar la última versión de Git para Windows.",
      ["Omitir y usar PowerShell", "Instalar"],
    ],
  ] as const)("it says so at start, and asks what to do (%s)", async (language, title, body, buttons) => {
    await opened({ preferences: { language } });
    expect(dialog()!.querySelector("h2")!.textContent).toBe(title);
    expect(dialog()!.querySelector("p")!.textContent).toBe(body);
    for (const name of buttons) expect(button(name), name).toBeDefined();
  });

  it.each([
    ["with Git Bash there", { gitBash: true }],
    ["once it was skipped", { preferences: { gitBashSkipped: true } }],
    ["while an install an earlier Kyra began still runs", { gitInstalling: true }],
    ["with PowerShell chosen", { preferences: { shell: "powershell" as const } }],
    ["on macOS", { system: "macos" as const }],
    ["on Linux", { system: "linux" as const }],
  ])("it says nothing %s", async (_, how) => {
    await opened(how);
    expect(dialog()).toBeNull();
  });

  it("asks nothing of the app about shells off Windows", async () => {
    await opened({ system: "macos" });
    expect(tauri.shellFound).not.toHaveBeenCalled();
  });

  it("downloads nothing until Install is pressed, not even on Enter", async () => {
    await opened();
    dialog()!.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
    await settled();
    expect(tauri.gitBashInstall).not.toHaveBeenCalled();
    await click("Install");
    expect(tauri.gitBashInstall).toHaveBeenCalledTimes(1);
    expect(dialog()).toBeNull();
  });

  it("is skipped for good with PowerShell", async () => {
    await opened();
    await click("Skip and use PowerShell");
    expect(dialog()).toBeNull();
    expect(saved.at(-1)).toMatchObject({ shell: "powershell", gitBashSkipped: true });
    expect(tauri.gitBashInstall).not.toHaveBeenCalled();
  });

  it.each([["×"], ["Escape"]])("decides nothing when closed with %s", async (how) => {
    await opened();
    if (how === "×") await click("Close");
    else {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
      await settled();
    }
    expect(dialog()).toBeNull();
    expect(saved.filter((p) => p.shell !== "git-bash" || p.gitBashSkipped)).toEqual([]);
    expect(tauri.gitBashInstall).not.toHaveBeenCalled();
  });
});

describe("while Git is installed", () => {
  async function installing(language: "en" | "es" = "en") {
    await opened({ preferences: { language } });
    await click(language === "en" ? "Install" : "Instalar");
  }

  it.each([
    ["en", "Installing Git Bash", "Looking for the latest version…", "36 of 72 MB", "Installing. Windows may ask for an administrator."],
    ["es", "Instalando Git Bash", "Buscando la última versión…", "36 de 72 MB", "Instalando. Windows puede pedir un administrador."],
  ] as const)("says how far it is, in a card that cannot be closed (%s)", async (language, title, looking, downloading, running) => {
    await installing(language);
    expect(card()!.querySelector("h2")!.textContent).toBe(title);
    for (const [next, said] of [
      [{ state: "looking" }, looking],
      [{ state: "downloading", done: 36 * 1024 * 1024, total: 72 * 1024 * 1024 }, downloading],
      [{ state: "installing" }, running],
    ] as const) {
      await step(next);
      expect(card()!.textContent).toContain(said);
      expect(card()!.querySelectorAll("button")).toHaveLength(0);
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
      await settled();
      expect(card()).not.toBeNull();
    }
    expect(dialog()).toBeNull();
  });

  it.each([
    ["en", "Git Bash is installed", "New terminals open in it. Those already open keep theirs.", "Done"],
    ["es", "Git Bash está instalado", "Las terminales nuevas se abren con él. Las que ya están abiertas siguen con la suya.", "Listo"],
  ] as const)("ends with Git Bash chosen (%s)", async (language, title, body, done) => {
    await installing(language);
    await step({ state: "ready" });
    expect(card()!.querySelector("h2")!.textContent).toBe(title);
    expect(card()!.textContent).toContain(body);
    expect(saved.at(-1)).toMatchObject({ shell: "git-bash", gitBashSkipped: false });
    await click(done);
    expect(card()).toBeNull();
  });

  const WHY = {
    network: ["Kyra could not download it. Check your internet connection.", "Kyra no pudo descargarlo. Revisa tu conexión a internet."],
    refused: ["Windows asked for an administrator, and the permission was not given.", "Windows pidió un administrador y no se dio el permiso."],
    file: ["What was downloaded is not what it should be, so Kyra did not run it.", "Lo que se descargó no es lo que debía ser, así que Kyra no lo ejecutó."],
    space: ["There is not enough space on the disk.", "No hay espacio suficiente en el disco."],
    installer: ["The Git installer did not finish well.", "El instalador de Git no terminó bien."],
    unanswered: ["GitHub is not answering now. Try again in a while.", "GitHub no está respondiendo ahora. Inténtalo de nuevo dentro de un rato."],
    busy: ["Another install of Git is already under way.", "Ya hay otra instalación de Git en curso."],
  } as const;

  it.each(Object.entries(WHY))("says why it failed, and offers to try again or use PowerShell (%s)", async (reason, [en, es]) => {
    await installing();
    await step({ state: "failed", reason: reason as keyof typeof WHY });
    expect(card()!.querySelector("h2")!.textContent).toBe("Git Bash was not installed");
    expect(card()!.textContent).toContain(en);
    setLanguage("es");
    flushSync();
    expect(card()!.querySelector("h2")!.textContent).toBe("No se instaló Git Bash");
    expect(card()!.textContent).toContain(es);
    for (const name of ["Cerrar", "Usar PowerShell", "Reintentar"]) expect(button(name), name).toBeDefined();
  });

  it("tries again, or takes PowerShell", async () => {
    await installing();
    await step({ state: "failed", reason: "network" });
    await click("Try again");
    expect(tauri.gitBashInstall).toHaveBeenCalledTimes(2);
    expect(card()!.textContent).toContain("Looking for the latest version…");
    await step({ state: "failed", reason: "network" });
    await click("Use PowerShell");
    expect(card()).toBeNull();
    expect(saved.at(-1)).toMatchObject({ shell: "powershell", gitBashSkipped: true });
  });

  it("is said to have failed when the app cannot even be asked", async () => {
    vi.mocked(tauri.gitBashInstall).mockRejectedValue(new Error("gone"));
    await installing();
    expect(card()!.textContent).toContain("The Git installer did not finish well.");
  });
});

describe("Settings without Git Bash", () => {
  async function inSettings(how: Parameters<typeof opened>[0]) {
    await opened(how);
    settingsAsked();
    await settled();
  }
  const skipped = { preferences: { shell: "powershell" as const, gitBashSkipped: true } };

  it.each([
    ["en", "Git Bash is not installed on this computer.", "Install Git Bash", "Install"],
    ["es", "Git Bash no está instalado en esta computadora.", "Instalar Git Bash", "Instalar"],
  ] as const)("offers the install through the same message (%s)", async (language, note, offer, install) => {
    await inSettings({ preferences: { ...skipped.preferences, language } });
    expect(document.body.textContent).toContain(note);
    await click(offer);
    expect(document.querySelector('[role="tablist"]')).toBeNull();
    expect(tauri.gitBashInstall).not.toHaveBeenCalled();
    await click(install);
    await step({ state: "ready" });
    expect(saved.at(-1)).toMatchObject({ shell: "git-bash", gitBashSkipped: false });
  });

  it("offers nothing with Git Bash there, however it got there", async () => {
    await opened(skipped);
    vi.mocked(tauri.shellFound).mockResolvedValue({ gitBash: true, gitInstalling: false });
    settingsAsked();
    await settled();
    expect(document.querySelector('[role="tablist"]')).not.toBeNull();
    expect(button("Install Git Bash")).toBeUndefined();
  });

  it("starts no second install while one is under way", async () => {
    await inSettings(skipped);
    await click("Install Git Bash");
    await click("Install");
    settingsAsked();
    await settled();
    await click("Install Git Bash");
    expect(dialog()).toBeNull();
    expect(tauri.gitBashInstall).toHaveBeenCalledTimes(1);
  });
});

describe("how the install is said to a screen reader", () => {
  it("says each step once, in one region that stays, and not each percent", async () => {
    await opened();
    expect(document.getElementById(dialog()!.getAttribute("aria-describedby")!)!.textContent).toContain("Kyra's terminals use Git Bash");
    await click("Install");
    const region = card()!.querySelector('[role="status"]')!;
    await step({ state: "downloading", done: 1, total: 100 });
    const said = region.textContent;
    expect(said).toBe("Downloading…");
    await step({ state: "downloading", done: 50, total: 100 });
    expect(region.textContent).toBe(said);
    expect(card()!.querySelector("progress")!.getAttribute("aria-label")).toBe("Downloading…");
    for (const next of [{ state: "installing" }, { state: "failed", reason: "network" }] as const) {
      await step(next);
      expect(card()!.querySelector('[role="status"]')).toBe(region);
    }
  });
});

describe("quitting while Git is installed", () => {
  const WARNINGS = {
    downloading: ["Git is being downloaded. If you quit Kyra, it will not be installed.", "Git se está descargando. Si cierras Kyra, no se instalará."],
    installing: [
      "Git is being installed. If you quit Kyra, it goes on, but you will not see when it ends.",
      "Git se está instalando. Si cierras Kyra, la instalación sigue, pero no verás cuándo termina.",
    ],
  } as const;
  const AGENT = { session_id: "a", name: "claude", footprint_kib: 1024 };
  const quitting = () => document.querySelector<HTMLElement>('[aria-labelledby="quit-title"]');

  beforeEach(() => {
    vi.mocked(tauri.appQuit).mockClear().mockResolvedValue(undefined);
    vi.mocked(tauri.agentStop).mockClear().mockResolvedValue(undefined as never);
    vi.mocked(tauri.agentSummary).mockResolvedValue([]);
  });

  async function during(at: keyof typeof WARNINGS, preferences: Partial<Preferences> = {}, language: "en" | "es" = "en") {
    await opened({ preferences: { ...preferences, language } });
    await click(language === "en" ? "Install" : "Instalar");
    await step(at === "installing" ? { state: "installing" } : { state: "downloading", done: 0, total: 1 });
  }
  async function asked(how: () => void) {
    how();
    await settled();
  }

  for (const at of ["downloading", "installing"] as const) {
    it.each([
      ["en", "with lanes", [AGENT]],
      ["en", "without", []],
      ["es", "with lanes", [AGENT]],
      ["es", "without", []],
    ] as const)(`says what becomes of it while ${at} (%s, %s)`, async (language, _, agents) => {
      vi.mocked(tauri.agentSummary).mockResolvedValue([...agents]);
      await during(at, {}, language);
      await asked(quitAsked);
      expect(quitting()!.textContent).toContain(WARNINGS[at][language === "en" ? 0 : 1]);
      expect(tauri.appQuit).not.toHaveBeenCalled();
    });
  }

  it("is told even to who asked not to be asked, keeping what they chose for the agents", async () => {
    vi.mocked(tauri.agentSummary).mockResolvedValue([AGENT]);
    await during("installing", { confirmQuit: false, stopAgents: false });
    await asked(quitAsked);
    expect(quitting()!.textContent).toContain(WARNINGS.installing[0]);
    await click("Quit");
    expect(tauri.appQuit).toHaveBeenCalledTimes(1);
    expect(tauri.agentStop).not.toHaveBeenCalled();
  });

  it("is said too when the window is closed, and only then is the close held back", async () => {
    await opened();
    expect(closeAsked).toBeNull();
    await click("Install");
    await asked(() => closeAsked!());
    expect(quitting()!.textContent).toContain(WARNINGS.downloading[0]);
    await step({ state: "installing" });
    expect(quitting()!.textContent).toContain(WARNINGS.installing[0]);
    await step({ state: "ready" });
    expect(closeAsked).toBeNull();
    expect(quitting()!.textContent).not.toContain("Git");
  });

  it.each([
    ["en", "Install", "listening for the window's close: no events"],
    ["es", "Instalar", "al escuchar el cierre de la ventana: no events"],
  ] as const)("says that a close is not held back where it cannot be listened for (%s)", async (language, install, said) => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    vi.mocked(tauri.onCloseRequested).mockRejectedValue(new Error("no events"));
    await opened({ preferences: { language } });
    await click(install);
    expect(document.body.textContent).toContain(said);
  });

  it("leaves the quit dialog as it was with no install", async () => {
    await opened({ gitBash: true });
    await asked(quitAsked);
    expect(quitting()!.textContent).not.toContain("Git");
    expect(closeAsked).toBeNull();
  });
});

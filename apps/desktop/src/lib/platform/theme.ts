// Kyra's palette, sampled from docs/design/kyra-reference.png. The only place a color is written,
// but for the menu bar of Linux: src-tauri/src/menubar.css repeats some, and menubar.test.ts fails until both agree.
export const palette = {
  canvas: "#17161f",
  surface: "#212130",
  raised: "#2b2a3d",
  border: "#36354e",
  text: "#f4f1fd",
  muted: "#a8a3c7",
  accent: "#8767ed",
  accentStrong: "#795bdd",
  accentSoft: "#a497f6",
  danger: "#dd5961",
  success: "#3fb950",
  idle: "#8b8aa3",
  attention: "#f0b429",
  attentionWash: "rgb(240 180 41 / 9%)",
  shadow: "rgb(8 7 16 / 55%)",
  selection: "rgb(135 103 237 / 35%)",
  addedLine: "rgb(63 185 80 / 16%)",
  addedText: "#6fdd8b",
  removedLine: "rgb(221 89 97 / 18%)",
  removedText: "#ff9aa2",
  repoBlue: "#4fb3ff",
  repoPink: "#f27ec8",
  repoTeal: "#3ad4c0",
  repoLime: "#c8e05a",
  claude: "#d97757",
} as const;

/**
 * The colors that tell the repos of a SOL apart, in the order of their cards; from the fifth repo they repeat, and its
 * name says which it is. None is a color that already means something: added, failed, waiting, Kyra's own.
 */
export const repoColors = [palette.repoBlue, palette.repoPink, palette.repoTeal, palette.repoLime] as const;
export const repoColor = (index: number) => repoColors[index % repoColors.length];

/** `#17161f` at 60% → `#17161f99`: the only form with alpha that xterm reads; any other it drops. */
export const hexWithAlpha = (hex: string, opacity: number) =>
  `${hex}${Math.round((opacity / 100) * 255).toString(16).padStart(2, "0")}`;

/** The terminal's scrollbar at `strength`, 1 being full: quiet at rest, stronger under the pointer and while dragged. */
export const scrollbarColors = (strength: number) => ({
  scrollbarSliderBackground: hexWithAlpha(palette.muted, 40 * strength),
  scrollbarSliderHoverBackground: hexWithAlpha(palette.muted, 60 * strength),
  scrollbarSliderActiveBackground: hexWithAlpha(palette.muted, 75 * strength),
});

export const terminalTheme = {
  background: palette.canvas,
  foreground: palette.text,
  cursor: palette.accent,
  cursorAccent: palette.canvas,
  // `palette.selection`, in the form xterm reads.
  selectionBackground: hexWithAlpha(palette.accent, 35),
  ...scrollbarColors(1),
  // Setting the scrollbar's width also makes xterm draw a ruler with a 1px white line beside it.
  overviewRulerBorder: hexWithAlpha(palette.canvas, 0),
};

/** The scrollbar's width, in the option both xterm and its fit add-on read: they must agree on the room it takes. */
export const terminalScrollbar = { overviewRuler: { width: 8 } };

export const terminalFont = {
  fontSize: 13,
  get fontFamily() {
    const windows = system() === "windows" ? '"Cascadia Mono", Consolas, ' : "";
    return `"SF Mono", Menlo, Monaco, ${windows}monospace`;
  },
};

/** The colors that paint a background; below 100% opacity they let the desktop through (see `glass.ts`). */
export const SURFACES = ["canvas", "surface", "raised"] as const;

const kebab = (name: string) => name.replace(/[A-Z]/g, (c) => `-${c.toLowerCase()}`);

export const onLinux = () => navigator.userAgent.includes("Linux");

/** The system Kyra runs on, as its webview says it. */
export function system(): "windows" | "linux" | "macos" {
  if (navigator.userAgent.includes("Windows")) return "windows";
  return onLinux() ? "linux" : "macos";
}

/** The review of changes is not made for Windows yet: there every way into it is hidden. */
export const hasReview = () => system() !== "windows";

/**
 * `:root` block exposing each palette color as `--k-<name>` for component styles, plus `--k-solid-<surface>`: a copy
 * of each surface the window's opacity never changes, for dialogs read over the terminal.
 *
 * On Linux it also asks for dark controls: GTK draws a select with its own background whatever the style says, and a
 * light one would hide our light text.
 */
export function cssVariables(linux = onLinux()): string {
  const lines = Object.entries(palette).map(([name, value]) => `  --k-${kebab(name)}: ${value};`);
  for (const name of SURFACES) lines.push(`  --k-solid-${name}: ${palette[name]};`);
  if (linux) lines.push("  color-scheme: dark;");
  return `:root {\n${lines.join("\n")}\n}`;
}

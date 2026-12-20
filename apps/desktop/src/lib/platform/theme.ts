// Kyra's palette, sampled from docs/design/kyra-reference.png. The only place a color is written.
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

export const terminalTheme = {
  background: palette.canvas,
  foreground: palette.text,
  cursor: palette.accent,
  cursorAccent: palette.canvas,
  selectionBackground: palette.selection,
};

export const terminalFont = {
  fontSize: 13,
  fontFamily: '"SF Mono", Menlo, Monaco, monospace',
};

/** The colors that paint a background; below 100% opacity they let the desktop through (see `glass.ts`). */
export const SURFACES = ["canvas", "surface", "raised"] as const;

const kebab = (name: string) => name.replace(/[A-Z]/g, (c) => `-${c.toLowerCase()}`);

const onLinux = () => navigator.userAgent.includes("Linux");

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

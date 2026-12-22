// How opaque the window is. Below 100% the surfaces let the desktop through and macOS draws its glass behind them.

import { SURFACES, hexWithAlpha, palette, scrollbarColors, terminalTheme } from "./theme";

export { hexWithAlpha };

/** `#17161f` at 70% → `rgb(23 22 31 / 70%)`. */
export function withAlpha(hex: string, opacity: number): string {
  const [r, g, b] = [1, 3, 5].map((at) => parseInt(hex.slice(at, at + 2), 16));
  return `rgb(${r} ${g} ${b} / ${opacity}%)`;
}

export type GlassWindow = {
  /** Liquid Glass where macOS has it, else its older blur. */
  glass: () => Promise<void>;
  clear: () => Promise<void>;
};

/** The terminal's own background: none below 100%, where the translucent surface behind it shows instead. */
export const terminalBackground = (opacity: number) => (opacity >= 100 ? palette.canvas : hexWithAlpha(palette.canvas, 0));

/** How much of the window's fade the terminal's scrollbar takes: half, so it dims with the window and stays visible. */
const SCROLLBAR_FADE_SHARE = 0.5;

/** The terminal's theme at the window's `opacity`: its background and a scrollbar that fades less than the window. */
export const terminalThemeAt = (opacity: number) => ({
  ...terminalTheme,
  background: terminalBackground(opacity),
  ...scrollbarColors(1 - SCROLLBAR_FADE_SHARE * (1 - Math.min(opacity, 100) / 100)),
});

/** Paints the surfaces at `opacity` and turns the window's glass on below 100%, off at 100%. */
export async function applyGlass(opacity: number, root: HTMLElement, window: GlassWindow): Promise<void> {
  for (const name of SURFACES) {
    if (opacity >= 100) root.style.removeProperty(`--k-${name}`);
    else root.style.setProperty(`--k-${name}`, withAlpha(palette[name], opacity));
  }
  await (opacity >= 100 ? window.clear() : window.glass());
}

// Keys xterm would encode differently from Terminal.app, translated before xterm sees them.

const WORD_JUMPS: Record<string, string> = { ArrowLeft: "\x1bb", ArrowRight: "\x1bf" };

/** Option+Left/Right as ESC b / ESC f, which zsh and readline bind to backward/forward-word.
 * xterm would send ESC[1;3D, which a default zsh leaves unbound. Null: let xterm handle the key. */
export function wordJump(ev: KeyboardEvent): string | null {
  if (ev.type !== "keydown" || !ev.altKey || ev.shiftKey || ev.ctrlKey || ev.metaKey) return null;
  return WORD_JUMPS[ev.key] ?? null;
}

const LINE_JUMPS: Record<string, string> = { Home: "\x1bOH", End: "\x1bOF" };

/** Unmodified Home/End (fn+Left/Right on a Mac) as xterm-256color's terminfo khome/kend, which zsh binds.
 * xterm would send ESC[H / ESC[F outside application cursor mode. Null: let xterm handle the key. */
export function lineJump(ev: KeyboardEvent): string | null {
  if (ev.type !== "keydown" || ev.altKey || ev.shiftKey || ev.ctrlKey || ev.metaKey) return null;
  return LINE_JUMPS[ev.key] ?? null;
}

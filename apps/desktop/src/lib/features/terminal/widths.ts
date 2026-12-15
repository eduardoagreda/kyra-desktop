// Character widths as the shell and the programs in it count them, so the cursor lands where they expect.

import { Unicode11Addon } from "@xterm/addon-unicode11";
import type { Terminal } from "@xterm/xterm";

/** `terminal.unicode` is a proposed xterm API; constructors must pass these options to use it. */
export const WIDTH_OPTIONS = { allowProposedApi: true } as const;

/** Unicode 11 widths: an emoji takes two cells, as in macOS and its shells; xterm's default (6) gives one. */
export function useShellWidths(terminal: Terminal) {
  terminal.loadAddon(new Unicode11Addon());
  terminal.unicode.activeVersion = "11";
}

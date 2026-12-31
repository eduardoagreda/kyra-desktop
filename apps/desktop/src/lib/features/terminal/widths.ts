// Character widths as the shell and the programs in it count them, so the cursor lands where they expect.

import { Unicode11Addon } from "@xterm/addon-unicode11";
import type { IUnicodeVersionProvider, Terminal } from "@xterm/xterm";

/** `terminal.unicode` is a proposed xterm API; constructors must pass these options to use it. */
export const WIDTH_OPTIONS = { allowProposedApi: true } as const;

/** The emojis drawn as such by themselves. Below this block are the letters of flags, which take one cell each. */
const FIRST_EMOJI = 0x1f300;
const EMOJI = /^\p{Emoji_Presentation}$/u;

/**
 * Unicode 11 widths: an emoji takes two cells, as in macOS and its shells; xterm's default (6) gives one. An emoji newer
 * than Unicode 11 takes two as well. Signs made emojis and joined emojis stay as the shell counts them, code by code.
 */
export function useShellWidths(terminal: Terminal) {
  const register = (provider: IUnicodeVersionProvider) => {
    const known = provider.wcwidth.bind(provider);
    provider.wcwidth = (code) => {
      const width = known(code);
      return width === 1 && code >= FIRST_EMOJI && EMOJI.test(String.fromCodePoint(code)) ? 2 : width;
    };
    terminal.unicode.register(provider);
  };
  new Unicode11Addon().activate({ unicode: { register } } as unknown as Terminal);
  terminal.unicode.activeVersion = "11";
}

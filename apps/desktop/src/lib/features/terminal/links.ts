// Web addresses the terminal shows: xterm finds them, and this says which click opens one.

/**
 * What a click on an address does: with Cmd (or Ctrl) held it is handed to `open`, and `failed` hears why it did not
 * open. A click alone is left to the terminal, which selects text with it.
 */
export function linkHandler(open: (url: string) => Promise<void>, failed: (error: unknown) => void) {
  return (event: MouseEvent, url: string) => {
    if (!event.metaKey && !event.ctrlKey) return;
    open(url).catch(failed);
  };
}

/**
 * The same for a hyperlink a program printed (OSC 8), which xterm hands to the terminal's own `linkHandler` option and
 * never to the add-on. Without it xterm asks with `confirm` and opens a window, and neither does anything here.
 */
export function hyperlinkHandler(open: (url: string) => Promise<void>, failed: (error: unknown) => void) {
  return { activate: linkHandler(open, failed) };
}

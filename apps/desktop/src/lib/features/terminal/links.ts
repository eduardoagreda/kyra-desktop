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

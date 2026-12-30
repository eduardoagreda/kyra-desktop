// Web addresses the terminal shows: xterm finds them, and this says which click opens one.

/** Whether a click opens the link under it: with Cmd or Ctrl held. */
export const opensLink = (event: MouseEvent) => event.metaKey || event.ctrlKey;

/**
 * What a click on an address does: with Cmd (or Ctrl) held it is handed to `open`, and `failed` hears why it did not
 * open. A click alone is left to the terminal, which selects text with it.
 */
export function linkHandler(open: (url: string) => Promise<void>, failed: (error: unknown) => void) {
  return (event: MouseEvent, url: string) => {
    if (!opensLink(event)) return;
    open(url).catch(failed);
  };
}

/**
 * The same for a hyperlink a program printed (OSC 8), which xterm hands to the terminal's own `linkHandler` option and
 * never to the add-on. Without it xterm asks with `confirm` and opens a window, and neither does anything here.
 * `openDoc` gets the path of a `file:` link to a document; a link to anything else does nothing.
 */
export function hyperlinkHandler(
  open: (url: string) => Promise<void>,
  failed: (error: unknown) => void,
  openDoc: (path: string) => void,
) {
  const openWeb = linkHandler(open, failed);
  return {
    // Every address comes here, so only those of the web reach `open`.
    allowNonHttpProtocols: true,
    activate(event: MouseEvent, address: string) {
      if (/^https?:/i.test(address)) return openWeb(event, address);
      const path = opensLink(event) ? documentOf(address) : null;
      if (path !== null) openDoc(path);
    },
  };
}

/** The path of the document a `file:` address names. The name of the computer in it is not looked at. */
function documentOf(address: string): string | null {
  try {
    const { protocol, pathname } = new URL(address);
    const path = decodeURIComponent(pathname);
    return protocol === "file:" && /\.md$/i.test(path) ? path : null;
  } catch {
    return null;
  }
}

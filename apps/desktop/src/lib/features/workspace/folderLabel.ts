// How a folder suggestion reads in the dropdown: the folder's own name first, its parent dimmed. Pure.

import { lastBar, shortenHome } from "../lanes/place";

export type FolderLabel = { name: string; parent: string };

/** Splits `item` (a folder ending in a bar) into its last segment and its parent, home shortened to `~`. */
export function folderLabel(item: string, home: string): FolderLabel {
  const path = shortenHome(item, home);
  const cut = lastBar(path, path.length - 1) + 1;
  return { name: path.slice(cut), parent: path.slice(0, cut) };
}

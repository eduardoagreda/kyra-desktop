// What the list of changed files says. Pure.

import type { Base, ChangedFile } from "../../platform/review";

export const heading = (base: Base): string => (base.label === null ? "Uncommitted changes" : `Changes vs ${base.label}`);

/** The files in the order they are listed; a group without files is left out. */
export function groups(files: ChangedFile[]): { title: string; files: ChangedFile[] }[] {
  return [
    { title: "Uncommitted", files: files.filter((file) => file.uncommitted) },
    { title: "Committed on this branch", files: files.filter((file) => !file.uncommitted) },
  ].filter((group) => group.files.length > 0);
}

export function totals(files: ChangedFile[]): { added: number; removed: number } {
  const sum = (key: "added" | "removed") => files.reduce((total, file) => total + (file[key] ?? 0), 0);
  return { added: sum("added"), removed: sum("removed") };
}

/** `folder` ends in a slash, or is empty. */
export function nameParts(path: string): { folder: string; name: string } {
  const start = path.lastIndexOf("/") + 1;
  return { folder: path.slice(0, start), name: path.slice(start) };
}

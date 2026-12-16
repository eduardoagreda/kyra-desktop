// What a lane says about where its terminal is: folder, path, git branch and foreground program. Pure.

import type { Lane } from "./lanes";

const trimSlash = (path: string) => (path.length > 1 ? path.replace(/\/+$/, "") || "/" : path);

/** The folder the terminal is in now, else the one it was created in. */
const folderOf = (lane: Lane) => trimSlash(lane.liveCwd ?? lane.cwd);

/** The folder's name: `~` for home, `/` for the root. */
export function laneTitle(lane: Lane, home: string): string {
  const folder = folderOf(lane);
  if (home && folder === trimSlash(home)) return "~";
  if (folder === "/") return "/";
  return folder.slice(folder.lastIndexOf("/") + 1);
}

/** The title, preceded by the repo's name when the folder is not the repo's own (`kyra / apps`). */
export function laneHeading(lane: Lane, home: string): string {
  const title = laneTitle(lane, home);
  const repo = lane.git?.repo;
  return repo && repo !== title ? `${repo} / ${title}` : title;
}

/** `path` with a leading `home` replaced by `~`; a home that is only a name prefix is left alone. */
export function shortenHome(path: string, home: string): string {
  const root = home ? trimSlash(home) : "";
  if (!root || root === "/") return path;
  if (path === root) return "~";
  return path.startsWith(`${root}/`) ? `~${path.slice(root.length)}` : path;
}

/** The full folder path, with home shortened to `~`. */
export function lanePath(lane: Lane, home: string): string {
  return shortenHome(folderOf(lane), home);
}

/** `branch`, or `detached <sha>`, after `<worktree> ·` in a linked worktree; null outside a repo. */
export function gitLine(lane: Lane): string | null {
  const git = lane.git;
  if (!git) return null;
  const head = git.branch ?? (git.detached ? `detached ${git.detached}` : null);
  if (!head) return null;
  return git.worktree ? `${git.worktree} · ${head}` : head;
}

/** `running`, `running · claude` with a program in front of the shell, or `exited <code>`. */
export function laneStatus(lane: Lane): string {
  if (lane.status === "exited") return `exited ${lane.exitCode ?? "?"}`;
  if (lane.status === "lost") return "lost";
  return lane.foreground ? `running · ${lane.foreground}` : "running";
}

/** The folders the review may look at: a lost lane has no live terminal, so none of its folder is followed. */
export function reviewablePlaces(lanes: Lane[]): { id: string; folder: string }[] {
  return lanes.filter((lane) => lane.status !== "lost").map((lane) => ({ id: lane.id, folder: lane.liveCwd ?? lane.cwd }));
}

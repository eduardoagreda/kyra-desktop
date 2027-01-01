// What a lane says about where its terminal is: folder, path, git branch and foreground program. Pure.

import type { Lane } from "./lanes";
import { t } from "../../i18n/language.svelte";
import { system } from "../../platform/theme";

const trimSlash = (path: string) => {
  // `C:\` keeps its bar: `C:` alone is another folder.
  if (system() === "windows") return /^[A-Za-z]:[\\/]$/.test(path) ? path : path.replace(/[\\/]+$/, "") || path;
  return path.length > 1 ? path.replace(/\/+$/, "") || "/" : path;
};

/** Where the last bar of `path` before `end` is: `/`, and on Windows `\` too; -1 with none. */
export function lastBar(path: string, end = path.length): number {
  const before = path.slice(0, end);
  return system() === "windows" ? Math.max(before.lastIndexOf("/"), before.lastIndexOf("\\")) : before.lastIndexOf("/");
}

/** `path` as two writings of one folder compare: Windows takes either bar and any capitals, and Git Bash writes `/`. */
const same = (path: string) => (system() === "windows" ? path.replace(/\//g, "\\").toLowerCase() : path);

/** The folder the terminal is in now, else the one it was created in. */
const folderOf = (lane: Lane) => trimSlash(lane.liveCwd ?? lane.cwd);

/** The folder's name: `~` for home, `/` for the root. */
export function laneFolderName(lane: Lane, home: string): string {
  const folder = folderOf(lane);
  if (home && same(folder) === same(trimSlash(home))) return "~";
  if (folder === "/") return "/";
  return folder.slice(lastBar(folder) + 1) || folder;
}

/** The name the program that opened the lane gave it, else its folder's name. */
export const laneName = (lane: Lane, home: string): string => lane.title || laneFolderName(lane, home);

/** The given name as is; else the folder's name, preceded by the repo's name when the folder is not the repo's own (`kyra / apps`). */
export function laneHeading(lane: Lane, home: string): string {
  if (lane.title) return lane.title;
  const title = laneFolderName(lane, home);
  const repo = lane.git?.repo;
  return repo && repo !== title ? `${repo} / ${title}` : title;
}

/** `path` with a leading `home` replaced by `~`; a home that is only a name prefix is left alone. */
export function shortenHome(path: string, home: string): string {
  const root = home ? trimSlash(home) : "";
  if (!root || root === "/") return path;
  if (same(path) === same(root)) return "~";
  const under = same(path.slice(0, root.length)) === same(root) && lastBar(path, root.length + 1) === root.length;
  return under ? `~${path.slice(root.length)}` : path;
}

/** The full folder path, with home shortened to `~`. */
export function lanePath(lane: Lane, home: string): string {
  return shortenHome(folderOf(lane), home);
}

/** `branch`, or `detached <sha>`, after `<worktree> ·` in a linked worktree; null outside a repo. */
export function gitLine(lane: Lane): string | null {
  const git = lane.git;
  if (!git) return null;
  const head = git.branch ?? (git.detached ? t("lanes.detached", { sha: git.detached }) : null);
  if (!head) return null;
  return git.worktree ? `${git.worktree} · ${head}` : head;
}

const AGENTS = ["claude", "codex"];
export const isAgent = (program: string | null) => program !== null && AGENTS.includes(program);

/** How a lane looks in the list. `running`: a program that says nothing of itself, or that waits for a first request. */
export type LaneLook = "terminal" | "running" | "working" | "done" | "seen" | "needs" | "error" | "exited" | "lost";

export function laneLook(lane: Lane): LaneLook {
  if (lane.status !== "running") return lane.status;
  switch (lane.agent?.state) {
    case "working":
    case "error":
      return lane.agent.state;
    case "blocked":
      return "needs";
    case "done":
      return lane.agent.seen ? "seen" : "done";
    case "idle":
      return "running";
    default:
      return isAgent(lane.foreground) ? "running" : "terminal";
  }
}

const NEEDS = {
  permission: "lanes.doing.needsPermission",
  question: "lanes.doing.needsAnswer",
  auth: "lanes.doing.needsSignIn",
} as const;
const DOING = { working: "lanes.doing.working", done: "lanes.doing.done", error: "lanes.doing.error" } as const;

/** `claude · working` for a program that says what it does, `running · vim` for one that does not, `running` for the
 * shell alone, or `exited <code>`. */
export function laneStatus(lane: Lane): string {
  if (lane.status === "exited") return t("lanes.status.exited", { code: lane.exitCode ?? "?" });
  if (lane.status === "lost") return t("lanes.status.lost");
  if (!lane.foreground) return t("lanes.status.running");
  const agent = lane.agent;
  if (!agent || agent.state === "idle") return t("lanes.status.runningProgram", { program: lane.foreground });
  // A state or a need the daemon learned after this build is shown as it came, or as needing you.
  const need = agent.need && Object.hasOwn(NEEDS, agent.need) ? NEEDS[agent.need] : "lanes.doing.needsYou";
  const known = Object.hasOwn(DOING, agent.state) ? t(DOING[agent.state as keyof typeof DOING]) : agent.state;
  const doing = agent.state === "blocked" ? t(need) : known;
  return t("lanes.status.agent", { program: lane.foreground, doing });
}

/** The folders the review may look at: a lost lane has no live terminal, so none of its folder is followed. */
export function reviewablePlaces(lanes: Lane[]): { id: string; folder: string }[] {
  return lanes.filter((lane) => lane.status !== "lost").map((lane) => ({ id: lane.id, folder: lane.liveCwd ?? lane.cwd }));
}

// Wire shapes of the daemon protocol as serde emits them (externally tagged enums, base64 bytes).

export type SessionStatus = "Running" | { Exited: { code: number | null } };

/** The git checkout a folder is in; absent fields come across as missing or null. */
export type GitPlace = {
  repo: string;
  branch?: string | null;
  /** Short commit id when HEAD is detached. */
  detached?: string | null;
  /** Linked worktree name; absent in the main checkout. */
  worktree?: string | null;
};

/** What the program in front says it is doing; `change` numbers it, and `seen` is whether the user saw that one. */
export type AgentStatus = {
  state: "idle" | "working" | "done" | "error" | "blocked";
  need?: "permission" | "question" | "auth" | null;
  change: number;
  seen: boolean;
};

export type SessionInfo = {
  id: string;
  command: string[];
  cwd: string;
  created_at: string;
  status: SessionStatus;
  /** Where the terminal is now; only a listing carries these, and only for a running session. */
  live_cwd?: string | null;
  foreground?: string | null;
  git?: GitPlace | null;
  agent?: AgentStatus | null;
  /** What the program that asked for the lane named it. */
  title?: string | null;
};

/** An agent in front of a running session and what it and its processes weigh. */
export type AgentInfo = { session_id: string; name: string; footprint_kib: number };

export type SpawnSpec = {
  command: string[];
  cwd: string;
  env: Record<string, string>;
  cols: number;
  rows: number;
};

export type WireMessage =
  | { Replay: { id: string; data: string } }
  | { ReplayEnd: { id: string } }
  | { Output: { id: string; data: string } }
  | { Exited: { id: string; code: number | null } }
  | { Error: { code: string; message: string } }
  | { Created: SessionInfo }
  | { Sessions: SessionInfo[] }
  | "Ok";

export type AttachEvent =
  | { event: "Message"; data: WireMessage }
  | { event: "Ended"; data: { reason: string } };

export type Defaults = { shell: string; home: string };

export type ReviewLayout = "side-by-side" | "one-at-a-time";

/** Where the tree of a lane's documents is: over the document when its name is clicked, beside it, or in the left column. */
export type DocTree = "popover" | "beside" | "sidebar";

/** How a lane says what it shows: small icons beside its name, or a line of icons with their names. */
export type LaneShows = "icons" | "line";

/** The language of the interface: the system's, or one chosen in Settings. */
export type LanguageChoice = "system" | "en" | "es";

/** The shell of new terminals on Windows. */
export type ShellChoice = "git-bash" | "powershell";

/** What Cmd+Q does and how the review is laid out, from the app's own preferences file. */
export type Preferences = {
  confirmQuit: boolean;
  stopAgents: boolean;
  reviewLayout: ReviewLayout;
  /** The share of the review's width that the document has, beside the code. */
  docsShare: number;
  /** The height of the terminal's strip under the review, in px. */
  terminalStripPx: number;
  docTree: DocTree;
  laneShows: LaneShows;
  /** How opaque the window is, in percent, from 30 to 100: below 100 the desktop shows through. */
  windowOpacity: number;
  /** The version whose news the author last saw, `x.y.z`; null before the first run. */
  seenVersion: string | null;
  language: LanguageChoice;
  /** Whether Kyra asks for its latest release; off, it never asks by itself. */
  checkUpdates: boolean;
  /** Whether the pre-releases are offered too. */
  prereleases: boolean;
  /** The last version whose dialog was shown and closed: it does not open by itself again. That version stays pending. */
  announcedVersion: string | null;
  /** What each agent is asked before an update; null is the default text. */
  saveRequest: string | null;
  /** Read on Windows alone: elsewhere the system says the person's shell. */
  shell: ShellChoice;
  /** Windows alone: Git Bash was said to be missing and the person went without it. It is not said again. */
  gitBashSkipped: boolean;
};

/** Why an install of Git ended with no Git Bash. */
export type GitBashFailure = "network" | "refused" | "file" | "space" | "installer" | "busy" | "unanswered";

/** How far an install of Git is; `done` and `total` are bytes of its installer. */
export type GitBashStep =
  | { state: "looking" }
  | { state: "downloading"; done: number; total: number }
  | { state: "installing" }
  | { state: "ready" }
  | { state: "failed"; reason: GitBashFailure };

/** A newer version than the running one, as `update_check` answers it. */
export type Offer = {
  version: string;
  current: string;
  /** Of every version after `current` up to `version`, newest first. Text from the release, which nobody signs. */
  notes: { version: string; en: string; es: string }[];
  /** Whether this build can install it, or only say that it exists. */
  canInstall: boolean;
  /** The page to download it from, for a Kyra installed from a `.deb`. */
  download: string | null;
};

/** What signing the next version means to macOS, as `update_identity` answers it: the person's own identity, Kyra's
 * that macOS already knows, or one of Kyra's it has not seen, for which it asks for the permissions once more. */
export type UpdateIdentity = "named" | "own" | "new";

// Wire shapes of the review commands, as serde emits them.

/** One working copy of a repo: the main checkout or a linked worktree. */
export type Checkout = {
  root: string;
  /** The linked worktree's name; null for the main checkout. */
  name: string | null;
  branch: string | null;
  /** Short commit id when HEAD is detached. */
  detached: string | null;
  /** Last git activity, ms since the epoch; 0 when unknown. */
  activityMs: number;
};

/** A repo as seen from one of its checkouts. */
export type Repo = {
  mainRoot: string;
  current: Checkout;
  /** The main checkout first, then the linked worktrees, the most recently active first. */
  checkouts: Checkout[];
};

/** A repo beside the one of a lane. `matches`: its checkouts that share a worktree's name, a branch or a SOL number. */
export type Neighbour = Repo & { matches: string[] };

/** The code of a SOL in one repo: its checkout used last, and how much its branch changed (null when unknown). */
export type SolRepo = { repo: Repo; checkout: Checkout; files: number | null; added: number | null; removed: number | null };

/** The SOL a lane is about and where its code is, the lane's repo first. Empty when there is no SOL. */
export type Sol = { sols: string[]; code: SolRepo[] };

/** What there is to review in a checkout. */
export type Work = {
  /** Something is not committed, or not in the main branch. */
  any: boolean;
  head: string | null;
  /** When the last of it was written, ms since the epoch; 0 when unknown. */
  latestMs: number;
};

export type Base = {
  commit: string;
  /** Null: only uncommitted changes are shown. */
  label: string | null;
  /** The base is the one Kyra remembered (what is still unread), not the usual one. */
  unusual: boolean;
};

export type ChangedFile = {
  path: string;
  oldPath: string | null;
  kind: "added" | "modified" | "deleted" | "renamed";
  uncommitted: boolean;
  /** Null when the lines were not counted: a binary, or a file that could not be read or is too big. */
  added: number | null;
  removed: number | null;
  /** Changes whenever the file on disk does. */
  stamp: string;
};

/**
 * What a checkout changed since `base`; `files` are sorted by path. `documents` changed too, but are only listed as
 * documents. `head`: the commit listed, null without commits.
 */
export type Changes = { base: Base; head: string | null; files: ChangedFile[]; documents: ChangedFile[] };

/**
 * How many of the `total` files the whole branch changed have their content in the main branch already. `asOfMs`: when
 * that branch was last fetched, ms since the epoch; null for a local one.
 */
export type InMain = { files: number; total: number; asOfMs: number | null };

/** A file as the screen showed it when the author marked the review as read. */
export type ShownFile = { path: string; stamp: string };

export type Line = {
  /** `gap` stands for unshown lines between two parts. */
  kind: "same" | "add" | "del" | "gap";
  /** Line number in the base; null for an added line and a gap. */
  old: number | null;
  /** Line number on disk; null for a removed line and a gap. */
  new: number | null;
  text: string;
};

export type FileView =
  /** `partial`: only the changes and their context. */
  | { kind: "text"; lines: Line[]; partial: boolean }
  | { kind: "binary" }
  /** Neither on disk nor in the base. */
  | { kind: "gone" };

/** The checkout a document is read from: the reviewed one, or the main one. */
export type DocSource = "worktree" | "main";

export type DocEntry = {
  /** Relative to the checkout, in composed Unicode form. */
  path: string;
  /** Where the branch renamed it from. */
  oldPath: string | null;
  source: DocSource;
  /** Names this branch or worktree, or shares its SOL number. */
  matches: boolean;
  /** Git sees that the branch changed it, and the list of changes leaves it out. */
  changed: boolean;
  /** ms since the epoch; null for a versioned document the branch did not touch. */
  recentMs: number | null;
  /** Git ignores it here, and the main checkout lacks it or holds an older, different copy. */
  notInMain: boolean;
  /** Changes whenever the copies on disk do. */
  stamp: string;
};

export type DocView = { text: string };

/** A document opened by its path, from any folder. */
export type LooseDoc = {
  path: string;
  /** The top folder of its checkout, else the folder it is in. */
  root: string;
  /** Its path from `root`. */
  name: string;
  /** The folder name of the main checkout of its repo; null outside git. */
  repo: string | null;
  /** Changes whenever the file does. */
  stamp: string;
  text: string;
};

/** The checkout a lane reviews in a repo, and who decided it: the author in the picker, or Kyra following the agent. */
export type Choice = { root: string; by: "author" | "kyra" };

/** A lane whose terminal is in the repo `home` reviews `root`, a checkout of the repo `mainRoot`. */
export type Away = { home: string; mainRoot: string; root: string };

/** What Kyra remembers about worktrees, kept on disk. */
export type WorktreeMemory = {
  /** Every repo's checkouts as last seen, by the repo's main checkout. */
  known: Record<string, string[]>;
  /** laneId → main checkout of a repo → the checkout that lane reviews there. */
  choices: Record<string, Record<string, Choice>>;
  /** laneId → the checkout of another repo it reviews. */
  away?: Record<string, Away>;
  /** laneId → checkout of another repo → what it was at when the author dismissed its notice. */
  dismissed?: Record<string, Record<string, string>>;
};

/** A capture or a video of the end-to-end tests. `path` is what to ask for it with. */
export type EvidenceItem = { name: string; path: string; /** Of a video: the test it is from. */ test: string | null };

/** The captures of one test; `title` is null when nothing says which. */
export type EvidenceTest = { title: string | null; captures: EvidenceItem[] };

export type EvidenceRun = {
  name: string;
  /** The folder beside the repo, or the repo, it was found in. */
  place: string;
  latestMs: number;
  tests: EvidenceTest[];
  videos: EvidenceItem[];
};

/** What the end-to-end tests of a checkout's SOL left on disk, the latest run first. */
export type Evidence = { sols: string[]; runs: EvidenceRun[] };

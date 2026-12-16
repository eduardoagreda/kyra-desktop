// The review of each lane: what changed, the open file and the watch that keeps both fresh. No Svelte or Tauri
// here; the app injects the backend, so every order of answers is testable.

import type { ChangedFile, Changes, FileView, Line, ShownFile } from "../../platform/review";
import { ROW_PX, changeStarts, keepPlace } from "./window";

export type OpenFile = {
  file: ChangedFile;
  view: FileView;
  /** No longer among the changes. */
  stale: boolean;
  scrollTop: number;
};

export type LaneReview = {
  open: boolean;
  root: string | null;
  changes: Changes | null;
  file: OpenFile | null;
  /** Paths changed since they were last opened. */
  unseen: string[];
  problem: string | null;
  /** Something asked for is not on screen yet. Refreshing what is already there doesn't count. */
  loading: boolean;
  /** Git answered, or could not, since the lane came on screen. Until then, what it shows is from before. */
  answered: boolean;
};

export type ReviewState = { lanes: Record<string, LaneReview> };

export type ReviewBackend = {
  changes(root: string): Promise<Changes>;
  file(root: string, base: string, path: string, oldPath: string | null): Promise<FileView>;
  mark(root: string, head: string | null, files: ShownFile[]): Promise<void>;
  watch(root: string, onChange: () => void): Promise<void>;
  unwatch(): Promise<void>;
};

export type ReviewTimers = {
  setTimer: (fn: () => void, ms: number) => unknown;
  clearTimer: (handle: unknown) => void;
};

const NOT_A_REPO = "Not a git repository";
const UNREADABLE = "Could not read the changes. Kyra will try again when something changes.";
const NOT_MARKED = "Could not mark the changes as reviewed.";

export const realTimers: ReviewTimers = {
  setTimer: (fn, ms) => setTimeout(fn, ms),
  clearTimer: (handle) => clearTimeout(handle as ReturnType<typeof setTimeout>),
};

/** Delay before trying a failed watch again: 1 s doubling, capped at 30 s. */
const watchRetryMs = (failures: number) => Math.min(1000 * 2 ** failures, 30_000);

/** What a lane remembers beyond what it shows. */
type Memory = {
  changed: Set<string>;
  /** The file the user picked and has not seen yet. */
  asked: string | null;
  listFailed: boolean;
  /** The review went off screen since it last had changes. */
  left: boolean;
  /** Where the open file was when its text went missing. */
  place: { lines: Line[]; scrollTop: number } | null;
};

/** One stretch of a lane being on screen. An answer that finds another session in its place is late. */
type Session = {
  laneId: string;
  root: string;
  listDue: boolean;
  fileDue: boolean;
  reading: boolean;
  answered: boolean;
  watchFailures: number;
  retry: unknown;
};

const freshMemory = (): Memory => ({ changed: new Set(), asked: null, listFailed: false, left: false, place: null });

const nothingRead = (root: string | null) => ({
  root,
  changes: null,
  file: null,
  problem: root === null ? NOT_A_REPO : null,
});

/** Committing a file changes nothing that has to be looked at again, so `uncommitted` doesn't count. */
function sameChange(a: ChangedFile, b: ChangedFile): boolean {
  return (Object.keys(b) as (keyof ChangedFile)[]).every((key) => key === "uncommitted" || a[key] === b[key]);
}

function sameView(a: FileView, b: FileView): boolean {
  if (a.kind !== "text" || b.kind !== "text") return a.kind === b.kind;
  return (
    a.partial === b.partial &&
    a.lines.length === b.lines.length &&
    a.lines.every((line, row) => {
      const other = b.lines[row];
      return line.text === other.text && line.kind === other.kind && line.old === other.old && line.new === other.new;
    })
  );
}

/** The first file as the list shows it: uncommitted ones on top, each group by path. */
const firstFile = (files: ChangedFile[]) => files.find((file) => file.uncommitted) ?? files[0];

/** The file to read next: the one picked, else the open one while it has changes, else the first. */
function nextFile(review: LaneReview, memory: Memory): ChangedFile | undefined {
  const files = review.changes?.files ?? [];
  const path = memory.asked ?? review.file?.file.path;
  return path === undefined ? firstFile(files) : files.find((file) => file.path === path);
}

/** `open` with what was just read: the same file keeps its place, another one starts at its first change. */
function shown(open: OpenFile | null, file: ChangedFile, view: FileView, memory: Memory): OpenFile {
  if (open?.file.path !== file.path) memory.place = null;
  else if (sameView(open.view, view)) return { ...open, file, stale: false };
  else if (open.view.kind === "text") memory.place = { lines: open.view.lines, scrollTop: open.scrollTop };
  if (view.kind !== "text") return { file, view, stale: false, scrollTop: 0 };

  const { place } = memory;
  memory.place = null;
  const scrollTop = place
    ? keepPlace(place.lines, view.lines, place.scrollTop)
    : (changeStarts(view.lines)[0] ?? 0) * ROW_PX;
  return { file, view, stale: false, scrollTop };
}

export function createReview(
  backend: ReviewBackend,
  onChange: (state: ReviewState) => void,
  timers: ReviewTimers = realTimers,
) {
  let state: ReviewState = { lanes: {} };
  const memories = new Map<string, Memory>();
  let onScreen: { laneId: string; root: string | null } | null = null;
  let isVisible = true;
  let session: Session | null = null;
  /** The reads under way, one chain per checkout: two reads of git never overlap there. */
  const chains = new Map<string, Promise<void>>();

  const busy = (s: Session) => s.listDue || s.fileDue || s.reading;

  function update(laneId: string, patch: Partial<LaneReview>) {
    const before = state.lanes[laneId];
    if (!before) return;
    const lane = { ...before, ...patch };
    const { changed, asked } = memories.get(laneId)!;
    const files = lane.changes?.files ?? [];
    const active = session?.laneId === laneId && busy(session) ? session : null;
    // The file being read is about to be seen: a new mark on it waits, one already on screen stays.
    const arriving = active?.fileDue || active?.reading ? nextFile(lane, memories.get(laneId)!)?.path : undefined;
    lane.unseen = files
      .map(({ path }) => path)
      .filter((path) => changed.has(path) && (path !== arriving || before.unseen.includes(path)));
    const missing = lane.changes === null || asked !== null || (lane.file === null && files.length > 0);
    lane.loading = active !== null && missing;
    const isOutside = onScreen?.laneId === laneId && onScreen.root === null && lane.problem !== null;
    lane.answered = lane.root === null ? isOutside : session?.laneId === laneId && session.answered;
    state = { lanes: { ...state.lanes, [laneId]: lane } };
    onChange(state);
  }

  function fail(s: Session, what: string, error: unknown) {
    console.error(`${what} failed`, error);
    update(s.laneId, { problem: UNREADABLE });
  }

  async function readList(s: Session) {
    s.listDue = false;
    s.reading = true;
    let changes: Changes;
    const memory = memories.get(s.laneId)!;
    try {
      changes = await backend.changes(s.root);
    } catch (error) {
      if (s !== session) return;
      s.reading = false;
      s.answered = true;
      memory.listFailed = true;
      return fail(s, "review_changes", error);
    }
    if (s !== session) return;
    s.reading = false;
    s.answered = true;
    memory.listFailed = false;

    const before = state.lanes[s.laneId];
    const now = new Map(changes.files.map((file) => [file.path, file]));
    if (before.changes) {
      const known = new Map(before.changes.files.map((file) => [file.path, file]));
      for (const file of changes.files) {
        const old = known.get(file.path);
        if (!old || !sameChange(old, file)) memory.changed.add(file.path);
      }
    }
    if (memory.asked !== null && !now.has(memory.asked)) memory.asked = null;
    const stale = before.file !== null && !now.has(before.file.file.path);
    // Without changes the area goes, and the file is only remembered: if others come back without it, nobody is reading it.
    const hasFiles = changes.files.length > 0;
    const forgotten = stale && memory.left && before.changes?.files.length === 0 && hasFiles;
    if (hasFiles) memory.left = false;
    const file = before.file && !forgotten ? { ...before.file, stale } : null;
    // Always, though nothing in its entry changed: a submodule changes without telling, and the base may have moved.
    s.fileDue = nextFile({ ...before, changes, file }, memory) !== undefined;
    update(s.laneId, { changes, file, problem: s.fileDue ? before.problem : null });
  }

  async function readFile(s: Session) {
    s.fileDue = false;
    const memory = memories.get(s.laneId)!;
    const { asked } = memory;
    const review = state.lanes[s.laneId];
    const file = nextFile(review, memory);
    if (!file) return;
    s.reading = true;
    let view: FileView;
    try {
      view = await backend.file(s.root, review.changes!.base.commit, file.path, file.oldPath);
    } catch (error) {
      if (s !== session) return;
      s.reading = false;
      // Another file was picked meanwhile, and its own read is due.
      if (memory.asked !== asked) return;
      // Not kept for later: by then the user is reading something else.
      memory.asked = null;
      return fail(s, "review_file", error);
    }
    if (s !== session) return;
    s.reading = false;
    if (memory.asked !== asked) return;
    memory.asked = null;
    memory.changed.delete(file.path);
    const { file: open, problem } = state.lanes[s.laneId];
    update(s.laneId, { file: shown(open, file, view, memory), problem: memory.listFailed ? problem : null });
  }

  /** Reads what is due in `root`, one thing at a time, for whichever session is there when each read ends. */
  async function readAll(root: string) {
    try {
      while (session?.root === root && (session.fileDue || session.listDue)) {
        await (session.fileDue ? readFile(session) : readList(session));
      }
    } finally {
      chains.delete(root);
    }
  }

  function read(s: Session): Promise<void> {
    const running = chains.get(s.root);
    if (running) return running;
    const chain = readAll(s.root);
    chains.set(s.root, chain);
    return chain;
  }

  function refresh(s: Session) {
    if (s !== session) return;
    s.listDue = true;
    void read(s);
  }

  function watch(s: Session) {
    backend
      .watch(s.root, () => refresh(s))
      // What changed before the watch began was not told.
      .then(() => refresh(s))
      .catch((error) => {
        if (s !== session) return;
        console.error("review_watch failed", error);
        s.retry = timers.setTimer(() => {
          if (s !== session) return;
          watch(s);
          // Without a watch nobody tells of a change, so each try looks for itself.
          refresh(s);
        }, watchRetryMs(s.watchFailures++));
      });
  }

  function stop(s: Session) {
    session = null;
    if (s.retry !== undefined) timers.clearTimer(s.retry);
    // Not waited for: it can take seconds.
    backend.unwatch().catch((error) => console.error("review_unwatch failed", error));
    update(s.laneId, {});
  }

  /** Makes the session match what is on screen. */
  function sync() {
    const root = onScreen?.root ?? null;
    const wanted = isVisible && onScreen && root !== null && state.lanes[onScreen.laneId]?.open;
    if (wanted && session?.laneId === onScreen!.laneId && session.root === root) return;
    if (session) stop(session);
    if (!wanted) return;
    const { laneId } = onScreen!;
    const fileDue = memories.get(laneId)!.asked !== null;
    const s: Session = { laneId, root, listDue: true, fileDue, reading: false, answered: false, watchFailures: 0, retry: undefined };
    session = s;
    watch(s);
    void read(s);
    update(laneId, {});
  }

  return {
    state: () => state,

    toggle(laneId: string) {
      const lane = state.lanes[laneId];
      if (lane) {
        update(laneId, { open: !lane.open });
      } else {
        const here = onScreen?.laneId === laneId;
        const read = here ? nothingRead(onScreen!.root) : { root: null, changes: null, file: null, problem: null };
        memories.set(laneId, freshMemory());
        state = { lanes: { ...state.lanes, [laneId]: { ...read, open: true, unseen: [], loading: false, answered: false } } };
        update(laneId, {});
      }
      sync();
    },

    /** The lane on screen and the checkout it reviews; null root: not a git repository. */
    show(laneId: string | null, root: string | null) {
      onScreen = laneId === null ? null : { laneId, root };
      const lane = laneId === null ? undefined : state.lanes[laneId];
      // What was read in another checkout says nothing about this one.
      if (lane && (lane.root !== root || (root === null && !lane.answered))) {
        if (session?.laneId === laneId) stop(session!);
        memories.set(laneId!, freshMemory());
        update(laneId!, nothingRead(root));
      }
      sync();
    },

    /** The review of `laneId` is not on screen any more. */
    left(laneId: string) {
      const memory = memories.get(laneId);
      if (memory) memory.left = true;
    },

    visible(value: boolean) {
      isVisible = value;
      sync();
    },

    /** Resolves once the file is on screen, could not be read or another one was asked for and read. */
    async openFile(path: string): Promise<void> {
      const lane = onScreen && state.lanes[onScreen.laneId];
      if (!lane?.open || !lane.changes?.files.some((file) => file.path === path)) return;
      memories.get(onScreen!.laneId)!.asked = path;
      if (session) session.fileDue = true;
      update(onScreen!.laneId, {});
      if (session) await read(session);
    },

    /**
     * Marks as reviewed the changes on screen now, and reads the list again; resolves once that read is done. If it
     * cannot be marked the list stays and the lane says so.
     */
    async mark(): Promise<void> {
      const s = session;
      const shown = s && state.lanes[s.laneId]?.changes;
      if (!s || !shown) return;
      // Only the uncommitted files need a stamp: the base moves up to the commit shown, and that clears the rest.
      const files = shown.files.filter((file) => file.uncommitted).map(({ path, stamp }) => ({ path, stamp }));
      try {
        await backend.mark(s.root, shown.head, files);
      } catch (error) {
        console.error("review_mark failed", error);
        if (s !== session) return;
        return update(s.laneId, { problem: NOT_MARKED });
      }
      // Through the same chain as every read, whatever the watch says.
      if (s === session) refresh(s);
      await chains.get(s.root);
    },

    scrolled(scrollTop: number) {
      const lane = onScreen && state.lanes[onScreen.laneId];
      if (!lane?.open || !lane.file || lane.file.scrollTop === scrollTop) return;
      update(onScreen!.laneId, { file: { ...lane.file, scrollTop } });
    },

    forget(laneId: string) {
      const { [laneId]: _, ...lanes } = state.lanes;
      const known = laneId in state.lanes;
      state = { lanes };
      memories.delete(laneId);
      if (onScreen?.laneId === laneId) onScreen = null;
      sync();
      if (known) onChange(state);
    },
  };
}

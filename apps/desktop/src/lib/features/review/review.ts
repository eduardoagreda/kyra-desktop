// The review of each lane: what changed, the open file and the watch that keeps both fresh. No Svelte or Tauri
// here; the app injects the backend, so every order of answers is testable.

import type { ChangedFile, Changes, Checkout, DocEntry, DocSource, DocView, FileView, InMain, Line, LooseDoc, ShownFile } from "../../platform/review";
import { DOCS_UNREADABLE, hasCode, hasReview, isOfLane, LOOSE_UNREADABLE, NOT_A_REPO, NOT_MARKED, UNREADABLE } from "./files";
import { ROW_PX, changeStarts, keepPlace } from "./window";

export type OpenFile = {
  file: ChangedFile;
  view: FileView;
  /** No longer among the changes. */
  stale: boolean;
  scrollTop: number;
};

/** The block of a document at the top of its pane, and how far below the top it starts; negative when it starts above. */
export type DocPlace = { key: string; offset: number };

export type OpenDoc = {
  entry: DocEntry;
  view: DocView;
  scrollTop: number;
  /** What is being read, which stays true when what is above it has another height. */
  place?: DocPlace | null;
  /** The author picked it; a newer document never takes its place. */
  chosen: boolean;
};

/** A document opened by its path, of any folder: it is not of the checkout, and stays when that one changes. */
export type OpenLoose = { doc: LooseDoc; scrollTop: number; place?: DocPlace | null };

/** What the pane does with a document opened by its path. */
export type LooseHandlers = {
  /** The repo of the lane: a document of any other says which one it is from. */
  repo: string | null;
  /** A link to another document was clicked. */
  onLink: (path: string) => void;
  onScrolled: (path: string, scrollTop: number, place: DocPlace | null) => void;
  loadImage: (path: string, href: string) => Promise<string | null>;
};

export type LaneReview = {
  open: boolean;
  /** The checkout the code under review is read from. */
  root: string | null;
  /** The checkout the documents are read from: `root`, unless a document sent the code somewhere else. */
  docRoot: string | null;
  changes: Changes | null;
  file: OpenFile | null;
  /** Paths changed since they were last opened. */
  unseen: string[];
  problem: string | null;
  /** Something asked for is not on screen yet. Refreshing what is already there doesn't count. */
  loading: boolean;
  /** Git answered, or could not, since the lane came on screen. Until then, what it shows is from before. */
  answered: boolean;
  /** The documents the lane can read, the likeliest first. */
  docs: DocEntry[];
  /** The document on screen, if one is worth showing: the lane has changes or a document that matches it. */
  doc: OpenDoc | null;
  /** Paths of documents that changed or came, or became the default, since they were last open. */
  unseenDocs: string[];
  docsProblem: string | null;
  /** The documents were listed, or could not be, since the lane came on screen. */
  docsAnswered: boolean;
  /** A new worktree the agent made, waiting for the author to say yes: something is on screen, so it is never switched to by itself. */
  offered: Checkout | null;
  /** Every change of the branch is wanted, marked as reviewed or not, instead of what is left to review. */
  whole: boolean;
  /** How much of the whole branch is in the main one; null until it is known, or when there is nothing to say. */
  inMain: InMain | null;
  /** The document opened by its path; it is shown before `doc`. */
  loose: OpenLoose | null;
  looseProblem: string | null;
};

export type ReviewState = { lanes: Record<string, LaneReview> };

export type ReviewBackend = {
  changes(root: string, whole: boolean): Promise<Changes>;
  file(root: string, base: string, path: string, oldPath: string | null): Promise<FileView>;
  inMain(root: string): Promise<InMain | null>;
  mark(root: string, head: string | null, files: ShownFile[]): Promise<void>;
  docs(root: string): Promise<DocEntry[]>;
  doc(root: string, path: string, source: DocSource): Promise<DocView>;
  /** Null when the document is still the one with the stamp `seen`. */
  readLoose(path: string, seen: string | null): Promise<LooseDoc | null>;
  watch(root: string, onChange: () => void): Promise<void>;
  unwatch(): Promise<void>;
};

export type ReviewTimers = {
  setTimer: (fn: () => void, ms: number) => unknown;
  clearTimer: (handle: unknown) => void;
};


export const realTimers: ReviewTimers = {
  setTimer: (fn, ms) => setTimeout(fn, ms),
  clearTimer: (handle) => clearTimeout(handle as ReturnType<typeof setTimeout>),
};

/** Delay before trying a failed watch again: 1 s doubling, capped at 30 s. */
const watchRetryMs = (failures: number) => Math.min(1000 * 2 ** failures, 30_000);

/** What a lane remembers beyond what it shows. */
type Memory = CodeMemory & DocMemory;

/** The part of the memory that belongs to the checkout of the code. */
type CodeMemory = {
  changed: Set<string>;
  /** The file the user picked and has not seen yet. */
  asked: string | null;
  listFailed: boolean;
  /** The review went off screen since it last had changes. */
  left: boolean;
  /** Where the open file was when its text went missing. */
  place: { lines: Line[]; scrollTop: number } | null;
  /** The changes on screen are those of the whole branch. */
  listedWhole: boolean;
};

/** The part of the memory that belongs to the checkout of the documents. */
type DocMemory = {
  /** The document the author picked. */
  docChosen: string | null;
  /** Documents changed, new, or the default, since they were last open. */
  docChanged: Set<string>;
  /** The documents were listed before, so a new one is news. */
  docsKnown: boolean;
  /** The default as of the last listing. */
  docFirst: string | null;
  /** Counts the reads of a document's text; an answer of another number is late. */
  docRead: number;
  /** The documents were listed, or could not be, since they came on screen. */
  docsListed: boolean;
};

/** One stretch of a lane being on screen. An answer that finds another session in its place is late. */
type Session = {
  laneId: string;
  root: string;
  /** Where the documents are read from; `root` unless told otherwise. */
  docRoot: string;
  listDue: boolean;
  fileDue: boolean;
  reading: boolean;
  answered: boolean;
  watchFailures: number;
  retry: unknown;
  docsDue: boolean;
  docsAnswered: boolean;
  /** The documents are being read; they never wait for the code, nor the code for them. */
  docsRunning: Promise<void> | null;
  mainDue: boolean;
  /** The branch is being compared with the main one; nothing waits for it. */
  mainRunning: boolean;
};

const freshCodeMemory = (): CodeMemory => ({
  changed: new Set(),
  asked: null,
  listFailed: false,
  left: false,
  place: null,
  listedWhole: false,
});

const freshDocMemory = (): DocMemory => ({
  docChosen: null,
  docChanged: new Set(),
  docsKnown: false,
  docFirst: null,
  docRead: 0,
  docsListed: false,
});

const freshMemory = (): Memory => ({ ...freshCodeMemory(), ...freshDocMemory() });

/** What the lane shows of its code, none of it read yet. */
const nothingOfCode = (root: string | null) => ({
  root,
  changes: null,
  file: null,
  problem: root === null ? NOT_A_REPO : null,
  offered: null,
  whole: false,
  inMain: null,
});

/** What the lane shows of its documents, none of them read yet. */
const nothingOfDocs = { docs: [], doc: null, docsProblem: null };

const nothingRead = (root: string | null, docRoot: string | null = root) => ({
  ...nothingOfCode(root),
  ...nothingOfDocs,
  docRoot,
});

/** Something the reader may be in the middle of. A file can stay open with nothing to review, when no area is drawn. */
const isBeingRead = (lane: LaneReview) => lane.open && hasReview(lane) && (lane.file !== null || lane.doc !== null);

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

const sameEntry = (a: DocEntry, b: DocEntry) =>
  (Object.keys(b) as (keyof DocEntry)[]).every((key) => a[key] === b[key]);

const sameEntries = (a: DocEntry[], b: DocEntry[]) => a.length === b.length && a.every((entry, i) => sameEntry(entry, b[i]));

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
  /** The author said yes to the offer of `checkout` for `laneId`, or nothing is on screen any more and it is as if they had: then `byAuthor` is false. */
  onAccepted: (laneId: string, checkout: Checkout, byAuthor: boolean) => void = () => {},
) {
  let state: ReviewState = { lanes: {} };
  const memories = new Map<string, Memory>();
  let onScreen: { laneId: string; root: string | null; docRoot: string | null } | null = null;
  let isVisible = true;
  let session: Session | null = null;
  /** The reads under way, one chain per checkout: two reads of git never overlap there. */
  const chains = new Map<string, Promise<void>>();
  /** The clicks on a document, counted, and by lane the last one that counts: a slow answer to an earlier one is
   * dropped. Apart from the memory, which goes with the checkout. */
  let clicks = 0;
  const lastClick = new Map<string, number>();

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
    lane.docsAnswered = lane.root === null ? isOutside : session?.laneId === laneId && session.docsAnswered;
    const docChanged = memories.get(laneId)!.docChanged;
    lane.unseenDocs = lane.docs.map(({ path }) => path).filter((path) => docChanged.has(path));
    state = { lanes: { ...state.lanes, [laneId]: lane } };
    onChange(state);
    // Nobody is reading any more, so there is nothing to wait for. Later: the callback changes the lane's checkout.
    if (lane.offered && !isBeingRead(lane)) queueMicrotask(() => state.lanes[laneId]?.offered && !isBeingRead(state.lanes[laneId]) && accept(laneId, false));
  }

  function accept(laneId: string, byAuthor: boolean) {
    const offered = state.lanes[laneId]?.offered;
    if (!offered) return;
    update(laneId, { offered: null });
    onAccepted(laneId, offered, byAuthor);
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
    const { whole } = state.lanes[s.laneId];
    /** The other list was asked for meanwhile, and its own read is due. */
    const isLate = () => state.lanes[s.laneId].whole !== whole;
    try {
      changes = await backend.changes(s.root, whole);
    } catch (error) {
      if (s !== session) return;
      s.reading = false;
      if (isLate()) return;
      s.answered = true;
      memory.listFailed = true;
      wakeDocs(s);
      return fail(s, "review_changes", error);
    }
    if (s !== session) return;
    s.reading = false;
    if (isLate()) return;
    s.answered = true;
    memory.listFailed = false;
    const switched = memory.listedWhole !== whole;
    memory.listedWhole = whole;

    const before = state.lanes[s.laneId];
    const now = new Map(changes.files.map((file) => [file.path, file]));
    // What only one of the two lists has did not change.
    if (before.changes && !switched) {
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
    const forgotten = stale && hasFiles && (switched || (memory.left && before.changes?.files.length === 0));
    if (hasFiles) memory.left = false;
    const file = before.file && !forgotten ? { ...before.file, stale } : null;
    // Always, though nothing in its entry changed: a submodule changes without telling, and the base may have moved.
    s.fileDue = nextFile({ ...before, changes, file }, memory) !== undefined;
    update(s.laneId, { changes, file, problem: s.fileDue ? before.problem : null });
    // After the changes, which the backend lists once for both.
    wakeDocs(s);
    void compareWithMain(s);
  }

  /** One comparison at a time, and once more for every ask meanwhile. */
  async function compareWithMain(s: Session) {
    s.mainDue = true;
    if (s.mainRunning) return;
    s.mainRunning = true;
    while (s === session && s.mainDue) {
      s.mainDue = false;
      let inMain: InMain | null = null;
      try {
        inMain = await backend.inMain(s.root);
      } catch (error) {
        // Only the tag goes: the review is as good without it.
        console.error("review_in_main failed", error);
      }
      if (s === session) update(s.laneId, { inMain });
    }
    s.mainRunning = false;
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

  /** The document to show: the one picked, else the open one while it is being read, else the first listed. */
  function pickDoc(lane: LaneReview, memory: Memory, entries: DocEntry[]): DocEntry | undefined {
    const chosen = entries.find((entry) => entry.path === memory.docChosen);
    if (chosen) return chosen;
    memory.docChosen = null;
    const open = lane.doc;
    // Scrolled: someone is reading it.
    const reading = open && open.scrollTop > 0 ? entries.find((entry) => entry.path === open.entry.path) : undefined;
    return reading ?? entries[0];
  }

  /** Whether the document on screen is `entry` as it is now. */
  const isCurrent = ({ doc }: LaneReview, entry: DocEntry) => doc?.entry.path === entry.path && doc.entry.stamp === entry.stamp;

  /** Reads the text of `entry` and puts it on screen if it is still the one wanted when it comes. */
  async function readDoc(s: Session, entry: DocEntry) {
    const memory = memories.get(s.laneId)!;
    const read = ++memory.docRead;
    let view: DocView;
    try {
      view = await backend.doc(s.docRoot, entry.path, entry.source);
    } catch (error) {
      if (s !== session || read !== memory.docRead) return;
      console.error("review_doc failed", error);
      return update(s.laneId, { docsProblem: DOCS_UNREADABLE });
    }
    if (s !== session || read !== memory.docRead) return;
    // Meanwhile the author went back to the document that was already on screen.
    if (memory.docChosen !== null && memory.docChosen !== entry.path) return;
    const { doc: open, docs } = state.lanes[s.laneId];
    // Meanwhile it went away.
    if (!docs.some(({ path }) => path === entry.path)) return;
    memory.docChanged.delete(entry.path);
    const same = open?.entry.path === entry.path;
    update(s.laneId, {
      doc: { entry, view, scrollTop: same ? open.scrollTop : 0, place: same ? open.place : null, chosen: memory.docChosen === entry.path },
      docsProblem: null,
    });
  }

  async function readDocs(s: Session) {
    const memory = memories.get(s.laneId)!;
    let entries: DocEntry[];
    try {
      entries = await backend.docs(s.docRoot);
    } catch (error) {
      if (s !== session) return;
      s.docsAnswered = memory.docsListed = true;
      console.error("review_docs failed", error);
      return update(s.laneId, { docsProblem: DOCS_UNREADABLE });
    }
    if (s !== session) return;
    s.docsAnswered = memory.docsListed = true;

    const before = state.lanes[s.laneId];
    // Shown only when it would have an area: with nothing else to look at, a document nobody asked for stays unread.
    // Those of another checkout were asked for, so they are worth it.
    const worth = s.docRoot !== s.root || hasCode(before) || entries.some(isOfLane);
    const wanted = worth ? pickDoc(before, memory, entries) : undefined;
    const open = before.doc;
    const known = new Map(before.docs.map((entry) => [entry.path, entry]));
    for (const entry of entries) {
      const old = known.get(entry.path);
      if (entry.path === wanted?.path) continue;
      if (old ? old.stamp !== entry.stamp : memory.docsKnown) memory.docChanged.add(entry.path);
    }
    // A newer default that did not take the place of the one being read is news too.
    const [first] = entries;
    if (wanted && first && first.path !== wanted.path && first.path !== memory.docFirst) memory.docChanged.add(first.path);
    memory.docFirst = first?.path ?? null;
    memory.docsKnown = true;
    for (const path of memory.docChanged) if (!entries.some((entry) => entry.path === path)) memory.docChanged.delete(path);

    const docs = sameEntries(before.docs, entries) ? before.docs : entries;
    const unchanged = wanted !== undefined && isCurrent(before, wanted);
    if (wanted === undefined) memory.docRead++;
    update(s.laneId, {
      docs,
      docsProblem: null,
      doc: wanted === undefined ? null : unchanged && open ? (sameEntry(open.entry, wanted) ? open : { ...open, entry: wanted }) : open,
    });
    if (wanted === undefined || unchanged) return;
    await readDoc(s, wanted);
  }

  /** Reads the documents once the current read, if any, is over, and once more for every ask meanwhile. */
  function wakeDocs(s: Session) {
    s.docsDue = true;
    s.docsRunning ??= (async () => {
      try {
        while (s === session && s.docsDue) {
          s.docsDue = false;
          await readDocs(s);
        }
      } finally {
        s.docsRunning = null;
      }
    })();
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
    const docRoot = onScreen?.docRoot ?? root;
    if (wanted && session?.laneId === onScreen!.laneId && session.root === root && session.docRoot === docRoot) return;
    if (session) stop(session);
    if (!wanted) return;
    const { laneId } = onScreen!;
    const fileDue = memories.get(laneId)!.asked !== null;
    const s: Session = {
      laneId, root, docRoot: docRoot!, listDue: true, fileDue, reading: false, answered: false, watchFailures: 0,
      retry: undefined, docsDue: false, docsAnswered: memories.get(laneId)!.docsListed, docsRunning: null, mainDue: false,
      mainRunning: false,
    };
    session = s;
    // Only the code's checkout is watched: the documents of another one are read again on the next refresh.
    watch(s);
    void read(s);
    // Apart from the code, they have no changes to wait for.
    if (docRoot !== root) wakeDocs(s);
    update(laneId, {});
  }

  /** Shows the review of `laneId`, or hides it. */
  function toggle(laneId: string) {
    const lane = state.lanes[laneId];
    if (lane) {
      update(laneId, { open: !lane.open, looseProblem: null });
    } else {
      const here = onScreen?.laneId === laneId;
      const read = here
        ? nothingRead(onScreen!.root, onScreen!.docRoot)
        : { ...nothingOfCode(null), problem: null, ...nothingOfDocs, docRoot: null };
      memories.set(laneId, freshMemory());
      state = { lanes: { ...state.lanes, [laneId]: { ...read, open: true, unseen: [], unseenDocs: [], loading: false, answered: false, docsAnswered: false, loose: null, looseProblem: null } } };
      update(laneId, {});
    }
    sync();
  }

  return {
    state: () => state,

    toggle,

    /**
     * Opens the document at `at` in `laneId`, and its review if it is hidden. `at` may still be being looked for: its turn
     * is the one of the click, and when there is none nothing changes. Resolves once it was read or could not be, with
     * whether it is what the lane shows.
     */
    async openLoose(laneId: string, at: string | Promise<string | null>): Promise<boolean> {
      const click = ++clicks;
      const path = typeof at === "string" ? at : await at;
      if (path === null || (lastClick.get(laneId) ?? 0) > click) return false;
      lastClick.set(laneId, click);
      if (!state.lanes[laneId]) toggle(laneId);
      const show = (patch: Pick<LaneReview, "loose" | "looseProblem">) => {
        // Another one was asked for, or the lane is gone.
        if (lastClick.get(laneId) !== click) return false;
        update(laneId, { open: true, ...patch });
        sync();
        return true;
      };
      try {
        const doc = await backend.readLoose(path, null);
        if (!doc) return false;
        const before = state.lanes[laneId]?.loose;
        const same = before?.doc.path === doc.path;
        return show({ loose: same ? { ...before!, doc } : { doc, scrollTop: 0 }, looseProblem: null });
      } catch (error) {
        console.error("review_read_doc failed", error);
        return show({ loose: null, looseProblem: LOOSE_UNREADABLE });
      }
    },

    /** Reads again the document `laneId` opened by its path, if it changed. One that cannot be read any more stays. */
    async refreshLoose(laneId: string): Promise<void> {
      const lane = state.lanes[laneId];
      if (!lane?.open || !lane.loose) return;
      const { path, stamp } = lane.loose.doc;
      const doc = await backend.readLoose(path, stamp).catch(() => null);
      const now = state.lanes[laneId]?.loose;
      if (doc && now?.doc.path === path && now.doc.stamp === stamp) update(laneId, { loose: { ...now, doc } });
    },

    /** The user scrolled the document `path`, opened by its path in `laneId`. */
    looseScrolled(laneId: string, path: string, scrollTop: number, place: DocPlace | null = null) {
      const loose = state.lanes[laneId]?.loose;
      if (loose?.doc.path !== path || loose.scrollTop === scrollTop) return;
      update(laneId, { loose: { ...loose, scrollTop, place } });
    },

    /**
     * A new worktree for `laneId`, or null to take the offer back. Returns true when it is kept as an offer, because
     * something is on screen; false when the lane may switch at once, which is then the caller's to do.
     */
    offer(laneId: string, checkout: Checkout | null): boolean {
      const lane = state.lanes[laneId];
      if (!lane) return false;
      if (checkout === null) {
        if (lane.offered) update(laneId, { offered: null });
        return false;
      }
      if (!isBeingRead(lane)) return false;
      update(laneId, { offered: checkout });
      return true;
    },

    /** The author took the offer of the lane on screen. */
    acceptOffer() {
      if (onScreen) accept(onScreen.laneId, true);
    },

    /**
     * The lane on screen and the checkout it reviews; null root: not a git repository. Its documents are read from
     * `docRoot`, which is `root` unless a document sent the code to another checkout: then they stay where they are.
     */
    show(laneId: string | null, root: string | null, docRoot: string | null = root) {
      onScreen = laneId === null ? null : { laneId, root, docRoot };
      const lane = laneId === null ? undefined : state.lanes[laneId];
      // What was read in another checkout says nothing about this one.
      if (lane && (lane.root !== root || lane.docRoot !== docRoot || (root === null && !lane.answered))) {
        if (session?.laneId === laneId) stop(session!);
        const memory = memories.get(laneId!)!;
        if (lane.docRoot === docRoot && docRoot !== null) {
          // Only the code moved: the open document stays as it is, where the author left it.
          Object.assign(memory, freshCodeMemory());
          update(laneId!, nothingOfCode(root));
        } else {
          memories.set(laneId!, freshMemory());
          update(laneId!, nothingRead(root, docRoot));
        }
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

    /** Resolves once the document is on screen, could not be read or another one was asked for and read. */
    async openDoc(path: string): Promise<void> {
      const lane = onScreen && state.lanes[onScreen.laneId];
      const entry = lane?.docs.find((doc) => doc.path === path);
      if (!lane?.open || !entry || !session) return;
      lastClick.set(onScreen!.laneId, ++clicks);
      if (lane.loose || lane.looseProblem) update(onScreen!.laneId, { loose: null, looseProblem: null });
      const memory = memories.get(onScreen!.laneId)!;
      memory.docChosen = path;
      memory.docChanged.delete(path);
      if (lane.doc?.entry.path === path) {
        update(onScreen!.laneId, { doc: { ...lane.doc, chosen: true } });
        // What was on its way for it, if anything, was dropped when another one was asked for.
        if (isCurrent(lane, entry)) return;
      } else {
        update(onScreen!.laneId, {});
      }
      await readDoc(session, entry);
    },

    /**
     * Marks as reviewed the changes on screen now, and reads the list again; resolves once that read is done. If it
     * cannot be marked the list stays and the lane says so.
     */
    async mark(): Promise<void> {
      const s = session;
      const shown = s && state.lanes[s.laneId]?.changes;
      if (!s || !shown || state.lanes[s.laneId].whole) return;
      // Only the uncommitted files need a stamp: the base moves up to the commit shown, and that clears the rest.
      const files = [...shown.files, ...shown.documents].filter((file) => file.uncommitted).map(({ path, stamp }) => ({ path, stamp }));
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

    /** Switches the lane on screen between what is left to review and its whole branch. */
    toggleWhole() {
      const s = session;
      if (!s) return;
      // As when the lane came on screen: what is there is from before.
      s.answered = false;
      update(s.laneId, { whole: !state.lanes[s.laneId].whole });
      refresh(s);
    },

    scrolled(scrollTop: number) {
      const lane = onScreen && state.lanes[onScreen.laneId];
      if (!lane?.open || !lane.file || lane.file.scrollTop === scrollTop) return;
      update(onScreen!.laneId, { file: { ...lane.file, scrollTop } });
    },

    /** The user scrolled the open document of the lane on screen. */
    docScrolled(scrollTop: number, place: DocPlace | null = null) {
      const lane = onScreen && state.lanes[onScreen.laneId];
      if (!lane?.open || !lane.doc || lane.doc.scrollTop === scrollTop) return;
      update(onScreen!.laneId, { doc: { ...lane.doc, scrollTop, place } });
    },

    forget(laneId: string) {
      const { [laneId]: _, ...lanes } = state.lanes;
      const known = laneId in state.lanes;
      state = { lanes };
      memories.delete(laneId);
      lastClick.set(laneId, ++clicks);
      if (onScreen?.laneId === laneId) onScreen = null;
      sync();
      if (known) onChange(state);
    },
  };
}

# Kyra Plan 2 — Live Review Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** For any lane, show every change of its branch in whole files next to the `.md` where the work was decided, updating live and never moving what the author is reading.

**Architecture:** The Tauri backend gains a `review/` module (no Tauri imports) that reads git by running the installed `git`, reads documents from disk and watches files only while a review is open. Thin commands expose it. The UI gains `features/review/`: a controller with injected dependencies (the `createWorkspace` pattern) and Svelte components that only render it. The session daemon is untouched until Task 12.

**Tech Stack:** Rust, Tauri 2, `notify` 9; Svelte 5, TypeScript, `vitest`; `markdown-it` 15, `shiki` 4 (`shiki/core` + JavaScript regex engine), `mermaid` 12.

**Spec:** `docs/specs/2026-12-15-kyra-plan-2-review.md`. Section numbers below (§) refer to it.

**Tracking:** `odd/tasks/kyra-review.md` holds the requirements (`S#`), each task's status and commit, and the log. Task N here is `TN` there.

## Global Constraints

- macOS only. Kyra never writes in a repo: no `fetch`, no index refresh, no copied documents.
- File contents never reach Kyra's logs or error messages; paths may.
- UI copy, code and comments in English. Colors only from `platform/theme.ts`.
- CSP in `tauri.conf.json` stays as it is: no `unsafe-eval`, no WASM, no remote images.
- `docs/perf/ram-baseline.md`: cases 1 and 3 stay within the recorded value plus 15 %, measured without opening a review.
- Only `platform/tauri.ts` imports `@tauri-apps/api`. Rust commands run blocking work through the existing `blocking` helper in `commands/session.rs`.
- Rust tests create repos in `tempfile` directories with `git init -b main` and a local `user.name`/`user.email`, never touching the author's global config.
- Commits: conventional, no AI attribution. Local only, in small integrations: Tasks 1-4 on `FEATURE-Kyra_review`, then each task on its own branch from `main`, merged with `--no-ff` once its review and native review are closed. The trial `Kyra.app` is built from `main` after Task 9.
- Each commit is a reviewable slice: one complete piece of behaviour with its tests, which compiles and passes. Aim for about 400 changed lines, and go up to 800 rather than cut a piece in half. A larger task is several commits.
- Checks: `cargo test --workspace`; in `apps/desktop`: `pnpm vitest run` and `pnpm check`.

## Review Focus

1. **Kyra opened from Finder.** Its `PATH` lacks `/opt/homebrew/bin`; git must still be found. Task 2.
2. **The author's git config.** `color.ui=always`, `diff.noprefix`, an external diff or a textconv must not break or change the result. Task 2.
3. **A hidden terminal.** In "One at a time" the terminal has size 0; the PTY must not be resized to it, or the agent redraws garbage. Task 6.
4. **A build running.** Thousands of writes in `target/` or `node_modules/` must not trigger git reads. Task 4.
5. **Odd paths.** Names with spaces, accents or newlines must work, and a symlink or `..` must never show a file outside the checkout. Tasks 2, 3 and 7.

## File Structure

```
crates/kyra-gitdir/src/lib.rs            git layout read from .git files: git_place (moved), checkout, worktrees
apps/desktop/src-tauri/src/
  store.rs                               atomic 0600 JSON files (extracted from preferences.rs)
  review/
    mod.rs                               re-exports
    git.rs                               finds and runs git, with safe flags and a timeout
    changes.rs                           base commit and changed-file list
    file.rs                              one file as whole-file diff lines
    docs.rs                              document list, pairing of both checkouts, baselines
    watch.rs                             debounced watcher
  worktree_memory.rs                     known worktrees and per-lane choices
  lost.rs                                lost sessions accumulated by the app
  commands/review.rs                     commands over all of the above
apps/desktop/src/lib/
  platform/review.ts                     wire types of the review commands
  platform/preferences.ts                shared preferences with partial updates
  features/review/
    review.ts                            controller: per-lane review state
    window.ts                            virtual rows and change jumps
    highlight.ts                         lazy shiki
    markdown.ts                          markdown to blocks, changed-block detection
    mermaid.ts                           lazy mermaid
    follow.ts                            which worktree a lane reviews
    layout.ts                            effective layout and sizes
    ReviewArea.svelte  FileList.svelte  CodePane.svelte  DocPane.svelte  WorktreePicker.svelte
  features/settings/SettingsDialog.svelte
```

---

### Task 1: `kyra-gitdir` — checkouts and worktrees without running git

**Files:**
- Create: `crates/kyra-gitdir/Cargo.toml`, `crates/kyra-gitdir/src/lib.rs`, `crates/kyra-gitdir/tests/worktrees.rs`
- Modify: `crates/kyra-sessiond/src/place/git.rs` (its content moves to the crate; the file becomes `pub use kyra_gitdir::{git_place, …}`), `crates/kyra-sessiond/Cargo.toml`, `apps/desktop/src-tauri/Cargo.toml`

**Interfaces:**
- Produces (all `#[derive(Serialize, Debug, Clone, PartialEq)] #[serde(rename_all = "camelCase")]`):

```rust
pub struct Checkout {
    pub root: PathBuf,
    /// The linked worktree's name, as `GitPlace.worktree`; `None` for the main checkout.
    pub name: Option<String>,
    pub branch: Option<String>,
    pub detached: Option<String>,
    /// Latest mtime of this checkout's `index` and `logs/HEAD`, ms since the epoch; 0 when neither exists.
    pub activity_ms: u64,
    #[serde(skip)] pub git_dir: PathBuf,
}
pub struct Repo {
    pub main_root: PathBuf,
    /// The checkout `folder` is in.
    pub current: Checkout,
    /// Main checkout first, then linked worktrees by `activity_ms`, newest first.
    pub checkouts: Vec<Checkout>,
    #[serde(skip)] pub common_dir: PathBuf,
}
pub fn repo_at(folder: &Path) -> Option<Repo>;
```

- [ ] **Step 1:** Move `place/git.rs` into the crate unchanged and re-export it. Run `cargo test -p kyra-sessiond`. Expected: the existing `git_place` tests pass without edits.
- [ ] **Step 2: Write the failing tests** in `tests/worktrees.rs`, with real `git worktree add`:

```rust
fn the_main_checkout_lists_itself_first_then_worktrees_by_activity()
  // two worktrees, commit in "b" last: names == [None, Some("b"), Some("a")]; current.root == main
fn from_a_subfolder_of_a_worktree_current_is_that_worktree()
  // repo_at(wt.join("src/deep")): current.name == Some("a"), main_root == main
fn a_worktree_whose_folder_was_deleted_is_not_listed()   // rm -rf the folder, no prune
fn outside_a_repo_is_none()
fn paths_are_canonical_so_the_same_checkout_compares_equal()  // reached through a symlink
```

- [ ] **Step 3:** Run `cargo test -p kyra-gitdir`. Expected: FAIL, `repo_at` not found.
- [ ] **Step 4:** Implement `repo_at` from `<common>/worktrees/*/{gitdir,HEAD}`. It runs every 5 s, so it must not start a process.
- [ ] **Step 5:** Run `cargo test --workspace`. Expected: PASS.
- [ ] **Step 6: Commit** `feat(gitdir): list a repo's checkouts from its git files`

### Task 2: Git runner and the list of changes

**Files:**
- Create: `apps/desktop/src-tauri/src/review/{mod,git,changes}.rs`, `apps/desktop/src-tauri/tests/review_changes.rs`, `apps/desktop/src-tauri/tests/common/repo.rs`
- Modify: `apps/desktop/src-tauri/src/lib.rs` (`pub mod review;`)

**Interfaces:**
- Produces:

```rust
pub struct Git { /* binary path, timeout */ }
impl Git {
    /// First that exists: `/opt/homebrew/bin/git`, `/usr/local/bin/git`, `/usr/bin/git`.
    pub fn locate() -> Result<Git>;
    pub fn new(bin: PathBuf, timeout: Duration) -> Git;          // locate() uses 10 s
    /// stdout of a successful run in `dir`; the error names the subcommand and exit code, never output.
    pub fn run(&self, dir: &Path, args: &[&str]) -> Result<Vec<u8>>;
    /// `run` with stdin, accepting the listed exit codes as success.
    pub fn run_with(&self, dir: &Path, args: &[&str], stdin: &[u8], ok: &[i32]) -> Result<Vec<u8>>;
}

#[serde(rename_all = "camelCase")]
pub struct Base { pub commit: String, /** `None`: only uncommitted changes are shown. */ pub label: Option<String> }
#[serde(rename_all = "lowercase")]
pub enum ChangeKind { Added, Modified, Deleted, Renamed }
#[serde(rename_all = "camelCase")]
pub struct ChangedFile {
    pub path: String, pub old_path: Option<String>, pub kind: ChangeKind, pub uncommitted: bool,
    /// `None` for a binary, or an untracked file over 2 MB.
    pub added: Option<u32>, pub removed: Option<u32>,
    /// Changes whenever the file on disk does: "<mtime ns>:<size>", or "gone".
    pub stamp: String,
}
pub struct Changes { pub base: Base, pub files: Vec<ChangedFile> }   // files sorted by path
pub fn base(git: &Git, root: &Path) -> Result<Base>;
pub fn changes(git: &Git, root: &Path) -> Result<Changes>;
```

Every run sets `GIT_OPTIONAL_LOCKS=0`, `GIT_TERMINAL_PROMPT=0`, `LC_ALL=C` and starts with `--no-optional-locks --no-pager -c core.fsmonitor=false -c color.ui=false`. Every diff adds `--no-ext-diff --no-textconv --no-color --no-relative --submodule=short -M`. Lists use `-z`. Past the timeout the child is killed and reaped.

Base rules (§5.3): `origin/HEAD`'s target, else the first existing of `origin/main`, `origin/master`, `main`, `master`; the commit is `merge-base HEAD <ref>`. The label is `None`, and the commit `HEAD`, when there is no such ref, no merge base, or the ref is the local branch being reviewed. With no commits yet the commit is the empty tree.

- [ ] **Step 1: Write the failing tests** (`repo.rs` gives a `TestRepo` with `write`, `commit`, `git`, `with_origin`, `worktree`):

```rust
fn a_branch_lists_its_commits_and_its_loose_changes_apart()
  // committed a.ts, loose edit in b.ts, untracked c.ts → uncommitted: a=false, b=true, c=true; c.kind == Added
fn a_file_with_commits_and_loose_changes_is_listed_once_as_uncommitted()  // counts are against the base
fn deleted_and_renamed_files_keep_their_kind_and_old_path()
fn a_binary_has_no_counts()
fn origin_head_wins_over_main()              // origin/HEAD → origin/001: label == Some("origin/001")
fn without_a_remote_a_branch_compares_with_local_main()   // label == Some("main")
fn on_main_without_a_remote_only_loose_changes_are_listed()  // label == None
fn a_repo_without_commits_lists_its_files()
fn names_with_spaces_accents_and_newlines_survive()   // "año nuevo.md", "a\nb.txt"
fn a_hostile_git_config_changes_nothing()
  // repo config: color.ui=always, diff.noprefix=true, diff.external=/usr/bin/false, *.ts textconv=/usr/bin/false
fn reading_changes_leaves_the_index_untouched_and_no_lock()
  // touch a tracked file, then compare index bytes and mtime before/after; index.lock absent
fn git_is_found_without_homebrew_in_path()   // unit test of locate's candidate order over a fake root
fn a_run_past_its_timeout_fails_and_leaves_no_child()     // bin = script with `sleep 30`, timeout 200 ms
```

- [ ] **Step 2:** Run `cargo test -p kyra-desktop --test review_changes`. Expected: FAIL to compile.
- [ ] **Step 3:** Implement. Counts and kinds come from `diff --raw --numstat -z <commit>`, untracked files from `ls-files -o --exclude-standard -z` (skip entries ending in `/`), the uncommitted set from `status --porcelain=v2 -z --untracked-files=all`.
- [ ] **Step 4:** Run it again. Expected: PASS.
- [ ] **Step 5: Commit** `feat(review): list a branch's changes with the installed git`

### Task 3: One file, whole, with its changes

**Files:**
- Create: `apps/desktop/src-tauri/src/review/file.rs`, `apps/desktop/src-tauri/tests/review_file.rs`

**Interfaces:**
- Consumes: `Git`, `ChangedFile`, `Base`.
- Produces:

```rust
pub const WHOLE_FILE_LIMIT: u64 = 2_097_152;
#[serde(rename_all = "lowercase")]
pub enum LineKind { Same, Add, Del, /** Unshown lines between two parts. */ Gap }
pub struct Line { pub kind: LineKind, pub old: Option<u32>, pub new: Option<u32>, pub text: String }
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum FileView { Text { lines: Vec<Line>, /** Only changes and context. */ partial: bool }, Binary, Gone }
pub fn file_view(git: &Git, root: &Path, base: &str, path: &str, old_path: Option<&str>) -> Result<FileView>;
/// `path` under `root`; refuses absolute paths and any `..`.
pub fn inside(root: &Path, path: &str) -> Result<PathBuf>;
```

- [ ] **Step 1: Write the failing tests:**

```rust
fn the_whole_file_comes_back_with_removed_lines_in_place()
  // base "a\nb\nc\n", disk "a\nB\nc\n" → Same(1,1,a) Del(2,-,b) Add(-,2,B) Same(3,3,c), partial == false
fn an_untracked_file_is_all_added()
fn a_deleted_file_is_all_removed()
fn a_renamed_and_edited_file_shows_only_its_edit()
fn a_file_over_the_limit_is_partial_with_a_gap_between_changes()
fn a_binary_is_binary()                       // NUL byte, tracked and untracked
fn a_mode_only_change_shows_the_file_unchanged()
fn a_file_that_vanished_and_is_not_in_the_base_is_gone()
fn crlf_and_a_missing_final_newline_do_not_invent_changes()
fn a_path_outside_the_checkout_is_refused()   // "../x", "/etc/hosts"
fn a_symlink_shows_its_target_path_not_the_file_behind_it()
```

- [ ] **Step 2:** Run `cargo test -p kyra-desktop --test review_file`. Expected: FAIL to compile.
- [ ] **Step 3:** Implement with `diff -U1000000 <base> -- <old> <path>`, or `-U3` when the disk or base size exceeds the limit; parse only after the first `@@`. Non-UTF-8 text is shown lossily.
- [ ] **Step 4:** Run it again. Expected: PASS.
- [ ] **Step 5: Commit** `feat(review): read one file as a whole-file diff`

### Task 4: Watcher and review commands

**Files:**
- Create: `apps/desktop/src-tauri/src/review/watch.rs`, `apps/desktop/src-tauri/src/commands/review.rs`, `apps/desktop/src-tauri/tests/review_watch.rs`, `apps/desktop/src/lib/platform/review.ts`
- Modify: `commands/mod.rs`, `lib.rs` (register, manage `ReviewState`), `Cargo.toml` (`notify = "9"`), `platform/tauri.ts`

**Interfaces:**
- Produces, Rust:

```rust
pub struct ReviewWatcher;                     // dropping it stops watching
impl ReviewWatcher {
    pub fn start(git: Git, repo: &Repo, on_change: impl Fn() + Send + 'static) -> Result<ReviewWatcher>;
}
// Commands. `review_watch` replaces any earlier watch; the channel carries `()`.
review_repos(folders: Vec<String>) -> Vec<Option<Repo>>
review_changes(root: String) -> Changes
review_file(root: String, base: String, path: String, old_path: Option<String>) -> FileView
review_watch(root: String, channel: Channel<()>) -> ()
review_unwatch() -> ()
```

- Produces, TypeScript (`platform/review.ts`): `Checkout`, `Repo`, `Base`, `ChangedFile`, `Changes`, `Line`, `FileView` mirroring the Rust shapes in camelCase, and in `platform/tauri.ts` the wrappers `reviewRepos`, `reviewChanges`, `reviewFile`, `reviewWatch(root, onChange)`, `reviewUnwatch`.

Watched: the checkout recursively; the worktree's own git dir when it lies outside the checkout; the common dir's `refs` and `packed-refs`; and `odd/` and `docs/` of the main checkout. Inside any git dir only `HEAD`, `index`, `packed-refs`, `MERGE_HEAD` and `refs/**` count, and never `*.lock`. Debounce: 300 ms after the last event, at most 2 s after the first. A rescan event always counts.

- [ ] **Step 1: Write the failing tests** (each waits on a channel with a 5 s deadline; "silent" means nothing for 1.5 s):

```rust
fn an_edit_a_new_file_and_a_commit_each_notify()
fn a_burst_of_writes_notifies_once_or_twice_not_per_file()     // 500 files in one loop: 1..=3 calls
fn writes_in_an_ignored_folder_are_silent()                    // target/ in .gitignore
fn an_ignored_odd_document_notifies_in_both_checkouts()        // odd/ in .gitignore, worktree and main
fn odd_created_after_the_watch_began_notifies()
fn reading_changes_does_not_notify()                           // no loop: run changes() while watching
fn a_dropped_watcher_is_silent()
```

- [ ] **Step 2:** Run `cargo test -p kyra-desktop --test review_watch`. Expected: FAIL to compile.
- [ ] **Step 3:** Implement. Filter each batch with one `check-ignore -z --stdin` (exit 1 means none ignored), keeping `odd/` and `docs/`.
- [ ] **Step 4:** Add the commands and wrappers. In `platform/tauri.test.ts`, assert each wrapper's command name and arguments as the file already does.
- [ ] **Step 5:** Run `cargo test -p kyra-desktop` and, in `apps/desktop`, `pnpm vitest run`. Expected: PASS.
- [ ] **Step 6: Commit** `feat(review): watch a checkout and expose the review commands`

### Task 5: Review controller

**Files:**
- Create: `apps/desktop/src/lib/features/review/review.ts`, `review.test.ts`, `window.ts`, `window.test.ts`

**Interfaces:**
- Consumes: Task 4 types.
- Produces:

```ts
export type OpenFile = { file: ChangedFile; view: FileView; /** No longer among the changes. */ stale: boolean; scrollTop: number };
export type LaneReview = {
  open: boolean; root: string | null; changes: Changes | null;
  file: OpenFile | null; /** Paths changed since they were last opened. */ unseen: string[];
  problem: string | null; loading: boolean;
};
export type ReviewBackend = {
  changes(root: string): Promise<Changes>;
  file(root: string, base: string, path: string, oldPath: string | null): Promise<FileView>;
  watch(root: string, onChange: () => void): Promise<void>;
  unwatch(): Promise<void>;
};
export function createReview(backend: ReviewBackend, onChange: (state: ReviewState) => void): {
  state(): ReviewState;                              // { lanes: Record<string, LaneReview> }
  toggle(laneId: string): void;
  /** The lane on screen and the checkout it reviews; null root: not a git repository. */
  show(laneId: string | null, root: string | null): void;
  visible(isVisible: boolean): void;
  openFile(path: string): Promise<void>;
  scrolled(scrollTop: number): void;
  forget(laneId: string): void;
};
// window.ts
export const ROW_PX = 18;
export function visibleRows(total: number, scrollTop: number, height: number, overscan?: number): { from: number; to: number };
export function changeStarts(lines: Line[]): number[];       // first row of each run of add/del
export function nextChange(starts: number[], row: number): number | null;
export function previousChange(starts: number[], row: number): number | null;
export function keepPlace(before: Line[], after: Line[], scrollTop: number): number;
```

`keepPlace` keeps the first visible line where it was: it finds the `after` row holding the same text nearest to the old row's `new` number and preserves the sub-row offset.

- [ ] **Step 1: Write the failing tests** with a fake backend whose promises the test resolves:

```ts
"opening reads the changes, opens the first file and starts watching"
"opening on a lane outside a repo shows 'Not a git repository' and reads nothing"
"a change while reading re-reads once more, never two reads at once"     // 5 notifications mid-read → 2 reads
"a change in another file marks it unseen and leaves the open file alone"
"a change in the open file replaces it and keeps the reading position"   // 10 lines inserted above: scrollTop += 180
"the open file stays, stale, when it no longer has changes"
"closing, hiding or switching lanes stops watching"
"coming back to a lane restores its file and position, then re-reads"
"a late answer for another lane or root is dropped"
"a failed read keeps the last content and sets a readable problem; the next good read clears it"
"forgetting a lane drops its review"
"the first file opens at its first change"
```

- [ ] **Step 2:** Run `pnpm vitest run src/lib/features/review`. Expected: FAIL, module not found.
- Also test: `"a commit that moves the base re-reads the open file though its stamp is the same"`, `"an open submodule is always read again"`, `"a change made before the watch began is seen: it reads once more when watch resolves"`, `"a watch that fails is tried again on its own"`, `"the old content stays on screen while the watch switches"`.
- [ ] **Step 3:** Implement. A file changed when `base.commit` or any field of its `ChangedFile` differs; `stamp` alone is not enough. In `commands/session.rs`, make the panic message of `blocking` fit review commands too (today: "daemon call panicked"). `problem` is `Could not read the changes. Kyra will try again when something changes.`; the cause is not shown.
- [ ] **Step 4:** Run it again. Expected: PASS.
- [ ] **Step 5: Commit** `feat(review): keep each lane's review state`

### Task 6: The review on screen (delivery 1)

**Files:**
- Create: `features/review/{ReviewArea,FileList,CodePane}.svelte`, `features/review/highlight.ts`, `highlight.test.ts`, `features/terminal/fit.ts`, `fit.test.ts`
- Modify: `features/workspace/Workspace.svelte`, `features/terminal/Terminal.svelte`, `src-tauri/src/menu.rs`, `src-tauri/tauri.conf.json` (1280×800), `platform/tauri.ts`, `package.json` (`shiki`)

**Interfaces:**
- Consumes: `createReview`, `visibleRows`, `nextChange`, `previousChange`.
- Produces: menu id and event `toggle-review` (`CmdOrCtrl+D`, item "Review" in a new "View" submenu), wrapper `onToggleReview`; `fitWhenVisible(size: { width: number; height: number }): boolean`; `tokenize(code: string, path: string): Promise<Token[][] | null>` with `Token = { text: string; color: string }`, null for an unknown language.

- [ ] **Step 1: Write the failing tests:**

```rust
fn exactly_one_review_item_is_bound_to_cmd_d_and_asks_the_frontend()     // as its siblings in menu.rs
```
```ts
"a hidden terminal is not fitted"            // 0×0, 0×300, 800×0 → false; 800×136 → true
"typescript, rust, python, svelte, json, yaml, sql, bash, go and markdown are tokenized per line"
"an unknown extension gives null"
"tokens of a line add up to that line"
```

- [ ] **Step 2:** Run both suites. Expected: FAIL.
- [ ] **Step 3:** Implement the menu item, `fitWhenVisible` (used in the `ResizeObserver` and the first fit) and `highlight.ts`: dynamic imports of `shiki/core`, `shiki/engine/javascript`, one theme and each language on first use. Token colors are Shiki's theme; every other color comes from the palette.
- [ ] **Step 4:** Build the components. The `Terminal` keeps its place in the DOM and only its grid area changes, so opening a review never remounts it. Copy: header `Changes vs <label>`, or `Uncommitted changes` with no label; groups `Uncommitted` and `Committed on this branch`; `Binary file`; `Large file: only the changes are shown`; `No changes`; `This file no longer has changes`. Removed lines show without syntax color. Previous/next change are buttons with `aria-label`s. The terminal strip is 136 px plus padding (8 rows). The document area stays empty.
- [ ] **Step 5:** Run `pnpm vitest run`, `pnpm check` and `cargo test -p kyra-desktop`. Expected: PASS, 0 errors.
- [ ] **Step 6:** Run `pnpm tauri dev` against a temporary `KYRA_HOME` on a scratch repo. Check: the review appears by itself with the first change; Cmd+D hides and shows it; typing still reaches the terminal meanwhile; an edit made from the terminal appears without moving the view; a 20,000-line file scrolls smoothly.
- [ ] **Step 7: Commit** `feat(review): show a branch's changes beside the terminal`

### Task 7: Documents from both checkouts

**Files:**
- Create: `apps/desktop/src-tauri/src/review/docs.rs`, `apps/desktop/src-tauri/tests/review_docs.rs`
- Modify: `commands/review.rs`, `platform/review.ts`, `platform/tauri.ts`

**Interfaces:**
- Consumes: `Git`, `Repo`, `Changes`, `inside`.
- Produces:

```rust
#[serde(rename_all = "lowercase")] pub enum DocSource { Worktree, Main }
#[serde(rename_all = "camelCase")]
pub struct DocEntry {
    pub path: String, pub old_path: Option<String>, pub source: DocSource,
    /// Names this branch or worktree, or shares its SOL number.
    pub matches: bool,
    /// ms since the epoch; `None` for a versioned document the branch did not touch.
    pub recent_ms: Option<u64>,
    pub not_in_main: bool, pub stamp: String,
}
#[serde(rename_all = "lowercase")] pub enum Against { Base, Main, Worktree, Opened }
pub struct DocView { pub text: String, pub before: Option<String>, pub against: Option<Against> }
/// Text of every unversioned document when a lane's review first opened; at most 8 MiB per lane.
#[derive(Default)] pub struct Baselines;
pub fn docs(git: &Git, repo: &Repo, changes: &Changes) -> Result<Vec<DocEntry>>;   // best default first
/// `old_path`: a renamed document compares with its old text instead of showing as all new.
pub fn doc_view(git: &Git, repo: &Repo, base: &str, entry_path: &str, old_path: Option<&str>, source: DocSource, opened: Option<&str>) -> Result<DocView>;
pub fn sol_numbers(text: &str) -> BTreeSet<String>;
// Commands: review_docs(lane_id, root) -> Vec<DocEntry>; review_doc(lane_id, root, base, path, old_path, source) -> DocView;
//           review_forget(lane_id)
```

Rules (§5.4):
- A refresh lists the changes once: `review_docs` reuses the list `review_changes` just made instead of making another.
- Documents are read through `read_disk` in `file.rs` (made visible to the module), because `inside` does not stop a linked parent folder.
- Paths are paired in composed Unicode form: git gives `diseño.md` composed and the disk may hold it apart.
- Sources are `**/*.md` under `odd/` and `docs/` of both checkouts (no hidden folders, no `node_modules`, no symlinks, at most 2,000), plus changed `.md` files.
- A versioned document is read only from the reviewed checkout. An unversioned one is paired by relative path: equal contents give one `Main` entry; different contents give the newest.
- `not_in_main`: git ignores it in the worktree, and main lacks it or holds an older, different copy.
- `sol_numbers` takes the 3–5 digit groups that directly follow `sol`, case-insensitive: `qa-sol-3810-8010-2899` gives three.
- Names match as whole words in the first 15 lines. The base branch's own name never matches.
- Order: matching first, then `recent_ms` descending, then `None` by path.

- [ ] **Step 1: Write the failing tests:**

```rust
fn ignored_documents_are_found_in_both_checkouts()
fn two_equal_copies_are_one_entry_and_different_ones_show_the_newest()
fn a_worktree_document_missing_or_older_in_main_is_marked_not_in_main()
fn a_versioned_document_is_never_marked_not_in_main()
fn the_document_sharing_the_sol_number_comes_first_even_if_older()
  // worktree "sol-8000-sso-lookup" ↔ "odd/tasks/sol-8000-sso-user-lookup.md"
fn the_document_naming_the_branch_in_its_header_matches()      // line 2 yes, line 16 no
fn sol_807_does_not_match_sol_8073()
fn on_the_base_branch_nothing_matches_by_branch_name()
fn a_new_worktrees_fresh_mtimes_do_not_make_versioned_docs_recent()
fn a_versioned_doc_compares_with_the_base_and_an_ignored_one_with_its_other_copy()
fn without_another_copy_it_compares_with_the_text_seen_at_first_open()
fn a_document_born_after_the_first_open_is_all_new()           // before == Some("")
fn a_document_path_outside_the_checkout_is_refused()
fn a_renamed_document_compares_with_its_old_text()
fn a_document_under_a_linked_folder_is_not_read()
fn an_accented_document_is_paired_in_both_unicode_forms()
```

- [ ] **Step 2:** Run `cargo test -p kyra-desktop --test review_docs`. Expected: FAIL to compile.
- [ ] **Step 3:** Implement the module, then the commands and wrappers (`reviewDocs`, `reviewDoc`, `reviewForget`).
- [ ] **Step 4:** Run `cargo test -p kyra-desktop` and `pnpm vitest run`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(review): find a lane's documents in both checkouts`

### Task 8: Documents on screen (delivery 2)

**Files:**
- Create: `features/review/markdown.ts`, `markdown.test.ts`, `mermaid.ts`, `DocPane.svelte`
- Modify: `review.ts` and its test, `ReviewArea.svelte`, `commands/review.rs` (`open_url`), `package.json` (`markdown-it`, `mermaid`)

**Interfaces:**
- Produces:

```ts
export type Block = { html: string; changed: boolean; /** Source of a mermaid fence. */ mermaid: string | null };
export function renderBlocks(text: string, before: string | null): Block[];
export type Link = { kind: "web"; url: string } | { kind: "doc"; path: string } | { kind: "none" };
export function linkTarget(href: string, fromPath: string, docs: string[]): Link;
export function renderMermaid(id: string, source: string): Promise<{ svg: string } | { error: string }>;
```

- `LaneReview` gains `docs: DocEntry[]`, `doc: { entry: DocEntry; view: DocView; scrollTop: number; chosen: boolean } | null`, `unseenDocs: string[]`; `ReviewBackend` gains `docs` and `doc`; the controller gains `openDoc(path)`.
- **Decided in T6 (author, L34–L36):** with nothing to show, the terminal keeps all the space; the review appears by itself and Cmd+D hides or shows it. `hasCode` (`files.ts`) is the only rule for that. Carried from T6: while git's first answer is slow, Cmd+D shows nothing (`space.ts:61`), and after a `cd` to another checkout the old files stay without a sign; show a pending notice for both. **Ask the author before starting:** does the review also appear when there is a `.md` to read but no code has changed?
- **Local images (author, L47):** `review_image(lane_id, root, source, doc_path, href)` resolves `href` from the document's folder and reads it through `inside` and `read_disk`, so nothing outside that document's own root and nothing behind a link is read. PNG, JPEG, GIF, WebP and SVG, recognised by content and not by name, up to 5 MB each; shown only through `<img>`, where an SVG runs no script and loads nothing. Read when it nears the screen, and its space is kept so the text does not jump. The CSP opens `img-src` only as far as this needs; scripts stay as they are.
- `open_url(url: String)` accepts only `http`/`https` and runs `/usr/bin/open`.

A block is one top-level markdown-it token group, cut by `token.map`; each list item and table row is compared on its own. It is changed when its source text is not among `before`'s blocks, counted with repetition. With `before == null` nothing is changed.

- [ ] **Step 1: Write the failing tests:**

```ts
"html and scripts come out as text"              // "<img src=x onerror=alert(1)><script>": no element in the output
"a javascript: link has no target"
"a remote image becomes its alt text"            // http(s), //host, data: and file: never reach an <img>
"an image stored beside the document is shown"   // relative to the document, inside its own checkout or Apu folder
"an image that is missing, too big or outside becomes its alt text"
"tables, task lists, fences and headings render" // "- [x] done" shows a checked, disabled box
"only the edited list item is marked changed"
"a repeated paragraph added once marks one block"
"a mermaid fence is a block with its source"
"a relative .md link resolves inside the list, others do nothing"
// review.ts
"the first document listed opens by default; a chosen one stays when another becomes first"
"a default document gives way only when nothing is being read: it is marked unseen instead"
"the open document updates in place and keeps its position"
"no matching document shows 'Latest in this repo, may belong to another lane'"
```

- [ ] **Step 2:** Run `pnpm vitest run src/lib/features/review`. Expected: FAIL.
- [ ] **Step 3:** Implement with `new MarkdownIt({ html: false, linkify: true })`; mermaid by dynamic import with `startOnLoad: false, securityLevel: "strict"`. Intercept every click on a link and route it by `linkTarget`.
- [ ] **Step 4:** Build `DocPane`: document picker, source (`worktree` or `main checkout`), the marks `Not in main checkout yet` and the no-match notice, and `No documents in odd/ or docs/`. A failed diagram shows its source and error.
- [ ] **Step 5:** Run all three checks. Expected: PASS.
- [ ] **Step 6:** In a release build (`pnpm tauri build --debug`, so the production CSP applies), open a document with a Mermaid diagram. Expected: it draws, with no CSP error in the console.
- [ ] **Step 7: Commit** `feat(review): render the flow's documents beside the code`

### Task 9: Reviewing the right worktree (delivery 3)

**Files:**
- Create: `src-tauri/src/store.rs`, `src-tauri/src/worktree_memory.rs`, `features/review/follow.ts`, `follow.test.ts`, `WorktreePicker.svelte`
- Modify: `commands/preferences.rs` (use `store`), `commands/review.rs`, `Workspace.svelte`, `review.ts`, `lanes/LaneList.svelte`

**Interfaces:**
- Produces, Rust: `store::read<T: DeserializeOwned + Default>(dir, file) -> T`, `store::write<T: Serialize>(dir, file, &T) -> Result<()>` (the current preferences behaviour: 0600, fsync, rename); commands `worktree_memory_load`, `worktree_memory_save`.
- Produces, TypeScript:

```ts
export type Choice = { root: string; by: "author" | "kyra" };
export type WorktreeMemory = {
  known: Record<string, string[]>;                       // mainRoot → worktree roots
  choices: Record<string, Record<string, Choice>>;       // laneId → mainRoot → choice
};
export type FollowLane = { id: string; repo: Repo; hasAgent: boolean };   // foreground is claude or codex
export type FollowPlan = {
  memory: WorktreeMemory;
  follow: { laneId: string; root: string }[];
  ask: { mainRoot: string; roots: string[] }[];
  removed: { laneId: string; root: string }[];
};
export function planFollow(lanes: FollowLane[], memory: WorktreeMemory): FollowPlan;
export function reviewedRoot(lane: FollowLane, memory: WorktreeMemory): string;
export function choose(memory: WorktreeMemory, laneId: string, mainRoot: string, root: string | null): WorktreeMemory;
```

- `LaneReview` gains `offered: Checkout | null`; the controller gains `offer(laneId, checkout)`, `acceptOffer()`.

- First, in `crates/kyra-gitdir` (with tests that ignore the global git config): worktree links written as relative paths (`worktree.useRelativePaths=true`) are resolved against their git dir; worktrees of a bare repo get their `Repo`; an inner `.git` without a readable `HEAD` is not a checkout. The session service uses this crate, so its own suite must stay green.

- [ ] **Step 1: Write the failing tests**, one per rule of §5.2:

```ts
"the first sight of a repo only takes note"
"one new worktree and one agent lane: the lane follows it"
"two agent lanes: nobody moves, it asks"
"two worktrees at once: it asks"
"no agent lane: nobody moves, and the worktree becomes known"
"a lane already reviewing a linked worktree does not move"
"a lane whose author chose the main checkout does not move"
"a deleted worktree drops the choice and reports it"
"a choice applies only in its repo and comes back with it"
"choosing null clears both the author's choice and the follow"
"forgetting a lane drops its choices"
// review.ts
"a follow while the review is closed or empty switches at once"
"a follow while something is on screen is offered, not applied"
"accepting the offer switches"
```
```rust
fn preferences_still_load_from_an_existing_file()      // existing preferences tests pass unchanged
fn a_damaged_memory_file_gives_an_empty_memory()
```

- [ ] **Step 2:** Run both suites. Expected: FAIL.
- [ ] **Step 3:** Implement. Run `planFollow` after each lane listing, with one `reviewRepos` call for all running lanes' folders; save the memory only when it changed. An exited or lost lane keeps its last folder and never follows.
- [ ] **Step 4:** Build the picker (newest first, new ones marked, `Follow terminal`) and the copy: offer `New worktree: <name>` with `Review it`; toast `New worktrees in <repo>. Choose which one each lane reviews.`; notice `Worktree <name> was removed. Reviewing <name or "main checkout">.`. `LaneList` adds `reviewing <name>` when it differs from the terminal's checkout.
- [ ] **Step 5:** Run all three checks. Expected: PASS.
- [ ] **Step 6: Commit** `feat(review): follow the worktree the agent creates`

### Task 10: Settings and "One at a time" (delivery 4)

**Files:**
- Create: `platform/preferences.ts`, `preferences.test.ts`, `features/review/layout.ts`, `layout.test.ts`, `features/settings/SettingsDialog.svelte`
- Modify: `commands/preferences.rs`, `menu.rs`, `quit/quit.ts` and its test, `ReviewArea.svelte`, `Workspace.svelte`

**Interfaces:**
- Produces:

```ts
export type Preferences = { confirmQuit: boolean; stopAgents: boolean; reviewLayout: "side-by-side" | "one-at-a-time";
  docsShare: number; terminalStripPx: number };          // defaults: true, true, "side-by-side", 0.45, 144
export function createPreferences(deps: { load(): Promise<Preferences>; save(p: Preferences): Promise<void> }): {
  get(): Promise<Preferences>; update(patch: Partial<Preferences>): Promise<Preferences>;   // updates run in order
};
export const NARROW_PX = 900;
export function effectiveLayout(preferred: Preferences["reviewLayout"], areaWidth: number): Preferences["reviewLayout"];
export function clampSizes(p: { docsShare: number; terminalStripPx: number }, areaHeight: number): typeof p;
```

- Menu id and event `open-settings`, `CmdOrCtrl+,`, item "Settings…" after About in the Kyra menu; wrapper `onOpenSettings`.

- [ ] **Step 1: Write the failing tests:**

```ts
"a quit choice keeps the review layout"                 // today quit saves only its own two fields
"two updates at once keep both"
"under 900 px the layout is one at a time without changing the preference"
"the strip never goes below 8 rows nor over half the area"
```
```rust
fn an_old_preferences_file_keeps_its_values_and_gains_the_defaults()
fn an_unknown_layout_keeps_the_other_fields()           // {"confirmQuit":false,"reviewLayout":"x"} → confirm_quit false
fn exactly_one_settings_item_is_bound_to_cmd_comma_and_asks_the_frontend()
```

- [ ] **Step 2:** Run both suites. Expected: FAIL.
- [ ] **Step 3:** Implement. Route `quit.ts` through `createPreferences`. Dividers are draggable and keyboard-operable (`role="separator"`, arrows), and save on release.
- [ ] **Step 4:** Build the dialog on the existing `dialog/keys.ts` pattern: `Review layout` (`Side by side`, `One at a time`), `Ask before quitting`, `Stop agents when quitting`. In "One at a time" a `Terminal / Code / Docs` switch sits above the area; hidden panes keep their state, and the terminal stays mounted.
- [ ] **Step 5:** Run all three checks. Expected: PASS.
- [ ] **Step 6: Commit** `feat(settings): choose the review layout and quit behaviour`

### Task 11: Lost sessions (delivery 5)

**Files:**
- Create: `src-tauri/src/lost.rs`, `src-tauri/tests/lost.rs`
- Modify: `commands/session.rs`, `lanes/lanes.ts`, `workspace/workspace.ts` and their tests, `Terminal.svelte`

**Interfaces:**
- Consumes: `store`, `kyra_home()`, `SessionInfo`.
- Produces: `lost::collect(kyra_home: &Path, config_dir: &Path, live: &[SessionId]) -> Result<Vec<SessionInfo>>`, `lost::dismiss(config_dir: &Path, id: &str) -> Result<()>`; commands `lost_sessions() -> Vec<SessionInfo>`, `lost_dismiss(id)`; lane event `{ kind: "lostListed"; sessions: SessionInfo[] }`.

- [ ] **Step 1: Write the failing tests:**

```rust
fn running_sessions_of_the_previous_list_are_lost_and_exited_ones_are_not()
fn a_session_the_daemon_still_has_is_not_lost()
fn they_survive_a_second_restart_that_replaces_the_previous_file()
fn a_dismissed_one_never_comes_back_while_the_previous_file_still_lists_it()
fn a_missing_or_damaged_file_gives_the_accumulated_list_without_error()
fn the_daemons_file_is_never_modified()
```
```ts
"lost sessions come back as lost lanes after the live ones are restored"
"a lane already lost by the automatic recovery is not duplicated"
"closing a lost lane dismisses it for good"
"a lost lane is never the one shown on start"
```

- [ ] **Step 2:** Run both suites. Expected: FAIL.
- [ ] **Step 3:** Implement. The accumulated list and the dismissed ids live in `lost.json` in the app's config folder. A lost lane never attaches; its pane reads `This terminal was lost when its session service stopped. Its screen was not saved.` and its folder.
- [ ] **Step 4:** Run all three checks. Expected: PASS.
- [ ] **Step 5: Commit** `feat(lanes): bring back lost sessions as grey lanes`

### Task 12: Plan 1 leftovers (delivery 6)

**Files:**
- Modify: `crates/kyra-sessiond/src/pty/mod.rs`, `apps/desktop/src-tauri/src/daemon/client.rs`, `apps/desktop/src-tauri/tests/revive.rs`

**Interfaces:**
- Produces: `fn sigkill_outcome(rc: c_int, error: io::Error) -> Result<()>`, with ESRCH as success; `fn was_reaped(wait: &io::Result<ExitStatus>) -> bool`, true for `Ok` and ECHILD only; `fn serving_pid(socket: &Path) -> Option<pid_t>` through `getsockopt(SOL_LOCAL, LOCAL_PEERPID)`.

- [ ] **Step 1: Write the failing tests:**

```rust
fn killing_a_process_that_just_ended_is_not_an_error()          // sigkill_outcome(-1, ESRCH) is Ok, EPERM is Err
fn a_failed_wait_leaves_the_child_killable()                    // was_reaped(Err(EINTR)) == false
fn a_start_that_lost_the_lock_to_the_same_service_reports_no_restart()   // on_respawn count == 0
fn a_restart_by_someone_else_is_still_reported()                // new serving pid, not ours: count == 1
```

- [ ] **Step 2:** Run `cargo test --workspace`. Expected: these four FAIL.
- [ ] **Step 3:** Implement. The client remembers the serving pid; `revive` calls `on_respawn` only when it changed, and `spawned_pid` is set only when the serving pid is the one it started.
- [ ] **Step 4:** Run `cargo test --workspace`. Expected: PASS.
- [ ] **Step 5: Commit** `fix(sessiond): settle the kill and restart leftovers of Plan 1`

### Task 13: Measure and try it by hand

**Files:**
- Modify: `docs/perf/ram-baseline.md`

- [ ] **Step 1:** Run every check from Global Constraints. Expected: all PASS.
- [ ] **Step 2:** Build the signed bundle. With the author, measure cases 1 and 3 (the review is on by itself since T6, L36; use a checkout without changes) with `scripts/measure-ram.sh`. Expected: at most 119 MB and 278 MB.
- [ ] **Step 3:** Measure and record the new cases "review on screen in `icarus-api`" and "the same, after hiding it with Cmd+D". They become the baseline.
- [ ] **Step 4:** Ask the author before installing in `/Applications` and before restarting the session service: the restart closes their terminals. Task 12's daemon half is live only after it.
- [ ] **Step 5:** The author's check (§7): open `claude` in a main checkout, let the agent create a worktree, and see the code and its decision without choosing anything.
- [ ] **Step 6: Commit** `docs(perf): record the RAM of an open review`

# Kyra Plan 2 — Live Review: Code and Decisions

**Status:** approved by the author (2026-12-15) · **Date:** 2026-12-15 · **Base:** step 2 of `2026-12-14-kyra-design.md` (§9)

What is marked **(author)** was decided by the author. What is marked **(designer)** is a proposal the author can correct.

## 1. Intent

The author works in the terminal and agents write almost everything. They want to see, as it happens, what changed in the
code and which decision it came from, to judge whether what was done is the best option:

- "to be guided by what was done in the code and where each decision came from" (L28).
- "that way I see the complete changes in the script and can judge whether what is done is the best" (2026-12-15).

Today Kyra shows the lanes and the terminal, but it does not read diffs or documents.

### How the author works

1. They open `claude` in the repo's main checkout.
2. The agent creates a worktree. From then on, everything the author reviews is in that worktree.
3. The workflow documents (`odd/`) are not sent to the repository. They may be written in the worktree, but they always
   have to be moved to the main checkout.

Measured on 2026-12-15: `icarus-api` has 22 worktrees, `simpli-2-router` has 12 and `agents_worker` has 6. In all three, git ignores
`odd/`, and almost all of their `.md` files are in the main checkout.

## 2. Goals, non-goals and anti-goals

**Goals**
1. See all the changes on a lane's branch, in the full file and with what changed highlighted.
2. See the workflow's `.md` alongside, rendered (Markdown and Mermaid).
3. Have both update on their own while the agent works.
4. Review the right worktree without having to look for it.
5. Choose between two layouts from Kyra's settings.
6. See the sessions that were lost as gray lanes.
7. Close the three minor pending items of the sessions process that Plan 1 left behind.

**Non-goals**
- Editing, accepting or rejecting changes. The agent is answered by typing in the terminal.
- Automatically linking each decision to its code (step 5 of design v1).
- Warning when two lanes touch the same file (step 4).
- Knowing which agent wrote what, or whether it is working (step 3, agent events).
- Copying documents between the worktree and the main checkout, running `git fetch`, or any other write to a repo.
- Comparing against a branch other than the main one (stacked branches).

**Anti-goals** (failure even if it works)
- The view jumps to another file, or loses its position, while the author is reading.
- The review comes out empty or shows another lane's work without saying so.
- Kyra gets in the way of the agent's `git`.
- The terminal stops receiving what is typed, or receives it altered.
- RAM goes up relative to the baseline even if the review is never opened.

## 3. Constraints

- Current stack: Tauri 2, Svelte 5, TypeScript and Rust. macOS only.
- Kyra is read-only on the repos.
- File contents never go into Kyra's logs.
- RAM budget: `docs/perf/ram-baseline.md`. Cases 1 and 3 cannot exceed the recorded value plus 15 %.
  They are measured on an unchanged checkout. What stays in memory after viewing the review and hiding it is measured and recorded separately; it does not
  justify a second web window **(designer)**.
- The UI is in English; identifiers and comments are too.
- Restarting the sessions process closes the author's terminals: ask before doing it.

## 4. Approaches

| Approach | Pros | Cons | Verdict |
|---|---|---|---|
| **The app uses the installed `git`** | Works only with the open review; the diffs match those in the terminal. | Launches short processes on every update. | **Chosen (author)** |
| The app uses a git library in Rust | Launches no processes. | Large dependency; may not honor git's configuration in the same way. | Rejected |
| The sessions process reads and watches | It would record changes while Kyra is closed. | Permanent RAM on an 8 GB Mac; updating it closes the terminals. | Rejected |

What happens while Kyra is closed is not lost: when the review is opened, it is compared again against the main branch.

## 5. Behavior

### 5.1 Opening the review and layouts

- The review **appears on its own** with the first change in the lane shown and goes away on its own one second after none
  remain. With no changes, the terminal is shown in full, as always **(author)**.
- **View → Review**, with Cmd+D, hides it or shows it again **(author)**. Once hidden, it does not reappear on its own even if new
  changes arrive. If there is nothing to show, Cmd+D gives a brief notice over the terminal, without cropping it
  **(designer)**.
- **Side by side** (default, **author**): code and `.md` next to each other; the terminal drops to a bottom strip.
- **One at a time** (optional, **author**): Terminal, Code and Docs take all the space in turns.
- Both layouts use the same panels. Switching from one to the other keeps the file, the document and the position.
- In both, the terminal is the same live session: it is not reconnected and does not lose its history.
- The review appearing or opening does not take focus away from the terminal **(designer)**.
- The review is hidden and shown **per lane**. When returning to a lane that had it in view, it appears as it was: same
  file, same document and same position. It lasts while Kyra is open **(designer)**.
- The dividers can be dragged and Kyra remembers their size. The terminal strip never goes below 8 rows
  **(designer)**.
- If the review area is narrower than 900 px, "One at a time" is used until there is room, without changing the
  preference. The initial window goes from 800×600 to 1280×800 **(designer)**.

```
┌ lanes ──────┬ Changes vs main ──── +42 ┬ kyra-foundation.md ───┐
│ ● kyra      │ Uncommitted              │ Log                   │
│   FIX-Close │   odd/…foundation.md  +1 │ L74 "I see an error…" │
│   claude    │ Committed on this branch │ Cause: …              │
│ ● icarus-api│ ▸ workspace.ts       +12 │ Fix: 4c5742b          │
│   main      ├──────────────────────────┤                       │
│ ○ router    │ 80 + /** A refused …     │                       │
│   lost      │ 81   async function kill │                       │
│             ├──────────────────────────┴───────────────────────┤
│             │ > also check Cmd+W pressed twice▌                 │
└─────────────┴──────────────────────────────────────────────────┘
```

### 5.2 Which worktree is reviewed

Each lane reviews one checkout. It is decided in this order:

1. The one the author chose by hand in the selector, even if it is the main checkout.
2. The worktree that Kyra followed on its own.
3. The checkout where the terminal is now (`live_cwd`).

**Following on its own (author).** While Kyra is visible, when it refreshes the list of lanes it also looks at the worktrees of the
repos that have lanes. It compares them against the ones it already knew, which it stores on disk:

- The first time it sees a repo it only takes note; it follows nothing.
- **One** new worktree appears and the repo has **only one** lane with an agent (`claude` or `codex` in the foreground): that
  lane follows it.
- There are several lanes with agents, or several worktrees appear at once: it does not guess. It shows a notice and marks the new ones
  in the selector.
- The lane already reviews a linked worktree, by any of the three ways: it does not move; the new one is only marked.
- The author chose a checkout by hand: it does not move; the new one is only marked.
- The review is open with a file or document on screen: it does not switch abruptly. It shows "New worktree: <name>"
  with a button to switch to it. If it is closed or empty, it switches on its own **(designer)**.
- The reviewed worktree is deleted: the lane goes back to the checkout where the terminal is and Kyra says so in the review.

**Selector.** It lists the repo's worktrees, those with the most recent activity first, with their name and branch. It includes the
main checkout. A "Follow terminal" option clears the manual choice and the following **(designer)**.

The choice and the following apply to the repo where they were made. If the terminal moves to another repo, the checkout
where it is gets reviewed; if it comes back, the choice is recovered **(designer)**.

The lane shows the worktree it reviews when that is not the same one where its terminal is. The choice is saved per session
and survives closing Kyra; it is deleted when the lane is removed.

Outside a repo, the review says "Not a git repository" and shows no changes.

### 5.3 Code

**What it is compared against (author: the whole branch).** From the point where the branch split from the main branch up to what is
on disk, including new files not yet added to git.

- The main branch is the one `origin/HEAD` indicates. If it does not exist, the first one found among `origin/main`,
  `origin/master`, `main` and `master`.
- The header says what it is compared against, for example "Changes vs origin/main".
- On the main branch itself, it is compared against its `origin` version. With no remote, only what is uncommitted is seen.
- If no main branch can be identified, only what is uncommitted is seen and the header says so.

**File list.** Two groups: "Uncommitted" on top and "Committed on this branch" below. A file with commits and with
uncommitted changes appears only once, on top. Each one shows lines added and removed relative to the main
branch, and whether it is new, deleted or renamed.

**File.** It is shown **in full**, with added lines in green and removed lines in red in place **(designer, based on
"the complete changes in the script")**. When opened, the view goes to the first change, and there are controls to jump
to the previous and the next change. It has syntax highlighting, which is loaded only when used **(designer)**.

- A deleted file is shown entirely in red.
- A binary says "Binary file" and is not shown.
- A file over 2 MB shows only the changes with their context, and says so.
- Long files are drawn in parts.

### 5.4 `.md` documents

**Where they come from.** They are read from disk, because git does not report ignored files:

- `odd/` and `docs/`, in the reviewed checkout **and** in the main checkout, whether or not git ignores them;
- plus any `.md` that changes on the branch.

**One document, one entry (designer).** If the same path exists in both checkouts, it is shown once, with the most
recently modified version. The entry says which checkout it comes from. If the document is ignored by git and the
worktree copy is missing from the main checkout or is newer and different, it carries the mark **"Not in main checkout yet"**. Kyra
copies nothing.

**Which one is opened (designer).** The main checkout holds the documents for all tasks, so the most recent one may
belong to another lane. Kyra looks for the one that corresponds, in this order:

1. Those that name the branch or the worktree in their first 15 lines, or share the SOL number with them
   (`sol-8000-sso-lookup` ↔ `odd/tasks/sol-8000-sso-user-lookup.md`). If there are several, the most recent.
2. If none corresponds, the most recent one in the repo, with the notice "Latest in this repo, may belong to another lane".

The author can choose another one, and the lane remembers that choice while Kyra is open. Measured on 2026-12-15: the
first lines mention the branch or worktree in 39 of 48 documents across the three repos.

**What counts as recent (designer).** Creating a worktree gives all of its files a new date. For that reason a document that
git versions only counts as recent if it changed on the branch. Ignored ones use their modification date, and two copies
with the same content count as one.

**What is highlighted.** In those that git versions, what changed against the main branch. In ignored ones there is no previous
version in git: if there is a copy in both checkouts, the difference between the two is highlighted; if not, what changed **since
the review of that lane was first opened**. That reference is kept in memory while Kyra is open, so
switching lanes or apps does not lose it. The highlighting is per block (paragraph, list
item, table), not per word.

**Render.** Markdown with tables, task lists, code blocks and Mermaid. Mermaid is loaded only if the document
uses it; an invalid diagram shows its text and the error. Embedded HTML is shown as text, never executed. Remote images are not
loaded. Web links open in the browser and links to another `.md` in the list open right there. The current
security policy (CSP) is not loosened for scripts.

### 5.5 Live updating

- Only with the review open and Kyra visible are the reviewed checkout and the document folders watched. When it is closed,
  hidden or the lane is switched, watching stops. When coming back, everything is read again.
- Tracked changes are grouped: there are never two git reads at once for the same review.
- Folders that git ignores (`node_modules`, `target`…) are ignored, except `odd/` and `docs/`.
- A commit, a branch switch or a rebase also counts.
- **The view never moves on its own.** If the open file changes, it is updated and keeps the reading position. If
  another one changes, it is marked in the list until it is opened. The same goes for documents.
- If the open file no longer has changes or disappears, it stays on screen with a notice until another is chosen.
- If git fails, the last thing that was read is kept, with an understandable message and without internal details.

**Coexistence with the agent.** Git runs without taking optional locks (`--no-optional-locks`), without external
diff tools (`--no-ext-diff`, `--no-textconv`), without prompting for input on the console and with a time limit.

### 5.6 Settings

**Kyra → Settings…** in the macOS menu bar, with Cmd+, **(author)**. It opens a dialog inside Kyra with:

- **Review layout:** "Side by side" (default) or "One at a time".
- **Ask before quitting** and **Stop agents when quitting:** the preferences that today are only saved from the Cmd+Q dialog.
  This way that notice can be turned back on **(designer)**.

Changes are applied and saved immediately, in the preferences file that already exists. An older file, without the new
fields, keeps its values.

### 5.7 Lost sessions (L48)

- When Kyra opens, the sessions in `sessions.prev.json` that were running and that the sessions process no longer has
  appear as gray "lost" lanes.
- They show the folder where they were opened, are read-only and are removed with ×. Their screen was not saved, and the lane
  says so.
- They stay until the author removes them, even if the sessions process restarts several times. Since that process
  replaces `sessions.prev.json` on every start, the app keeps its own accumulated list.
- Removing one is permanent: it does not come back when Kyra is reopened.
- They are read by the app, not by the sessions process, so that it does not have to be restarted.
- A session already shown as "lost" by automatic recovery is not duplicated.
- If the file is missing or corrupted, nothing appears and there is no error.

### 5.8 Plan 1 minor pending items (L73)

1. `kill_hard` logs an already finished process as an error (ESRCH).
2. A `wait()` with an error leaves `kill_hard` without effect.
3. `start_daemon` reports a restart even though its process lost the lock.

The first two are in the sessions process: they are installed when the author agrees to restart it.

## 6. Delivery order

Each delivery can be used on its own:

1. **Code:** "Side by side" review with the list, the full file and live updating. The document space
   stays empty.
2. **Documents:** reading in both checkouts, render and marks.
3. **Worktrees:** selector and following.
4. **Settings** and "One at a time".
5. **Lost sessions.**
6. **Minor pending items.**

## 7. How it is verified

- Tests with real temporary repos: branch with commits and loose changes, file not added, deleted, renamed,
  binary, no remote, `origin/HEAD` different from `main`, and a worktree with an ignored `odd/`.
- A test shows that reading a review does not modify git's index or leave locks.
- Tests of the worktree-following rules, one per case in §5.2.
- A test that a document with HTML and scripts executes nothing.
- Tests of which document is opened: match by branch, by SOL, several matches, none, and a newly
  created worktree with a versioned `docs/`.
- RAM: cases 1 and 3 are repeated with the new 1280×800 window, and a case "review open in `icarus-api`" is added that becomes a baseline.
- Manual test by the author with the installed app: `claude` in the main checkout, the agent creates a worktree, and the
  code and its decision are seen without choosing anything.

## 8. Left to the builder's judgment

- The file-watching, Markdown, Mermaid and highlighting libraries, within the RAM budget.
- The format of the messages between Rust and the UI, and the modules.
- The timings for grouping changes and for waiting on git.
- Where the app stores the worktree choices, the known worktrees and the list of lost sessions.
- The exact texts and the visual details, using the current palette.

//! Tells when what a review shows may have changed, while it is open: the files of its checkout, its commits and
//! branches, and the documents in `odd/` and `docs/`, also those of the main checkout.
//!
//! The thread that receives the file events only sorts them: each one counts, does not, or has to be asked to git
//! (is it ignored?). A second thread waits for a pause, asks git once for all of them, and notifies. Events keep
//! being taken in meanwhile, so none is lost while git or the listener works.
//!
//! What git ignores is remembered for a while, so a build costs one question and its files are then dropped as they
//! come. When in doubt (git fails, the Mac lost events) it notifies: a needless reading is cheaper than an old view.

use super::git::Git;
use anyhow::{Context, Result};
use kyra_gitdir::Repo;
use kyra_os::files::path_to_git;
use notify::event::{CreateKind, ModifyKind, RemoveKind};
use notify::{Config, Event, EventKind, EventKindMask, PathOp, RecommendedWatcher, Watcher};
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::mem;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{Builder, JoinHandle};
use std::time::{Duration, Instant};
use unicode_normalization::{is_nfc, UnicodeNormalization};

/// It notifies this long after the last event.
const QUIET: Duration = Duration::from_millis(300);
/// Or this long after the first one, if they do not stop.
const LONGEST: Duration = Duration::from_secs(2);
/// With this many paths to ask about, git is asked without waiting for the pause: it bounds the memory, and the sooner
/// an ignored folder is known, the sooner its events are dropped. Git compares each one with the whole index, so in a
/// very large repo many at once would pass its time limit.
const ASK_AT: usize = 200;
/// The most paths kept while git is busy. Past it the answer is taken to be "not ignored".
const MOST: usize = 20_000;
/// For how long git's answers are believed. What else could change them without an event here (the global ignore list,
/// the config, `info/exclude`) is noticed after it.
const BELIEVED: Duration = Duration::from_secs(10);
/// Whoever stops the watcher may wait for one question to git, so it gets less time than other runs.
const ASKING: Duration = Duration::from_secs(3);
/// At most one error of the file events is logged in this time.
const COMPLAINING: Duration = Duration::from_secs(60);
/// The folders of documents, which count even when git ignores them.
const DOCUMENTS: [&str; 2] = ["odd", "docs"];

/// Watches from `start` until it is dropped. Dropping it waits for its threads: after that nothing is notified. It
/// must not be dropped from `on_change`, and not on the UI's thread.
pub struct ReviewWatcher {
    events: Option<RecommendedWatcher>,
    inbox: Arc<Inbox>,
    worker: Option<JoinHandle<()>>,
}

impl ReviewWatcher {
    /// Watches `repo.current`. `on_change` runs on a thread of the watcher, one call at a time.
    pub fn start(
        git: Git,
        repo: &Repo,
        on_change: impl Fn() + Send + 'static,
    ) -> Result<ReviewWatcher> {
        let places = Places {
            root: repo.current.root.clone(),
            git_dir: repo.current.git_dir.clone(),
            common_dir: repo.common_dir.clone(),
            main_root: repo.main_root.clone(),
        };
        let root = places.root.clone();
        // One stream covers them all, and a folder inside another costs nothing. The main checkout is watched whole
        // because `odd/` and `docs/` may not exist yet; what else happens there is dropped as it comes.
        let watched = [
            &places.root,
            &places.git_dir,
            &places.common_dir,
            &places.main_root,
        ]
        .map(PathOp::watch_recursive);
        let inbox = Arc::new(Inbox {
            places,
            pending: Mutex::default(),
            changed: Condvar::new(),
        });
        let receiver = Arc::clone(&inbox);
        let mut events = RecommendedWatcher::new(
            move |event| receiver.take_in(event),
            // The default delivers events as they come. Grouping them made the Mac drop more of them in a burst.
            // Only changes: Linux also tells of every file opened, so a reading would start the next one, forever.
            Config::default().with_event_kinds(EventKindMask::CORE),
        )?;
        events
            .update_paths(watched.into())
            .map_err(notify::Error::from)
            .with_context(|| format!("could not watch {}", root.display()))?;
        let git = Git::new(git.bin().to_path_buf(), git.timeout().min(ASKING));
        let asked = Arc::clone(&inbox);
        let worker = Builder::new()
            .name("review-watch".into())
            .spawn(move || asked.work(&git, on_change))
            .context("could not start the watcher")?;
        Ok(ReviewWatcher {
            events: Some(events),
            inbox,
            worker: Some(worker),
        })
    }
}

impl Drop for ReviewWatcher {
    fn drop(&mut self) {
        self.inbox.pending().stopped = true;
        self.inbox.changed.notify_one();
        self.events = None;
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Verdict {
    Counts,
    Silent,
    /// It counts unless git ignores it.
    Ask,
}

/// The folders of the reviewed checkout, all canonical.
struct Places {
    root: PathBuf,
    git_dir: PathBuf,
    common_dir: PathBuf,
    main_root: PathBuf,
}

impl Places {
    fn judge(&self, path: &Path) -> Verdict {
        let counts = |yes| {
            if yes {
                Verdict::Counts
            } else {
                Verdict::Silent
            }
        };
        // From the inside out: a git dir is usually inside a checkout, and a worktree may be inside the main one.
        if let Ok(rest) = path.strip_prefix(&self.git_dir) {
            let own = ["HEAD", "index", "MERGE_HEAD"];
            return counts(
                own.iter().any(|name| rest == Path::new(name))
                    || is_shared_ref(rest)
                    || rest
                        .strip_prefix("modules")
                        .is_ok_and(|rest| moves_submodule(&self.git_dir.join("modules"), rest)),
            );
        }
        if let Ok(rest) = path.strip_prefix(&self.common_dir) {
            return counts(is_shared_ref(rest));
        }
        if let Ok(rest) = path.strip_prefix(&self.root) {
            return if rest.as_os_str().is_empty() || is_document(rest) {
                Verdict::Counts
            } else if rest == Path::new(".git") {
                Verdict::Silent
            } else {
                Verdict::Ask
            };
        }
        match path.strip_prefix(&self.main_root) {
            Ok(rest) if is_document(rest) => Verdict::Counts,
            Ok(rest) if is_among_documents(rest) => Verdict::Ask,
            _ => Verdict::Silent,
        }
    }

    /// The checkout whose git answers for `path`.
    fn checkout_of(&self, path: &Path) -> &Path {
        if path.starts_with(&self.root) {
            &self.root
        } else {
            &self.main_root
        }
    }
}

fn is_among_documents(rest: &Path) -> bool {
    DOCUMENTS.iter().any(|folder| rest.starts_with(folder))
}

/// Does `rest` count even when git ignores it? Not what tools leave next to the documents: packages, and what is in a
/// hidden folder. Of a hidden name itself nothing tells if it is a folder, so only a `.md` is taken for a document.
fn is_document(rest: &Path) -> bool {
    let is_hidden = |name: &OsStr| name.as_encoded_bytes().starts_with(b".");
    let is_markdown = rest.extension() == Some(OsStr::new("md"));
    is_among_documents(rest)
        && !rest.iter().any(|name| name == "node_modules")
        && !rest
            .parent()
            .is_some_and(|folder| folder.iter().any(is_hidden))
        && (is_markdown || !rest.file_name().is_some_and(is_hidden))
}

fn is_lock(path: &Path) -> bool {
    path.extension() == Some(OsStr::new("lock"))
}

/// What a git dir shares among the worktrees and a review depends on: the branches.
fn is_shared_ref(rest: &Path) -> bool {
    !is_lock(rest) && (rest == Path::new("packed-refs") || rest.starts_with("refs"))
}

/// Can it move the commit of a submodule, or of another repository inside the checkout? Its uncommitted work is not a
/// change of this one. `rest`, inside `dir`, goes through the name of the submodule, which may have several parts.
fn moves_submodule(dir: &Path, rest: &Path) -> bool {
    let refs = rest.iter().position(|part| part == "refs");
    if is_lock(rest) || !(refs.is_some() || rest.ends_with("HEAD") || rest.ends_with("packed-refs"))
    {
        return false;
    }
    // Not its reflog: `logs` at the top of a git dir, which is where `HEAD` is. Any other `logs` is part of a name, and
    // after `refs` it is always one of a branch. Few events get here, so looking at the disk is cheap.
    let before_refs = rest.iter().take(refs.unwrap_or(usize::MAX));
    let mut folder = dir.to_path_buf();
    for part in before_refs {
        if part == "logs" && folder.join("HEAD").is_file() {
            return false;
        }
        folder.push(part);
    }
    true
}

/// What git said it ignores, as absolute paths.
#[derive(Default)]
struct Ignored {
    /// Ignored themselves, not only what is in them now: then git never looks inside, so no exception can bring a file
    /// back. Git does not say it of a folder that holds a tracked file.
    folders: HashSet<PathBuf>,
    files: HashSet<PathBuf>,
    since: Option<Instant>,
}

impl Ignored {
    /// `replaced`: something else may be at `path` now, which has to be asked again.
    fn holds(&self, path: &Path, replaced: bool) -> bool {
        (!replaced && self.files.contains(path)) || self.holds_around(path)
    }

    fn holds_around(&self, path: &Path) -> bool {
        !self.folders.is_empty() && path.ancestors().skip(1).any(|a| self.folders.contains(a))
    }
}

/// What the events said of a path.
#[derive(Default, Clone, Copy)]
struct Said {
    removed_folder: bool,
    moved: bool,
}

/// How git is asked about a path.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    File,
    Folder,
    /// Git is told that it was a folder, as a rule like `target/` wants. It then also says "ignored" for `target/*`,
    /// whatever exceptions follow. The files that were in it have their own events, so nothing is lost, but nothing is
    /// learned from it either.
    RemovedFolder,
}

#[derive(Default)]
struct Pending {
    /// The first and the last event since the last time they were taken.
    span: Option<(Instant, Instant)>,
    /// One of them counts: there is nothing to ask.
    counts: bool,
    /// To ask about.
    unknown: HashMap<PathBuf, Said>,
    ignored: Ignored,
    complained: Option<Instant>,
    stopped: bool,
}

impl Pending {
    /// What to log about `error`, unless another one was logged a moment ago. It names paths, never what files hold.
    fn complaint(&mut self, now: Instant, error: &notify::Error) -> Option<String> {
        let recent = |at: Instant| now.duration_since(at) < COMPLAINING;
        if self.complained.is_some_and(recent) {
            return None;
        }
        self.complained = Some(now);
        Some(format!("kyra: some file events were lost: {error}"))
    }
}

/// Events taken to be told or asked about.
struct Batch {
    span: (Instant, Instant),
    counts: bool,
    unknown: HashMap<PathBuf, Said>,
    /// Their moment to be told has come.
    due: bool,
}

struct Inbox {
    places: Places,
    pending: Mutex<Pending>,
    changed: Condvar,
}

impl Inbox {
    fn pending(&self) -> MutexGuard<'_, Pending> {
        self.pending.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Runs on the thread of the events: no git and hardly any disk here, or the Mac drops events while it is busy.
    fn take_in(&self, event: notify::Result<Event>) {
        let now = Instant::now();
        let mut pending = self.pending();
        if pending
            .ignored
            .since
            .is_some_and(|since| now.duration_since(since) > BELIEVED)
        {
            pending.ignored = Ignored::default();
        }
        match event {
            // Events were lost: anything may have changed.
            Err(error) => {
                if let Some(complaint) = pending.complaint(now, &error) {
                    eprintln!("{complaint}");
                }
                self.add(&mut pending, now, None);
            }
            Ok(event) if event.need_rescan() => self.add(&mut pending, now, None),
            Ok(event) => {
                let said = Said {
                    removed_folder: event.kind == EventKind::Remove(RemoveKind::Folder),
                    moved: matches!(event.kind, EventKind::Modify(ModifyKind::Name(_))),
                };
                let replaced = said.removed_folder
                    || said.moved
                    || event.kind == EventKind::Create(CreateKind::Folder);
                for path in event.paths {
                    match self.places.judge(&path) {
                        Verdict::Counts => self.add(&mut pending, now, None),
                        Verdict::Ask if !pending.ignored.holds(&path, replaced) => {
                            self.add(&mut pending, now, Some((path, said)));
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    /// `unknown` is what to ask about; without it, the event counts.
    fn add(&self, pending: &mut Pending, now: Instant, unknown: Option<(PathBuf, Said)>) {
        let first = pending.span.map_or(now, |(first, _)| first);
        let opens = pending.span.is_none();
        pending.span = Some((first, now));
        match unknown {
            Some((path, said)) if !pending.counts && pending.unknown.len() < MOST => {
                let known = pending.unknown.entry(path).or_default();
                known.removed_folder |= said.removed_folder;
                known.moved |= said.moved;
            }
            _ => {
                pending.counts = true;
                pending.unknown = HashMap::new();
            }
        }
        // The worker knows when to look again by itself; waking it for every event would be a waste.
        if opens || pending.unknown.len() == ASK_AT {
            self.changed.notify_one();
        }
    }

    /// Waits for the next batch; `None` when the watcher was stopped.
    fn next(&self) -> Option<Batch> {
        let mut pending = self.pending();
        loop {
            if pending.stopped {
                return None;
            }
            let Some((first, last)) = pending.span else {
                pending = self
                    .changed
                    .wait(pending)
                    .unwrap_or_else(PoisonError::into_inner);
                continue;
            };
            let left = (last + QUIET)
                .min(first + LONGEST)
                .saturating_duration_since(Instant::now());
            if left.is_zero() || pending.unknown.len() >= ASK_AT {
                pending.span = None;
                return Some(Batch {
                    span: (first, last),
                    counts: mem::take(&mut pending.counts),
                    unknown: mem::take(&mut pending.unknown),
                    due: left.is_zero(),
                });
            }
            pending = self
                .changed
                .wait_timeout(pending, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    fn work(&self, git: &Git, on_change: impl Fn()) {
        while let Some(batch) = self.next() {
            if !batch.counts && !self.any_counts(git, &batch.unknown) {
                continue;
            }
            let mut pending = self.pending();
            if pending.stopped {
                return;
            }
            if !batch.due {
                // Known to count before its moment: it waits for it, with what came since.
                let last = pending.span.map_or(batch.span.1, |(_, last)| last);
                pending.span = Some((batch.span.0, last));
                pending.counts = true;
                pending.unknown = HashMap::new();
                continue;
            }
            // Any change may be one of an ignore list or of the index, which change what is ignored. An event dropped
            // until now is older than the reading this notification starts, so it is not lost.
            pending.ignored = Ignored::default();
            drop(pending);
            // Its panic is already in the log. It must not end this thread, or nothing would be told any more.
            let _ = catch_unwind(AssertUnwindSafe(&on_change));
        }
    }

    /// Is any of `unknown` a change?
    fn any_counts(&self, git: &Git, unknown: &HashMap<PathBuf, Said>) -> bool {
        let (root, main_root) = (&self.places.root, &self.places.main_root);
        // The main checkout only has something to ask about when a worktree is reviewed.
        let main_root = Some(main_root).filter(|main_root| *main_root != root);
        [root].into_iter().chain(main_root).any(|root| {
            self.not_ignored(git, root, unknown).map_or_else(
                |error| {
                    eprintln!("kyra: could not ask git what it ignores: {error:#}");
                    true
                },
                |found| !found.is_empty(),
            )
        })
    }

    /// Those of `unknown` that are a change in the checkout `root`, relative to it. Learns what git ignores on the way.
    /// None once the watcher is stopped: nobody waits for the answer.
    fn not_ignored<'a>(
        &self,
        git: &Git,
        root: &Path,
        unknown: &'a HashMap<PathBuf, Said>,
    ) -> Result<Vec<&'a Path>> {
        let is_folder = |path: &Path| fs::symlink_metadata(path).map(|meta| meta.is_dir());
        let mut asked = HashMap::new();
        let mut targets = Vec::new();
        let mut repositories = HashMap::new();
        let here = |path: &Path| self.places.checkout_of(path) == root;
        for (path, said) in unknown.iter().filter(|(path, _)| here(path)) {
            let Some(target) = target(root, path, &mut repositories) else {
                continue;
            };
            let kind = match is_folder(&root.join(target)) {
                Ok(true) => Kind::Folder,
                // One that was moved away took its files with it without a word about them.
                Err(_) if said.removed_folder && !said.moved => Kind::RemovedFolder,
                _ => Kind::File,
            };
            targets.push(target);
            asked.insert(target, kind);
            // Its folders too: one that is ignored answers for all that will be written in it.
            for folder in target.ancestors().skip(1).filter(|f| *f != Path::new("")) {
                if !asked.contains_key(folder) && is_folder(&root.join(folder)).unwrap_or(false) {
                    asked.insert(folder, Kind::Folder);
                }
            }
        }
        if targets.is_empty() {
            return Ok(targets);
        }
        let is_composed = |path: &&Path| path.to_str().is_none_or(is_nfc);
        // Git knows a file by the composed form of its accents, unless the repo says otherwise.
        let composes =
            !asked.keys().all(is_composed) && !self.pending().stopped && composes_names(git, root)?;
        // Whoever stops the watcher waits for one question at most.
        if self.pending().stopped {
            return Ok(Vec::new());
        }
        let ignored = check_ignore(git, root, &asked, composes)?;
        let mut pending = self.pending();
        let Pending {
            ignored: known,
            unknown: waiting,
            ..
        } = &mut *pending;
        for path in &ignored {
            // Only the outermost folder is needed.
            if path.parent().is_some_and(|parent| ignored.contains(parent)) {
                continue;
            }
            known.since.get_or_insert_with(Instant::now);
            match asked[path] {
                Kind::Folder => known.folders.insert(root.join(path)),
                Kind::File => known.files.insert(root.join(path)),
                Kind::RemovedFolder => continue,
            };
        }
        // What came while git worked is mostly more of the same.
        waiting.retain(|path, _| !known.holds_around(path));
        targets.retain(|target| !ignored.contains(target));
        Ok(targets)
    }
}

/// What to ask git about `path`, relative to `root`. `None` when it is inside another
/// repository (a submodule, a nested worktree) and does not move its commit: this one does not look in there, and git
/// refuses to answer.
fn target<'a>(
    root: &Path,
    path: &'a Path,
    repositories: &mut HashMap<&'a Path, bool>,
) -> Option<&'a Path> {
    let rest = path.strip_prefix(root).ok()?;
    let is_git = |part: Component| part.as_os_str() == ".git";
    let target = match rest.components().position(is_git) {
        None => rest,
        Some(at) => {
            let repository = rest.ancestors().nth(rest.components().count() - at)?;
            let inner = rest.strip_prefix(repository.join(".git")).ok()?;
            let git_dir = root.join(repository).join(".git");
            if !inner.as_os_str().is_empty() && !moves_submodule(&git_dir, inner) {
                return None;
            }
            repository
        }
    };
    let is_repository = |folder: &'a Path| {
        *repositories
            .entry(folder)
            .or_insert_with(|| root.join(folder).join(".git").exists())
    };
    let mut outside = target.ancestors().skip(1).filter(|f| *f != Path::new(""));
    (!outside.any(is_repository)).then_some(target)
}

/// Those of `asked` that git ignores. `composes`: it knows them by the composed form of their accents.
fn check_ignore<'a>(
    git: &Git,
    root: &Path,
    asked: &HashMap<&'a Path, Kind>,
    composes: bool,
) -> Result<HashSet<&'a Path>> {
    let mut input = Vec::new();
    let mut names = HashMap::new();
    for (path, kind) in asked {
        let mut text = path_to_git(path).into_owned();
        if let (true, Some(name)) = (composes, path.to_str()) {
            text = name.nfc().collect::<String>().into_bytes();
        }
        // `./`, or a name that starts with `:` would be read as an option.
        let end: &[u8] = if *kind == Kind::RemovedFolder {
            b"/"
        } else {
            b""
        };
        let name = [b"./", &text[..], end].concat();
        input.extend_from_slice(&name);
        input.push(0);
        names.insert(name, *path);
    }
    // 1: none is ignored.
    let out = git.run_with(root, &["check-ignore", "-z", "--stdin"], &input, &[0, 1])?;
    Ok(out
        .split(|byte| *byte == 0)
        .filter_map(|name| names.get(name).copied())
        .collect())
}

/// Does git compose the accents of the names it reads from the disk? A repo made on a Mac says so, and only git for
/// the Mac does it: elsewhere both forms are two files.
fn composes_names(git: &Git, root: &Path) -> Result<bool> {
    if !cfg!(target_os = "macos") {
        return Ok(false);
    }
    let key = ["config", "--type=bool", "--get", "core.precomposeunicode"];
    // 1: it does not say.
    Ok(git.run_with(root, &key, &[], &[0, 1])?.trim_ascii() == b"true")
}

#[cfg(test)]
mod tests {
    use super::*;
    use notify::event::Flag;
    #[cfg(unix)]
    use std::os::unix::ffi::OsStrExt;

    #[cfg(unix)]
    #[test]
    fn a_hidden_name_is_told_apart_when_it_is_not_text() {
        let is = |name: &[u8]| is_document(Path::new(OsStr::from_bytes(name)));
        assert!(is(b"docs/\xff/a.md"));
        assert!(is(b"docs/a\xff.txt"));
        assert!(!is(b"docs/.\xff/a.md"));
        assert!(!is(b"docs/.a\xff.txt"));
    }

    /// The worktree `/r/wt/w` of `/r`, kept inside it.
    fn worktree() -> Places {
        Places {
            root: "/r/wt/w".into(),
            git_dir: "/r/.git/worktrees/w".into(),
            common_dir: "/r/.git".into(),
            main_root: "/r".into(),
        }
    }

    fn main() -> Places {
        Places {
            root: "/r".into(),
            git_dir: "/r/.git".into(),
            common_dir: "/r/.git".into(),
            main_root: "/r".into(),
        }
    }

    fn judged(places: &Places, paths: &[&str]) -> Vec<Verdict> {
        paths.iter().map(|p| places.judge(Path::new(p))).collect()
    }

    #[test]
    fn in_a_git_dir_only_what_moves_the_review_counts() {
        let counting = [
            "/r/.git/HEAD",
            "/r/.git/index",
            "/r/.git/MERGE_HEAD",
            "/r/.git/packed-refs",
            "/r/.git/refs/heads/a/b",
            "/r/.git/modules/libs/sub/HEAD",
            "/r/.git/modules/vendor/logs/HEAD",
            "/r/.git/modules/sub/refs/remotes/origin/logs/x",
        ];
        assert_eq!(judged(&main(), &counting), [Verdict::Counts; 8]);
        let silent = [
            "/r/.git",
            "/r/.git/HEAD.lock",
            "/r/.git/index.lock",
            "/r/.git/refs/heads/a.lock",
            "/r/.git/packed-refs.lock",
            "/r/.git/objects/ab/cd",
            "/r/.git/logs/HEAD",
            "/r/.git/logs/refs/heads/a",
            "/r/.git/worktrees/w/HEAD",
            "/r/.git/modules/sub/index",
        ];
        assert_eq!(judged(&main(), &silent), [Verdict::Silent; 10]);
    }

    #[test]
    fn the_reflog_of_a_submodule_is_silent_whatever_the_submodules_are_called() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let mut places = main();
        places.git_dir = tmp.path().into();
        for name in ["sub", "vendor/logs"] {
            let git_dir = tmp.path().join("modules").join(name);
            fs::create_dir_all(&git_dir).expect("mkdir");
            fs::write(git_dir.join("HEAD"), "").expect("write");
            let judge = |path: &str| places.judge(&git_dir.join(path));
            for path in ["HEAD", "refs/heads/logs/x", "refs/remotes/origin/logs/x"] {
                assert_eq!(judge(path), Verdict::Counts, "{name}: {path}");
            }
            for path in ["logs/HEAD", "logs/refs/heads/a", "logs/refs/heads/logs/x"] {
                assert_eq!(judge(path), Verdict::Silent, "{name}: {path}");
            }
        }
    }

    #[test]
    fn a_worktree_hears_its_own_git_dir_the_branches_and_both_document_folders() {
        let counting = [
            "/r/.git/worktrees/w/HEAD",
            "/r/.git/worktrees/w/index",
            "/r/.git/refs/heads/w",
            "/r/.git/packed-refs",
            "/r/odd/tasks/a.md",
            "/r/docs",
            "/r/wt/w/odd/a.md",
            "/r/wt/w",
        ];
        assert_eq!(judged(&worktree(), &counting), [Verdict::Counts; 8]);
        let silent = [
            "/r/.git/HEAD",
            "/r/.git/index",
            "/r/.git/worktrees/other/HEAD",
            "/r/src/a.ts",
            "/r/target/a",
            "/r/wt/other/odd/a.md",
            "/r/wt/w/.git",
            "/elsewhere",
        ];
        assert_eq!(judged(&worktree(), &silent), [Verdict::Silent; 8]);
        let asked = ["/r/wt/w/Cargo.lock", "/r/wt/w/src/docs/a.md"];
        assert_eq!(judged(&worktree(), &asked), [Verdict::Ask; 2]);
    }

    fn inbox() -> Inbox {
        Inbox {
            places: main(),
            pending: Mutex::default(),
            changed: Condvar::new(),
        }
    }

    #[test]
    fn lost_events_count_wherever_they_are() {
        let rescan = Event::new(EventKind::Other)
            .add_path("/".into())
            .set_flag(Flag::Rescan);
        for event in [Ok(rescan), Err(notify::Error::generic("lost"))] {
            let inbox = inbox();
            inbox.take_in(event);
            assert!(inbox.pending().counts);
        }
    }

    #[test]
    fn errors_of_the_events_are_told_once_a_minute() {
        let lost = || notify::Error::generic("no events").add_path("/r/a".into());
        let mut pending = Pending::default();
        let start = Instant::now();
        let mut told = |after: u64| pending.complaint(start + Duration::from_secs(after), &lost());
        let first = told(0).expect("the first one");
        assert!(
            first.contains("no events") && first.contains("/r/a"),
            "{first}"
        );
        assert_eq!((told(1), told(59)), (None, None));
        assert!(told(61).is_some());
    }

    #[test]
    fn what_waits_for_git_is_bounded_and_then_counts() {
        let inbox = inbox();
        for i in 0..=MOST {
            let path = format!("/r/target/{i}").into();
            inbox.take_in(Ok(Event::new(EventKind::Any).add_path(path)));
        }
        let pending = inbox.pending();
        assert!(pending.counts && pending.unknown.is_empty());
    }

    #[test]
    fn a_burst_that_is_asked_about_early_is_still_told_after_the_pause() {
        let inbox = inbox();
        for i in 0..ASK_AT {
            let path = format!("/r/src/{i}").into();
            inbox.take_in(Ok(Event::new(EventKind::Any).add_path(path)));
        }
        let last = Instant::now();
        let (tx, told) = std::sync::mpsc::channel();
        // It cannot run, so everything counts.
        let git = Git::new("/nowhere/git".into(), ASKING);
        std::thread::scope(|scope| {
            scope.spawn(|| inbox.work(&git, move || tx.send(Instant::now()).expect("send")));
            let at = told.recv_timeout(Duration::from_secs(5));
            inbox.pending().stopped = true;
            inbox.changed.notify_one();
            assert!(at.expect("told").duration_since(last) > QUIET / 2);
        });
    }

    /// Runs git in `dir` and returns what it printed.
    #[cfg(unix)]
    fn run(dir: &Path, args: &[&str]) -> Vec<u8> {
        let git = Git::locate().expect("git is installed");
        git.run(dir, args).expect("git runs")
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_that_is_gone_is_silent_only_if_it_was_removed_and_ignored() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = tmp.path().canonicalize().expect("canonical");
        run(&root, &["init", "-q"]);
        fs::write(root.join(".gitignore"), "out/\nup/*\n!up/keep.txt\n").expect("write");
        let git = Git::locate().expect("git is installed");
        let mut inbox = inbox();
        (inbox.places.root, inbox.places.main_root) = (root.clone(), root.clone());
        let counts = |folder: &str, moved: bool| {
            let said = Said {
                removed_folder: true,
                moved,
            };
            inbox.any_counts(&git, &[(root.join(folder), said)].into())
        };
        assert!(!counts("out", false));
        assert!(!counts("up", false));
        assert!(inbox.pending().ignored.folders.is_empty());
        // Nothing tells what it took with it.
        assert!(counts("up", true));
        assert!(counts("src", false));
    }

    #[cfg(unix)]
    #[test]
    fn it_counts_what_git_status_lists_whatever_the_ignore_rules() {
        const RULES: [&str; 31] = [
            "up/",
            "up",
            "/up",
            "up/*",
            "up/**",
            "**/up",
            "up/*/",
            "up/sub/*",
            "sub/",
            "*",
            "*/",
            "*.txt",
            "b[ui]ild/",
            "build/",
            ".claude/*",
            "x",
            "!up/",
            "!up/keep.txt",
            "!keep.txt",
            "!*/",
            "!*.txt",
            "!up/sub/",
            "!up/sub/keep.txt",
            "!.claude/settings.json",
            "!up/**",
            "!x",
            // Exceptions that work, which a blind draw seldom makes.
            "up/*\n!up/keep.txt",
            ".claude/*\n!.claude/settings.json",
            "*\n!*/\n!*.txt",
            "up/*\n!up/sub/\nup/sub/*\n!up/sub/keep.txt",
            "build/*\n!build/x",
        ];
        const OWN: [&str; 6] = [
            "",
            "*\n!keep.txt\n",
            "*\n",
            "sub/\n",
            "*\n!*/\n!*.txt\n",
            "!x\n",
        ];
        const FILES: [&str; 15] = [
            "keep.txt",
            "x",
            "up/keep.txt",
            "up/x",
            "up/sub/keep.txt",
            "up/sub/x",
            "up/sub/deep/a.txt",
            "a/up/x",
            "a/keep.txt",
            "build/x",
            "a/build/up/x",
            ".claude/settings.json",
            ".claude/x",
            "[b]/x",
            ":k",
        ];
        const TRACKED: [&str; 3] = ["up/sub/tracked", "a/build/tracked", "build/deep/tracked"];
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = tmp.path().canonicalize().expect("canonical");
        run(&root, &["init", "-q"]);
        run(&root, &["config", "core.excludesFile", "/dev/null"]);
        for file in FILES.iter().chain(&TRACKED) {
            let path = root.join(file);
            fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
            fs::write(path, "one\n").expect("write");
        }
        run(&root, &[&["add", "-f"][..], &TRACKED].concat());
        for file in TRACKED {
            fs::write(root.join(file), "changed\n").expect("write");
        }
        let git = Git::locate().expect("git is installed");
        // The same rules on every run: a fixed sequence that looks random.
        let mut seed = 7u32;
        let mut pick = |below: usize| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 16) as usize % below
        };
        for _ in 0..250 {
            let rules: Vec<&str> = (0..=pick(4)).map(|_| RULES[pick(RULES.len())]).collect();
            let own = OWN[pick(OWN.len())];
            fs::write(root.join(".gitignore"), rules.join("\n")).expect("write");
            fs::write(root.join("up/.gitignore"), own).expect("write");
            let case = format!("rules {rules:?}, in up/ {own:?}");
            let status = run(
                &root,
                &["status", "--porcelain", "-z", "--untracked-files=all"],
            );
            // Every record is `XY <path>`: nothing here is renamed.
            let listed: HashSet<PathBuf> = status
                .split(|byte| *byte == 0)
                .filter_map(|record| Some(OsStr::from_bytes(record.get(3..)?).into()))
                .filter(|path: &PathBuf| !TRACKED.iter().any(|t| path == Path::new(t)))
                .collect();
            let every = || FILES.iter().chain(&["up/.gitignore"]).map(Path::new);
            let mut inbox = inbox();
            (inbox.places.root, inbox.places.main_root) = (root.clone(), root.clone());
            let ask = |inbox: &Inbox, paths: Vec<&Path>| -> HashSet<PathBuf> {
                let said = |path: &Path| (root.join(path), Said::default());
                let unknown = paths.into_iter().map(said).collect();
                let found = inbox
                    .not_ignored(&git, &root, &unknown)
                    .expect("git answers");
                found.into_iter().map(Path::to_path_buf).collect()
            };
            let expected = |path: &&Path| listed.contains(*path);
            let found = ask(&inbox, every().collect());
            assert_eq!(
                found,
                every().filter(expected).map(Into::into).collect(),
                "{case}"
            );
            // What was learned agrees: it holds no file git lists, nor a tracked one.
            let tracked = TRACKED.iter().map(Path::new);
            for path in every().filter(expected).chain(tracked.clone()) {
                let holds = inbox.pending().ignored.holds(&root.join(path), false);
                assert!(!holds, "{path:?} would be dropped with {case}");
            }
            // A folder that is moved in has no events for what it holds.
            let folders: HashSet<&Path> = every()
                .flat_map(|path| path.ancestors().skip(1))
                .filter(|folder| *folder != Path::new(""))
                .collect();
            let found = ask(&inbox, folders.iter().copied().collect());
            for folder in folders {
                let changed = listed.iter().map(PathBuf::as_path).chain(tracked.clone());
                if changed.into_iter().any(|path| path.starts_with(folder)) {
                    assert!(found.contains(folder), "{folder:?} is silent with {case}");
                }
            }
        }
    }

    #[test]
    fn what_is_known_to_be_ignored_leaves_nothing_behind() {
        let inbox = inbox();
        inbox.pending().ignored = Ignored {
            folders: ["/r/target".into()].into(),
            files: ["/r/a.log".into()].into(),
            since: Some(Instant::now()),
        };
        let see = |path: &str| {
            inbox.take_in(Ok(Event::new(EventKind::Any).add_path(path.into())));
            inbox.pending().span.is_some()
        };
        assert!(!see("/r/target/debug/a"));
        assert!(!see("/r/a.log"));
        // The folder itself may have become something else.
        assert!(see("/r/target"));
    }
}

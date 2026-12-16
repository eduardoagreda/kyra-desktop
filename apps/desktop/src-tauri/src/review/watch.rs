//! Tells when what a review shows may have changed, while it is open: the files of its checkout, its commits and
//! branches, and the documents in `odd/` and `docs/`, also those of the main checkout.
//!
//! The thread that receives the file events only sorts them: each one counts, does not, or has to be asked to git
//! (is it ignored?). A second thread waits for a pause, asks git once for all of them, and notifies. Events keep
//! being taken in meanwhile, so none is lost while git or the listener works.
//!
//! When in doubt (git fails, the Mac lost events) it notifies: a needless reading is cheaper than an old view.

use super::git::Git;
use anyhow::{Context, Result};
use kyra_gitdir::Repo;
use notify::event::{CreateKind, RemoveKind};
use notify::{Config, Event, EventKind, PathOp, RecommendedWatcher, Watcher};
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::mem;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{Builder, JoinHandle};
use std::time::{Duration, Instant};

/// It notifies this long after the last event.
const QUIET: Duration = Duration::from_millis(300);
/// Or this long after the first one, if they do not stop.
const LONGEST: Duration = Duration::from_secs(2);
/// Whoever stops the watcher may wait for one question to git, so it gets less time than other runs.
const ASKING: Duration = Duration::from_secs(3);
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
            Config::default(),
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
            return counts(own.iter().any(|name| rest == Path::new(name)) || is_shared_ref(rest));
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
        counts(path.strip_prefix(&self.main_root).is_ok_and(is_document))
    }
}

fn is_document(rest: &Path) -> bool {
    DOCUMENTS.iter().any(|folder| rest.starts_with(folder))
}

fn is_lock(path: &Path) -> bool {
    path.extension() == Some(OsStr::new("lock"))
}

/// What a git dir shares among the worktrees and a review depends on: the branches.
fn is_shared_ref(rest: &Path) -> bool {
    !is_lock(rest) && (rest == Path::new("packed-refs") || rest.starts_with("refs"))
}

#[derive(Default)]
struct Pending {
    /// The first and the last event since the last time they were taken.
    span: Option<(Instant, Instant)>,
    /// One of them counts: there is nothing to ask.
    counts: bool,
    /// To ask about, and whether an event said it is a folder.
    unknown: HashMap<PathBuf, bool>,
    stopped: bool,
}

/// Events whose moment to be told has come.
struct Batch {
    counts: bool,
    unknown: HashMap<PathBuf, bool>,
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

    /// Runs on the thread of the events: no disk and no git here, or the Mac drops events while it is busy.
    fn take_in(&self, event: notify::Result<Event>) {
        let now = Instant::now();
        let mut pending = self.pending();
        match event {
            // Events were lost: anything may have changed.
            Err(_) => self.add(&mut pending, now, None),
            Ok(event) if event.need_rescan() => self.add(&mut pending, now, None),
            Ok(event) => {
                let is_folder = matches!(
                    event.kind,
                    EventKind::Create(CreateKind::Folder) | EventKind::Remove(RemoveKind::Folder)
                );
                for path in event.paths {
                    match self.places.judge(&path) {
                        Verdict::Counts => self.add(&mut pending, now, None),
                        Verdict::Ask => {
                            self.add(&mut pending, now, Some((path, is_folder)));
                        }
                        Verdict::Silent => {}
                    }
                }
            }
        }
    }

    /// `unknown` is what to ask about; without it, the event counts.
    fn add(&self, pending: &mut Pending, now: Instant, unknown: Option<(PathBuf, bool)>) {
        let first = pending.span.map_or(now, |(first, _)| first);
        let opens = pending.span.is_none();
        pending.span = Some((first, now));
        match unknown {
            Some((path, is_folder)) if !pending.counts => {
                *pending.unknown.entry(path).or_default() |= is_folder;
            }
            _ => {
                pending.counts = true;
                pending.unknown = HashMap::new();
            }
        }
        // The worker knows when to look again by itself; waking it for every event would be a waste.
        if opens {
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
            if left.is_zero() {
                pending.span = None;
                return Some(Batch {
                    counts: mem::take(&mut pending.counts),
                    unknown: mem::take(&mut pending.unknown),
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
            if self.pending().stopped {
                return;
            }
            on_change();
        }
    }

    /// Is any of `unknown` a change?
    fn any_counts(&self, git: &Git, unknown: &HashMap<PathBuf, bool>) -> bool {
        let root = &self.places.root;
        let mut targets = Vec::new();
        for (path, was_folder) in unknown {
            // A removed folder is only known to have been one by its event, and not all of its events say so.
            let is_folder = fs::symlink_metadata(path).map_or(*was_folder, |meta| meta.is_dir());
            let Ok(path) = path.strip_prefix(root) else {
                continue;
            };
            targets.push((path, is_folder));
        }
        if targets.is_empty() {
            return false;
        }
        match check_ignore(git, root, &targets) {
            Ok(ignored) => targets.iter().any(|target| !ignored.contains(target)),
            Err(error) => {
                eprintln!("kyra: could not ask git what it ignores: {error:#}");
                true
            }
        }
    }
}

/// Those of `asked` that git ignores.
fn check_ignore<'a>(
    git: &Git,
    root: &Path,
    asked: &[(&'a Path, bool)],
) -> Result<HashSet<(&'a Path, bool)>> {
    let mut input = Vec::new();
    let mut names = HashMap::new();
    for (path, is_folder) in asked {
        // `./`, or a name that starts with `:` would be read as an option. With `/` at the end it is a folder even
        // when it is already gone, as `target/` in an ignore list wants.
        let end: &[u8] = if *is_folder { b"/" } else { b"" };
        let name = [b"./", path.as_os_str().as_bytes(), end].concat();
        input.extend_from_slice(&name);
        input.push(0);
        names.insert(name, (*path, *is_folder));
    }
    // 1: none is ignored.
    let out = git.run_with(root, &["check-ignore", "-z", "--stdin"], &input, &[0, 1])?;
    Ok(out
        .split(|byte| *byte == 0)
        .filter_map(|name| names.get(name).copied())
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use notify::event::Flag;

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
        ];
        assert_eq!(judged(&main(), &counting), [Verdict::Counts; 5]);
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
        ];
        assert_eq!(judged(&main(), &silent), [Verdict::Silent; 9]);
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
}

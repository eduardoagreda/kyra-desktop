//! What stays to be read: Kyra remembers, per checkout, the commit everything after is still to be read, and the
//! uncommitted files the author marked as reviewed. A commit, a merge or a new branch never empties the review; only
//! marking it does. Nothing here is written to a repo: the record lives in a file of Kyra's own.

use super::changes::{commit_id, empty_tree, list, stamp, text, usual, Base, Changes};
use super::file::{read_disk, Disk, WHOLE_FILE_LIMIT};
use super::git::Git;
use crate::commands::private_file::write_atomic;
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, PoisonError};

/// The store's file inside Kyra's folder.
pub const FILE: &str = "reviewed.json";
/// The format of `FILE`. A file of a newer one is never read as this one, nor overwritten.
const VERSION: u64 = 1;
/// The most checkouts remembered: the ones used last.
const KEPT: usize = 200;
/// The most times a listing starts over because a mark came in while it ran.
const ATTEMPTS: usize = 5;
/// The most heads left with something unread that a checkout remembers: the ones left last.
const LEFT: usize = 20;

/// What Kyra remembers of one checkout.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Record {
    /// The commit everything after is still to be read (the empty tree in a repo without commits).
    pub base: String,
    /// `HEAD` when the checkout was last listed.
    pub head: Option<String>,
    /// Heads this checkout left (another branch, a rewritten history) with commits still to be read, oldest first.
    #[serde(default)]
    pub left: Vec<String>,
    /// Files that were uncommitted when marked, with the content they had.
    #[serde(default)]
    pub marked: BTreeMap<String, String>,
}

/// A file as the screen showed it when the author marked.
#[derive(Deserialize, Debug, Clone, PartialEq)]
pub struct Shown {
    pub path: String,
    pub stamp: String,
}

#[derive(Serialize, Deserialize)]
struct Saved {
    root: String,
    #[serde(flatten)]
    record: Record,
    used: u64,
}

#[derive(Serialize, Deserialize)]
struct Stored {
    version: u64,
    checkouts: Vec<Saved>,
}

#[derive(Deserialize)]
struct Peek {
    version: u64,
}

struct Slot {
    record: Record,
    used: u64,
}

#[derive(Default)]
struct State {
    records: HashMap<PathBuf, Slot>,
    tick: u64,
    /// Changes whenever a mark is applied, so that a listing that started before it can tell.
    generation: u64,
    /// Counts the changes that have to reach the file.
    sequence: u64,
    /// The file is of a newer version: it is used as empty and never written.
    frozen: bool,
}

/// The records of every checkout, in memory and (when it has a folder) in `FILE`. No lock is held while git runs or a
/// file is read, and a file that cannot be read or written never fails a review.
#[derive(Default)]
pub struct Reviewed {
    dir: Option<PathBuf>,
    state: Mutex<State>,
    /// The last `sequence` written, so a slow write never replaces a newer one.
    written: Mutex<u64>,
}

impl Reviewed {
    /// Remembers nothing beyond this process: what tests and states without a folder use.
    pub fn in_memory() -> Self {
        Self::default()
    }

    /// Remembers in `dir/FILE`. A missing, corrupt or newer file is no records, with the error logged.
    pub fn at(dir: &Path) -> Self {
        let mut state = State::default();
        match fs::read(dir.join(FILE)) {
            Ok(bytes) => match parse(&bytes) {
                Ok(Some(slots)) => {
                    state.tick = slots.values().map(|slot| slot.used).max().unwrap_or(0);
                    state.records = slots;
                }
                Ok(None) => {
                    eprintln!("kyra: {FILE} is of a newer version; it is left as it is");
                    state.frozen = true;
                }
                Err(error) => eprintln!("kyra: ignoring {FILE}: {error}"),
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => eprintln!("kyra: cannot read {FILE}: {error}"),
        }
        Self {
            dir: Some(dir.to_owned()),
            state: Mutex::new(state),
            written: Mutex::new(0),
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The record of `root` and the generation it was read at.
    fn snapshot(&self, root: &Path) -> (u64, Option<Record>) {
        let state = self.state();
        (
            state.generation,
            state.records.get(root).map(|slot| slot.record.clone()),
        )
    }

    pub fn generation(&self) -> u64 {
        self.state().generation
    }

    /// Keeps what a listing decided, unless a mark came in since `generation`: then the listing starts over. Nothing is
    /// written when nothing changed.
    fn commit(&self, root: &Path, generation: u64, record: Record) -> bool {
        let mut state = self.state();
        if state.generation != generation {
            return false;
        }
        state.tick += 1;
        let used = state.tick;
        match state.records.get_mut(root) {
            Some(slot) if slot.record == record => slot.used = used,
            _ => {
                let write = self.insert(&mut state, root, record, used);
                drop(state);
                self.persist(write);
            }
        }
        true
    }

    /// Applies a mark: `make` gets the record there is.
    fn mark(&self, root: &Path, make: impl FnOnce(Option<&Record>) -> Record) {
        let mut state = self.state();
        state.generation += 1;
        state.tick += 1;
        let used = state.tick;
        let record = make(state.records.get(root).map(|slot| &slot.record));
        let write = self.insert(&mut state, root, record, used);
        drop(state);
        self.persist(write);
    }

    /// The bytes to write, with their sequence, when there is a file to write.
    fn insert(
        &self,
        state: &mut State,
        root: &Path,
        record: Record,
        used: u64,
    ) -> Option<(u64, Vec<u8>)> {
        state.records.insert(root.to_owned(), Slot { record, used });
        while state.records.len() > KEPT {
            let oldest = state
                .records
                .iter()
                .min_by_key(|(_, slot)| slot.used)
                .map(|(root, _)| root.clone());
            match oldest {
                Some(root) => state.records.remove(&root),
                None => break,
            };
        }
        state.sequence += 1;
        if self.dir.is_none() || state.frozen {
            return None;
        }
        let mut checkouts: Vec<Saved> = state
            .records
            .iter()
            .filter_map(|(root, slot)| {
                Some(Saved {
                    root: root.to_str()?.to_owned(),
                    record: slot.record.clone(),
                    used: slot.used,
                })
            })
            .collect();
        checkouts.sort_by(|a, b| a.root.cmp(&b.root));
        let stored = Stored {
            version: VERSION,
            checkouts,
        };
        match serde_json::to_vec_pretty(&stored) {
            Ok(bytes) => Some((state.sequence, bytes)),
            Err(error) => {
                eprintln!("kyra: cannot save {FILE}: {error}");
                None
            }
        }
    }

    fn persist(&self, write: Option<(u64, Vec<u8>)>) {
        let (Some(dir), Some((sequence, bytes))) = (&self.dir, write) else {
            return;
        };
        let mut written = self.written.lock().unwrap_or_else(PoisonError::into_inner);
        if sequence <= *written {
            return;
        }
        *written = sequence;
        if let Err(error) = write_atomic(dir, FILE, &bytes) {
            eprintln!("kyra: cannot save {FILE}: {error:#}");
        }
    }
}

/// `None` when the file is of a newer version.
fn parse(bytes: &[u8]) -> Result<Option<HashMap<PathBuf, Slot>>> {
    let peek: Peek = serde_json::from_slice(bytes)?;
    if peek.version > VERSION {
        return Ok(None);
    }
    let stored: Stored = serde_json::from_slice(bytes)?;
    Ok(Some(
        stored
            .checkouts
            .into_iter()
            .map(|saved| {
                let slot = Slot {
                    record: saved.record,
                    used: saved.used,
                };
                (PathBuf::from(saved.root), slot)
            })
            .collect(),
    ))
}

/// Whether `ancestor` is `descendant` or one of its ancestors: no commit of it is missing from the other.
fn is_ancestor(git: &Git, root: &Path, ancestor: &str, descendant: &str) -> Result<bool> {
    let out = git.run(
        root,
        &[
            "rev-list",
            "--max-count=1",
            ancestor,
            &format!("^{descendant}"),
        ],
    )?;
    Ok(out.iter().all(u8::is_ascii_whitespace))
}

/// The base to list from, and the base to remember when it is a new one.
struct Choice {
    base: String,
    remember: Option<String>,
}

fn choose(
    git: &Git,
    root: &Path,
    record: Option<&Record>,
    usual: &Base,
    head: &str,
) -> Result<Choice> {
    let fresh = || Choice {
        base: usual.commit.clone(),
        remember: Some(usual.commit.clone()),
    };
    let Some(record) = record else {
        return Ok(fresh());
    };
    // First seen without commits and not marked since: all that was committed is still to be read.
    if record.base == empty_tree(git, root)? {
        return Ok(Choice {
            base: record.base.clone(),
            remember: None,
        });
    }
    let Some(old_base) = commit_id(git, root, &record.base)? else {
        return Ok(fresh());
    };
    let merged = git.run_with(root, &["merge-base", &old_base, head], &[], &[0, 1])?;
    let Some(kept) = text(merged) else {
        // Nothing in common with what was seen (an orphan branch, a rewritten first commit): the review starts over.
        return Ok(fresh());
    };
    // Commits that only came with a moved main branch (a rebase, a merge of it, a branch made from it) were never this
    // checkout's to read: the usual base leaves them out, unless something unread would go with them.
    if usual.commit != head
        && kept != usual.commit
        && is_ancestor(git, root, &kept, &usual.commit)?
        && !hides_unread(git, root, record, &kept, &usual.commit, head)?
    {
        return Ok(fresh());
    }
    Ok(Choice {
        base: kept,
        remember: None,
    })
}

/// The paths whose content is not the same in two commits (or trees).
fn differing(git: &Git, root: &Path, from: &str, to: &str) -> Result<HashSet<Vec<u8>>> {
    let args = [
        "diff-tree",
        "-r",
        "-z",
        "--name-only",
        "--no-renames",
        from,
        to,
    ];
    let out = git.run(root, &args)?;
    let names = out.split(|byte| *byte == 0).filter(|name| !name.is_empty());
    Ok(names.map(<[u8]>::to_vec).collect())
}

/// Whether moving the base from `kept` up to `usual` leaves out something this checkout showed and nobody marked: one
/// of its commits, or what one of them did when it is now in another commit (an amend, a rebase, a squash).
fn hides_unread(
    git: &Git,
    root: &Path,
    record: &Record,
    kept: &str,
    usual: &str,
    head: &str,
) -> Result<bool> {
    let mut heads = Vec::new();
    for head in record.left.iter().chain(&record.head) {
        // One that git already dropped holds nothing that can be shown.
        heads.extend(commit_id(git, root, head)?);
    }
    if heads.is_empty() {
        return Ok(false);
    }
    // With several heads, git answers for all of them together: the newest commits `usual` shares with any.
    let mut args = vec!["merge-base", "--all", usual];
    args.extend(heads.iter().map(String::as_str));
    let shared = String::from_utf8_lossy(&git.run_with(root, &args, &[], &[0, 1])?).into_owned();
    for commit in shared.split_whitespace() {
        if !is_ancestor(git, root, commit, kept)? {
            return Ok(true);
        }
    }
    let still_shown = differing(git, root, usual, head)?;
    let mut hidden = differing(git, root, kept, usual)?;
    hidden.retain(|path| !still_shown.contains(path));
    for seen in heads {
        // What was listed last is unread from the remembered base on; what was left before, from `kept` at the latest.
        let from = match &record.head {
            Some(last) if *last == seen => &record.base,
            _ => kept,
        };
        let changed = differing(git, root, from, &seen)?;
        let moved_on = differing(git, root, &seen, usual)?;
        if hidden
            .iter()
            .any(|path| changed.contains(path) && !moved_on.contains(path))
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The heads left with something unread, once `head` is out: the one listed before joins them unless `head` holds it or
/// it was read whole, and those `head` holds are no longer apart.
fn left(
    git: &Git,
    root: &Path,
    record: Option<&Record>,
    head: Option<&str>,
) -> Result<Vec<String>> {
    let Some(record) = record else {
        return Ok(Vec::new());
    };
    if record.head.as_deref() == head {
        return Ok(record.left.clone());
    }
    let old = record.head.iter().filter(|old| **old != record.base);
    let mut left: Vec<String> = Vec::new();
    for commit in record.left.iter().chain(old) {
        let Some(id) = commit_id(git, root, commit)? else {
            continue;
        };
        let held = match head {
            Some(head) => is_ancestor(git, root, &id, head)?,
            None => false,
        };
        if !held && !left.contains(&id) {
            left.push(id);
        }
    }
    let extra = left.len().saturating_sub(LEFT);
    left.drain(..extra);
    Ok(left)
}

/// `changes`, with what Kyra remembers: the review of `root` keeps what is unread, and leaves out the files marked as
/// reviewed while their content is the marked one.
pub fn remembered_changes(git: &Git, root: &Path, reviewed: &Reviewed) -> Result<Changes> {
    remembered_changes_between(git, root, reviewed, &mut || {})
}

/// `remembered_changes`, calling `between` after the list is made and before it is kept: where a mark may come in.
pub fn remembered_changes_between(
    git: &Git,
    root: &Path,
    reviewed: &Reviewed,
    between: &mut dyn FnMut(),
) -> Result<Changes> {
    remembered_listing(git, root, reviewed, between).map(|(changes, _)| changes)
}

/// The list, and the generation of the marks it is made with.
pub(crate) fn remembered_listing(
    git: &Git,
    root: &Path,
    reviewed: &Reviewed,
    between: &mut dyn FnMut(),
) -> Result<(Changes, u64)> {
    for _ in 0..ATTEMPTS {
        let (generation, record) = reviewed.snapshot(root);
        let (usual, head) = usual(git, root)?;
        let choice = match &head {
            Some(head) => choose(git, root, record.as_ref(), &usual, head)?,
            None => Choice {
                base: usual.commit.clone(),
                remember: Some(usual.commit.clone()),
            },
        };
        let shown = Base {
            unusual: choice.base != usual.commit,
            commit: choice.base.clone(),
            label: usual.label.clone(),
        };
        let mut changes = list(git, root, shown, head.clone())?;
        let marked = record.as_ref().map(|r| &r.marked);
        let mut kept = BTreeMap::new();
        if let Some(marked) = marked {
            let listed: HashSet<&str> = changes.files.iter().map(|f| f.path.as_str()).collect();
            // A mark of a file that is no longer a change has done its work.
            kept.extend(
                marked
                    .iter()
                    .filter(|(path, _)| listed.contains(path.as_str()))
                    .map(|(path, id)| (path.clone(), id.clone())),
            );
            changes.files.retain(|file| {
                marked
                    .get(&file.path)
                    .is_none_or(|id| identity(root, &file.path) != *id)
            });
        }
        let left = left(git, root, record.as_ref(), head.as_deref())?;
        between();
        let updated = Record {
            base: choice
                .remember
                .or(record.map(|r| r.base))
                .unwrap_or(choice.base),
            head,
            left,
            marked: kept,
        };
        if reviewed.commit(root, generation, updated) {
            return Ok((changes, generation));
        }
    }
    bail!("the review was marked again and again while it was listed")
}

fn on_disk(root: &Path, path: &str) -> PathBuf {
    root.join(OsStr::from_bytes(path.as_bytes()))
}

/// A stable name of what `path` holds now: a hash of its content (a link is its target), "gone" when it is not there.
/// What is too big to be read whole is told apart by its stamp. Nothing is followed through a link.
fn identity(root: &Path, path: &str) -> String {
    let abs = on_disk(root, path);
    let hash = |kind: &str, bytes: &[u8]| {
        let digest = Sha256::digest(bytes);
        let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
        format!("{kind}:{hex}")
    };
    match read_disk(root, &abs) {
        Ok(Disk::Missing) => "gone".to_owned(),
        Ok(Disk::Link(target)) => hash("link", &target),
        Ok(Disk::File { head, len }) if len <= WHOLE_FILE_LIMIT => hash("file", &head),
        _ => format!("stamp:{}", stamp(&abs)),
    }
}

/// Marks what was on screen: the base becomes the `head` shown, and each shown uncommitted file that is still as it
/// was shown is left out of the review while it holds what it holds now. A file that changed meanwhile, and what was
/// committed after `head`, stay to be read. `head` has to be `HEAD` or one of its ancestors; `None` is only for a repo
/// that showed no commit.
pub fn mark(
    git: &Git,
    root: &Path,
    reviewed: &Reviewed,
    head: Option<&str>,
    shown: &[Shown],
) -> Result<()> {
    let head = match head {
        Some(head) => Some(checked(git, root, head)?),
        None => None,
    };
    let fallback = match head {
        Some(_) => String::new(),
        None => empty_tree(git, root)?,
    };
    let mut marks = Vec::new();
    for file in shown {
        if let Some(identity) = settled(root, file) {
            marks.push((file.path.clone(), identity));
        }
    }
    reviewed.mark(root, |old| {
        let mut marked = old.map(|old| old.marked.clone()).unwrap_or_default();
        marked.extend(marks);
        Record {
            base: head
                .clone()
                .unwrap_or_else(|| old.map_or(fallback, |old| old.base.clone())),
            head: old.and_then(|old| old.head.clone()).or(head),
            left: old.map(|old| old.left.clone()).unwrap_or_default(),
            marked,
        }
    });
    Ok(())
}

/// The id of `head` when it is a commit of this repo that is `HEAD` or an ancestor of it.
fn checked(git: &Git, root: &Path, head: &str) -> Result<String> {
    let hex = head.bytes().all(|b| b.is_ascii_hexdigit()) && matches!(head.len(), 40 | 64);
    let known = if hex {
        commit_id(git, root, head)?
    } else {
        None
    };
    let (Some(id), Some(current)) = (known, commit_id(git, root, "HEAD")?) else {
        bail!("{head:?} is not a commit of this checkout");
    };
    if !id.eq_ignore_ascii_case(head) || !is_ancestor(git, root, &id, &current)? {
        bail!("{head:?} is neither HEAD nor one of its ancestors");
    }
    Ok(id)
}

/// The identity of a shown file, when it is as it was shown. A name outside the checkout, or one that is not UTF-8
/// (which the screen only knows lossily), is never marked.
fn settled(root: &Path, file: &Shown) -> Option<String> {
    let inside = Path::new(&file.path)
        .components()
        .all(|part| matches!(part, Component::Normal(_)));
    if !inside || file.path.is_empty() || file.path.contains('\u{FFFD}') {
        return None;
    }
    let abs = on_disk(root, &file.path);
    if stamp(&abs) != file.stamp {
        return None;
    }
    let identity = identity(root, &file.path);
    // Read again: a write in between would have the hash of one content and the stamp of another.
    (stamp(&abs) == file.stamp).then_some(identity)
}

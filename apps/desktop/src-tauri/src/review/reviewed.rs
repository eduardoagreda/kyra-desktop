//! What stays to be read: Kyra remembers, per checkout, the commit everything after is still to be read, and the
//! uncommitted files the author marked as reviewed. A commit, a merge or a new branch never empties the review; only
//! marking it does. Nothing here is written to a repo: the record lives in a file of Kyra's own.

use super::changes::{commit_id, empty_tree, list, stamp, text, usual, Base, Changes};
use super::file::{read_disk, Disk, WHOLE_FILE_LIMIT};
use super::git::Git;
use anyhow::{bail, Result};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

mod store;
pub use store::{Record, Reviewed, FILE};

/// The most times a listing starts over because a mark came in while it ran.
const ATTEMPTS: usize = 5;
/// The most heads left with something unread that a checkout remembers: the ones left last.
const LEFT: usize = 20;

/// A file as the screen showed it when the author marked.
#[derive(Deserialize, Debug, Clone, PartialEq)]
pub struct Shown {
    pub path: String,
    pub stamp: String,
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

/// A path and the content (git's id) a commit gave it.
type Given = (Vec<u8>, Vec<u8>);

/// What `--raw -z` says: each changed path with its new content.
fn given(raw: &[u8]) -> HashSet<Given> {
    let mut found = HashSet::new();
    let mut parts = raw.split(|byte| *byte == 0);
    while let Some(part) = parts.next() {
        // ":<old mode> <new mode> <old id> <new id> <status>", then the path.
        let Some(about) = part.trim_ascii_start().strip_prefix(b":") else {
            continue;
        };
        let id = about.split(|byte| *byte == b' ').nth(3);
        if let (Some(id), Some(path)) = (id, parts.next()) {
            found.insert((path.to_vec(), id.to_vec()));
        }
    }
    found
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
    if hidden.is_empty() {
        return Ok(false);
    }
    const RAW: [&str; 4] = ["--raw", "-z", "--no-abbrev", "--no-renames"];
    let range = format!("{kept}..{usual}");
    let mut log = vec!["log", "--no-show-signature", "--format="];
    log.extend(RAW);
    log.extend([range.as_str(), "--"]);
    let brought = given(&git.run(root, &log)?);
    for seen in heads {
        // What was listed last is unread from the remembered base on; what was left before, from `kept` at the latest.
        let from = match &record.head {
            Some(last) if *last == seen => &record.base,
            _ => kept,
        };
        let mut diff = vec!["diff-tree", "-r"];
        diff.extend(RAW);
        diff.extend([from, seen.as_str()]);
        let shown = given(&git.run(root, &diff)?);
        if shown
            .iter()
            .any(|one| hidden.contains(&one.0) && brought.contains(one))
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
            // A branch without commits: what was unread elsewhere is kept for the way back.
            None => Choice {
                base: usual.commit.clone(),
                remember: None,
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

/// A stable name of what `path` holds now: a hash of its content and whether it can be run (a link is its target),
/// "gone" when it is not there.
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
        Ok(Disk::File { head, len }) if len <= WHOLE_FILE_LIMIT => {
            let runs = fs::symlink_metadata(&abs).is_ok_and(|meta| meta.mode() & 0o111 != 0);
            hash(if runs { "program" } else { "file" }, &head)
        }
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

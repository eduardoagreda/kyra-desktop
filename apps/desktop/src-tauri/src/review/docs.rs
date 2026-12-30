//! The documents (`.md`) a lane can read beside its code: those git does not version, which is where the decisions of a
//! task are, and all of `odd/`. Any other versioned one is the project's documentation: it is listed too, for the author
//! to find, but it is never taken for the lane's own, and what the branch did to it stays in the list of code. They are read from the disk of the reviewed checkout and of
//! the main one, because git does not report the ones it ignores, and the author keeps the documents of every task in
//! the main checkout. One path is one entry: a versioned document is read only where it is reviewed, and an
//! unversioned one is paired by its path with the other checkout's copy. Nothing is ever copied or written.
//!
//! Every document goes through `read_disk`, which stops at a linked folder in its path, and the folders are walked
//! without following a link. Paths are paired in composed Unicode form, as git prints them, and opened by the name the
//! disk holds. Contents never reach an error message.

use super::changes::{ChangeKind, Changes};
use super::file::{inside, read_disk, Disk};
use super::git::{Git, EXACT_NAMES};
use anyhow::{bail, Context, Result};
use kyra_gitdir::Repo;
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use unicode_normalization::UnicodeNormalization;

/// The folders whose documents are looked for.
const FOLDERS: [&str; 2] = ["odd", "docs"];
/// The most documents found by walking one checkout.
const MAX_DOCS: usize = 2000;
/// A document names a branch or worktree in these first lines, or not at all.
const HEADER_LINES: usize = 15;
/// The checkout a document is read from.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum DocSource {
    /// The reviewed checkout.
    Worktree,
    Main,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DocEntry {
    /// Relative to the checkout, in composed Unicode form.
    pub path: String,
    /// Where the branch renamed it from, as git prints it.
    pub old_path: Option<String>,
    pub source: DocSource,
    /// Names this branch or worktree, or shares its SOL number.
    pub matches: bool,
    /// Git sees that the branch changed it, and the list of code leaves it out.
    pub changed: bool,
    /// ms since the epoch; `None` for a versioned document the branch did not touch.
    pub recent_ms: Option<u64>,
    /// Git ignores it in the reviewed checkout, and the main one lacks it or holds an older, different copy.
    pub not_in_main: bool,
    /// Changes whenever the copies on disk do.
    pub stamp: String,
    /// Git tracks it in the reviewed checkout. Kept off the wire: it only decides how it is listed.
    #[serde(skip)]
    pub versioned: bool,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct DocView {
    pub text: String,
}

/// A copy of a document in one checkout.
#[derive(Clone)]
struct Found {
    /// Relative to the checkout, as the disk spells it.
    rel: String,
    mtime_ms: u64,
    size: u64,
    stamp: String,
}

fn composed(text: &str) -> String {
    text.nfc().collect()
}

/// `git <exact names> <rest>`: names are matched as the bytes git has, not recomposed.
fn exact<'a>(rest: &[&'a str]) -> Vec<&'a str> {
    EXACT_NAMES
        .iter()
        .copied()
        .chain(rest.iter().copied())
        .collect()
}

fn lossy(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn found_at(root: &Path, rel: &str) -> Option<Found> {
    let meta = fs::symlink_metadata(root.join(rel)).ok()?;
    if !meta.is_file() {
        return None;
    }
    let nanos = i128::from(meta.mtime()) * 1_000_000_000 + i128::from(meta.mtime_nsec());
    Some(Found {
        rel: rel.to_owned(),
        mtime_ms: u64::try_from(nanos / 1_000_000).unwrap_or(0),
        size: meta.len(),
        stamp: format!("{nanos}:{}", meta.len()),
    })
}

/// The `.md` files under `odd/` and `docs/` of `root`, by composed path. Hidden folders, `node_modules`, every link and
/// any repo inside this one are left out, and so is what is past `MAX_DOCS`. A folder that cannot be read is skipped, not an error.
fn scan(root: &Path) -> BTreeMap<String, Found> {
    let mut found = BTreeMap::new();
    for top in FOLDERS {
        if !fs::symlink_metadata(root.join(top)).is_ok_and(|meta| meta.is_dir()) {
            continue;
        }
        let mut pending = vec![top.to_owned()];
        while let Some(folder) = pending.pop() {
            let Ok(read) = fs::read_dir(root.join(&folder)) else {
                continue;
            };
            let mut names: Vec<_> = read
                .filter_map(Result::ok)
                .filter_map(|e| Some((e.file_name().into_string().ok()?, e.file_type().ok()?)))
                .collect();
            if names.iter().any(|(name, _)| name == ".git") {
                continue;
            }
            names.sort_by(|a, b| a.0.cmp(&b.0));
            for (name, kind) in names {
                let rel = format!("{folder}/{name}");
                if kind.is_dir() {
                    if !name.starts_with('.') && name != "node_modules" {
                        pending.push(rel);
                    }
                } else if kind.is_file() && name.ends_with(".md") {
                    if found.len() >= MAX_DOCS {
                        return found;
                    }
                    if let Some(copy) = found_at(root, &rel) {
                        found.entry(composed(&rel)).or_insert(copy);
                    }
                }
            }
        }
    }
    found
}

/// `rel` as the disk spells it, which may be another Unicode form than the one given. `None` when it is not there.
fn real_path(root: &Path, rel: &str) -> Option<PathBuf> {
    let mut dir = root.to_path_buf();
    for part in rel.split('/') {
        let wanted = composed(part);
        let mut same_form = None;
        let mut other_form = None;
        for entry in fs::read_dir(&dir).ok()?.filter_map(Result::ok) {
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if name == part {
                same_form = Some(entry.path());
                break;
            }
            if other_form.is_none() && name.nfc().eq(wanted.chars()) {
                other_form = Some(entry.path());
            }
        }
        dir = same_form.or(other_form)?;
    }
    Some(dir)
}

/// The text of a document, or `None` when it is gone, is not a file, or sits behind a link.
fn read_text(root: &Path, rel: &str) -> Result<Option<String>> {
    let Some(abs) = real_path(root, rel) else {
        return Ok(None);
    };
    let disk = read_disk(root, &abs).with_context(|| format!("could not read {rel}"))?;
    Ok(matches!(disk, Disk::File { .. }).then(|| lossy(disk.bytes().0)))
}

/// Every `.md` git tracks in `root`, by composed path.
fn tracked_docs(git: &Git, root: &Path) -> Result<HashSet<String>> {
    let out = git.run(root, &exact(&["ls-files", "-z"]))?;
    Ok(out
        .split(|byte| *byte == 0)
        .filter(|path| path.ends_with(b".md"))
        .map(|path| composed(&lossy(path)))
        .collect())
}

/// Which of `rels`, as the disk spells them, git ignores in `root`; by composed path.
fn ignored_among(git: &Git, root: &Path, rels: &[&str]) -> Result<HashSet<String>> {
    if rels.is_empty() {
        return Ok(HashSet::new());
    }
    let stdin: Vec<u8> = rels.iter().flat_map(|rel| rel.bytes().chain([0])).collect();
    let out = git.run_with(
        root,
        &exact(&["check-ignore", "--stdin", "-z"]),
        &stdin,
        &[0, 1],
    )?;
    Ok(out
        .split(|byte| *byte == 0)
        .filter(|path| !path.is_empty())
        .map(|path| composed(&lossy(path)))
        .collect())
}

/// Do two copies hold the same bytes? A copy that cannot be read is a different one.
fn same(a_root: &Path, a: &Found, b_root: &Path, b: &Found) -> bool {
    if a.size != b.size {
        return false;
    }
    let read = |root: &Path, copy: &Found| read_disk(root, &root.join(&copy.rel)).ok();
    match (read(a_root, a), read(b_root, b)) {
        (Some(x @ Disk::File { .. }), Some(y @ Disk::File { .. })) => x.bytes().0 == y.bytes().0,
        _ => false,
    }
}

/// The first lines of a document, where it says which work it belongs to.
fn header(root: &Path, rel: &str) -> String {
    let Ok(disk @ Disk::File { .. }) = read_disk(root, &root.join(rel)) else {
        return String::new();
    };
    lossy(disk.bytes().0)
        .lines()
        .take(HEADER_LINES)
        .collect::<Vec<_>>()
        .join("\n")
}

/// The 3 to 5 digit groups that directly follow `sol`, case-insensitive: `qa-sol-3810-8010-2899` has three. `sol`
/// has to start a word, and a longer run of digits is no group.
pub fn sol_numbers(text: &str) -> BTreeSet<String> {
    let bytes = text.to_ascii_lowercase().into_bytes();
    let mut found = BTreeSet::new();
    let mut at = 0;
    while let Some(offset) = bytes[at..].windows(3).position(|w| w == b"sol") {
        let start = at + offset;
        at = start + 3;
        if start > 0 && bytes[start - 1].is_ascii_alphanumeric() {
            continue;
        }
        let mut i = at;
        if matches!(bytes.get(i), Some(b'-' | b'_' | b' ' | b'#')) {
            i += 1;
        }
        loop {
            let digits = bytes[i..].iter().take_while(|b| b.is_ascii_digit()).count();
            let end = i + digits;
            if !(3..=5).contains(&digits) || bytes.get(end).is_some_and(u8::is_ascii_alphanumeric) {
                break;
            }
            found.insert(lossy(&bytes[i..end]));
            if !matches!(bytes.get(end), Some(b'-' | b'_')) {
                break;
            }
            i = end + 1;
        }
    }
    found
}

/// `needle` in `text`, not as a part of a longer name.
fn has_word(text: &str, needle: &str) -> bool {
    let word = |c: char| c.is_alphanumeric() || c == '-' || c == '_';
    text.match_indices(needle).any(|(start, _)| {
        let before = text[..start].chars().next_back();
        let after = text[start + needle.len()..].chars().next();
        !before.is_some_and(word) && !after.is_some_and(word)
    })
}

/// What a document has to name to belong to the lane in front of the author.
struct Names {
    words: Vec<String>,
    sols: BTreeSet<String>,
}

impl Names {
    /// The worktree's name and the branch's, except the base branch's own, which every document may mention.
    fn of(repo: &Repo, changes: &Changes) -> Names {
        let mut words: Vec<String> = Vec::new();
        let branch = repo.current.branch.as_deref().filter(|branch| {
            changes
                .base
                .label
                .as_deref()
                .is_some_and(|base| base != *branch && !base.ends_with(&format!("/{branch}")))
        });
        for name in repo.current.name.iter().map(String::as_str).chain(branch) {
            let name = name.to_lowercase();
            if !name.is_empty() && !words.contains(&name) {
                words.push(name);
            }
        }
        let sols = words.iter().flat_map(|word| sol_numbers(word)).collect();
        Names { words, sols }
    }

    fn match_with(&self, path: &str, header: &str) -> bool {
        let header = header.to_lowercase();
        self.words.iter().any(|word| has_word(&header, word))
            || !self
                .sols
                .is_disjoint(&sol_numbers(&format!("{path}\n{header}")))
    }

    fn is_empty(&self) -> bool {
        self.words.is_empty()
    }
}

/// The changed `.md` files of the branch that are still there, by composed path, with the path they were renamed from.
fn changed_docs(changes: &Changes) -> BTreeMap<String, Option<String>> {
    changes
        .files
        .iter()
        .filter(|file| file.kind != ChangeKind::Deleted && file.path.ends_with(".md"))
        .map(|file| (composed(&file.path), file.old_path.clone()))
        .collect()
}

/// Is this `.md` read as a document, and not as code?
fn is_document(path: &str, versioned: bool) -> bool {
    !versioned || path.starts_with("odd/")
}

/// The copy of `key` in `root`, however the disk spells it.
fn copy_of(root: &Path, key: &str) -> Option<Found> {
    let abs = real_path(root, key)?;
    found_at(root, abs.strip_prefix(root).ok()?.to_str()?)
}

/// `changes` with what `docs` lists moved to `documents`, so nothing is shown twice. What it cannot list, like a deleted document, stays.
pub fn only_code(git: &Git, root: &Path, mut changes: Changes) -> Result<Changes> {
    let mut documents = changed_docs(&changes);
    if documents.keys().any(|key| !is_document(key, true)) {
        let tracked = tracked_docs(git, root)?;
        documents.retain(|key, _| is_document(key, tracked.contains(key)));
    }
    documents.retain(|key, _| copy_of(root, key).is_some());
    (changes.documents, changes.files) = changes.files.into_iter().partition(|file| {
        file.kind != ChangeKind::Deleted && documents.contains_key(&composed(&file.path))
    });
    Ok(changes)
}

/// A document of the list before its order is decided.
struct Candidate {
    entry: DocEntry,
    root: PathBuf,
    rel: String,
}

/// The documents a lane can read, the likeliest first: those that match, then the most recent, then the rest by
/// path. `changes` is the list of the reviewed checkout, made by the caller so one refresh lists changes once.
pub fn docs(git: &Git, repo: &Repo, changes: &Changes) -> Result<Vec<DocEntry>> {
    let current = &repo.current.root;
    let reviewed_is_main = *current == repo.main_root;
    let tracked = tracked_docs(git, current)?;
    let changed = changed_docs(changes);
    let mut here = scan(current);
    let missing: Vec<&String> = changed
        .keys()
        .filter(|key| !here.contains_key(*key))
        .collect();
    for key in missing {
        if let Some(copy) = copy_of(current, key) {
            here.insert(key.clone(), copy);
        }
    }
    // The documentation the repo versions anywhere, for the author to find in the tree.
    let unlisted: Vec<&String> = tracked
        .iter()
        .filter(|key| !here.contains_key(*key))
        .collect();
    for key in unlisted {
        if here.len() >= MAX_DOCS {
            break;
        }
        // Most are spelled as git prints them: asking the disk for that is one call, looking for another form is many.
        if let Some(copy) = found_at(current, key).or_else(|| copy_of(current, key)) {
            here.insert(key.clone(), copy);
        }
    }
    // What git tracks is read only where it is reviewed: in the main checkout it may belong to other work.
    let there = if reviewed_is_main {
        BTreeMap::new()
    } else {
        let tracked_there = tracked_docs(git, &repo.main_root)?;
        let mut there = scan(&repo.main_root);
        there.retain(|key, _| !tracked.contains(key) && !tracked_there.contains(key));
        there
    };
    let here_source = if reviewed_is_main {
        DocSource::Main
    } else {
        DocSource::Worktree
    };
    let keys: BTreeSet<&String> = here.keys().chain(there.keys()).collect();
    let mut candidates = Vec::new();
    for key in keys {
        let versioned = tracked.contains(key);
        // Read as code too: what the branch did to it is in the list of code.
        let of_repo = !is_document(key, versioned);
        let mine = here.get(key);
        let theirs = there.get(key);
        let (source, root, copy, recent_from, stamp) = match (mine, theirs) {
            (Some(a), Some(b)) if same(current, a, &repo.main_root, b) => (
                DocSource::Main,
                &repo.main_root,
                b,
                a.mtime_ms.min(b.mtime_ms),
                format!("{}|{}", a.stamp, b.stamp),
            ),
            (Some(a), Some(b)) => {
                let stamp = format!("{}|{}", a.stamp, b.stamp);
                if a.mtime_ms >= b.mtime_ms {
                    (here_source, current, a, a.mtime_ms, stamp)
                } else {
                    (DocSource::Main, &repo.main_root, b, b.mtime_ms, stamp)
                }
            }
            (Some(a), None) => (here_source, current, a, a.mtime_ms, a.stamp.clone()),
            (None, Some(b)) => (
                DocSource::Main,
                &repo.main_root,
                b,
                b.mtime_ms,
                b.stamp.clone(),
            ),
            (None, None) => continue,
        };
        // A new worktree gives every file a new date: only what the branch changed is recent among the versioned.
        let touched = !versioned || (changed.contains_key(key) && !of_repo);
        candidates.push(Candidate {
            entry: DocEntry {
                path: key.clone(),
                old_path: changed.get(key).cloned().flatten(),
                source,
                matches: false,
                changed: changed.contains_key(key) && !of_repo,
                recent_ms: touched.then_some(recent_from),
                not_in_main: false,
                stamp,
                versioned,
            },
            root: root.clone(),
            rel: copy.rel.clone(),
        });
    }
    let ignorable: Vec<&str> = candidates
        .iter()
        .filter(|c| c.entry.source == DocSource::Worktree && !c.entry.versioned)
        .map(|c| c.rel.as_str())
        .collect();
    let ignored = ignored_among(git, current, &ignorable)?;
    let names = Names::of(repo, changes);
    let mut entries: Vec<DocEntry> = candidates
        .into_iter()
        .map(|c| {
            let mut entry = c.entry;
            entry.not_in_main = entry.source == DocSource::Worktree
                && !entry.versioned
                && ignored.contains(&entry.path);
            if !names.is_empty() {
                // Only by its path: there can be hundreds, and what they say is about the whole project.
                let header = if is_document(&entry.path, entry.versioned) {
                    header(&c.root, &c.rel)
                } else {
                    String::new()
                };
                entry.matches = names.match_with(&entry.path, &header);
            }
            entry
        })
        .collect();
    entries.sort_by(|a, b| {
        (
            !a.matches,
            a.recent_ms.is_none(),
            Reverse(a.recent_ms),
            &a.path,
        )
            .cmp(&(
                !b.matches,
                b.recent_ms.is_none(),
                Reverse(b.recent_ms),
                &b.path,
            ))
    });
    Ok(entries)
}

/// The top folder of the checkout `source` names.
pub fn root_of(repo: &Repo, source: DocSource) -> PathBuf {
    match source {
        DocSource::Worktree => repo.current.root.clone(),
        DocSource::Main => repo.main_root.clone(),
    }
}

/// The text of a document, as it is in the checkout `source` names.
pub fn doc_view(repo: &Repo, path: &str, source: DocSource) -> Result<DocView> {
    let root = root_of(repo, source);
    inside(&root, path)?;
    match read_text(&root, &composed(path))? {
        Some(text) => Ok(DocView { text }),
        None => bail!("{path:?} is not a document that can be read"),
    }
}

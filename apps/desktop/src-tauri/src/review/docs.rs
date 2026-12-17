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
use super::file::{check_base, inside, read_disk, Disk, WHOLE_FILE_LIMIT};
use super::git::{Git, EXACT_NAMES};
use anyhow::{bail, Context, Result};
use kyra_gitdir::Repo;
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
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
/// What the baselines of one lane may hold, in text.
const BASELINE_LIMIT: usize = 8 * 1024 * 1024;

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
    /// Git tracks it in the reviewed checkout. Kept off the wire: it only decides what the first open remembers.
    #[serde(skip)]
    pub versioned: bool,
}

/// What a document is compared with.
#[derive(Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Against {
    /// The text it had where the branch left the main branch.
    Base,
    /// The copy in the main checkout.
    Main,
    /// The copy in the reviewed checkout.
    Worktree,
    /// The text seen when the lane's review first opened.
    Opened,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct DocView {
    pub text: String,
    /// `None`: there is nothing to compare with, so nothing is highlighted.
    pub before: Option<String>,
    pub against: Option<Against>,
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

fn decomposed(text: &str) -> String {
    text.nfd().collect()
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

/// Does git track `rel` in `root`?
fn is_tracked(git: &Git, root: &Path, rel: &str) -> Result<bool> {
    let (together, apart) = (composed(rel), decomposed(rel));
    let paths = [together.as_bytes(), apart.as_bytes()];
    let paths = if together == apart {
        &paths[..1]
    } else {
        &paths[..]
    };
    let out = git.run_on(root, &exact(&["ls-files", "-z", "--"]), paths)?;
    Ok(!out.is_empty())
}

/// The text of `rel` at `base`, or `None` when the base has no such file. Only what fits in `WHOLE_FILE_LIMIT`.
fn text_at(git: &Git, root: &Path, base: &str, rel: &str) -> Result<Option<String>> {
    for name in [composed(rel), decomposed(rel)] {
        let listed = git.run_on(
            root,
            &exact(&["ls-tree", "-z", base, "--"]),
            &[name.as_bytes()],
        )?;
        // "<mode> blob <id>\t<path>", one record per match.
        let id = listed.split(|byte| *byte == 0).find_map(|record| {
            let (info, path) = record.split_at(record.iter().position(|b| *b == b'\t')?);
            let info = lossy(info);
            let mut fields = info.split(' ');
            let (kind, id) = (fields.nth(1)?, fields.next()?);
            (kind == "blob" && &path[1..] == name.as_bytes()).then(|| id.to_owned())
        });
        if let Some(id) = id {
            let head = git.run_head(root, &["cat-file", "blob", &id], WHOLE_FILE_LIMIT as usize)?;
            return Ok(Some(lossy(&head.bytes)));
        }
    }
    Ok(None)
}

/// A document, and what it is compared with. A versioned one is compared with the base; an unversioned one with its
/// copy in the other checkout, else with `opened`: the text seen when the lane's review first opened (`Some("")` for
/// one born after that), or `None` when that is not known. `old_path` is where a renamed document was, so it does not
/// show as all new.
pub fn doc_view(
    git: &Git,
    repo: &Repo,
    base: &str,
    entry_path: &str,
    old_path: Option<&str>,
    source: DocSource,
    opened: Option<&str>,
) -> Result<DocView> {
    check_base(base)?;
    let root = root_of(repo, source);
    inside(&root, entry_path)?;
    if let Some(old) = old_path {
        inside(&root, old)?;
    }
    let rel = composed(entry_path);
    let Some(text) = read_text(&root, &rel)? else {
        bail!("{entry_path:?} is not a document that can be read");
    };
    let reviewed = root == repo.current.root;
    if reviewed && is_tracked(git, &root, &rel)? {
        let mut before = text_at(git, &root, base, &rel)?;
        if before.is_none() {
            before = old_path
                .map(|old| text_at(git, &root, base, &composed(old)))
                .transpose()?
                .flatten();
        }
        return Ok(DocView {
            text,
            before: Some(before.unwrap_or_default()),
            against: Some(Against::Base),
        });
    }
    let (other, against) = match source {
        DocSource::Worktree => (repo.main_root.clone(), Against::Main),
        DocSource::Main => (repo.current.root.clone(), Against::Worktree),
    };
    let copy = if other == root {
        None
    } else {
        read_text(&other, &rel).ok().flatten()
    };
    let (before, against) = match (copy, opened) {
        (Some(copy), _) => (Some(copy), Some(against)),
        (None, Some(opened)) => (Some(opened.to_owned()), Some(Against::Opened)),
        (None, None) => (None, None),
    };
    Ok(DocView {
        text,
        before,
        against,
    })
}

/// What one lane's checkout held when its review first opened: the text of each unversioned document.
#[derive(Default)]
pub struct Opened {
    texts: BTreeMap<String, String>,
    /// Documents that were there, whose text was not kept. They are unknown, not new.
    unkept: BTreeSet<String>,
}

impl Opened {
    /// Reads the unversioned documents of `entries` from where each is shown.
    pub fn read(repo: &Repo, entries: &[DocEntry]) -> Opened {
        let mut opened = Opened::default();
        for entry in entries.iter().filter(|entry| !entry.versioned) {
            match read_text(&root_of(repo, entry.source), &entry.path) {
                Ok(Some(text)) => {
                    opened.texts.insert(entry.path.clone(), text);
                }
                _ => {
                    opened.unkept.insert(entry.path.clone());
                }
            }
        }
        opened
    }
}

/// Text of every unversioned document when a lane's review first opened; at most 8 MiB per lane. Kept in memory, per
/// lane and checkout, until `forget`.
#[derive(Default)]
pub struct Baselines {
    lanes: HashMap<String, LaneBaselines>,
}

#[derive(Default)]
struct LaneBaselines {
    roots: HashMap<PathBuf, Opened>,
    bytes: usize,
}

impl Baselines {
    /// Has this lane's review opened this checkout before?
    pub fn knows(&self, lane: &str, root: &Path) -> bool {
        self.lanes
            .get(lane)
            .is_some_and(|lane| lane.roots.contains_key(root))
    }

    /// Remembers what the first open saw, unless one is known. What does not fit in the lane's cap is unknown.
    pub fn keep(&mut self, lane: &str, root: &Path, mut opened: Opened) {
        let lane = self.lanes.entry(lane.to_owned()).or_default();
        if lane.roots.contains_key(root) {
            return;
        }
        let texts = std::mem::take(&mut opened.texts);
        for (path, text) in texts {
            if lane.bytes + text.len() <= BASELINE_LIMIT {
                lane.bytes += text.len();
                opened.texts.insert(path, text);
            } else {
                opened.unkept.insert(path);
            }
        }
        lane.roots.insert(root.to_owned(), opened);
    }

    /// The text `path` had at the first open: `Some("")` when it was not there, `None` when that is not known.
    pub fn text_at_open(&self, lane: &str, root: &Path, path: &str) -> Option<String> {
        let opened = self.lanes.get(lane)?.roots.get(root)?;
        let path = composed(path);
        if opened.unkept.contains(&path) {
            return None;
        }
        Some(opened.texts.get(&path).cloned().unwrap_or_default())
    }

    pub fn forget(&mut self, lane: &str) {
        self.lanes.remove(lane);
    }

    /// Starts `root`'s first-open texts again, for every lane: they are seen anew at the next listing.
    pub fn forget_root(&mut self, root: &Path) {
        for lane in self.lanes.values_mut() {
            if let Some(opened) = lane.roots.remove(root) {
                lane.bytes -= opened.texts.values().map(String::len).sum::<usize>();
            }
        }
    }
}

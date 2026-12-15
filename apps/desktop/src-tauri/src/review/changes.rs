//! What a branch changed: from where it left the main branch up to what is on disk, untracked files included.

use super::file::{is_binary, open_regular, WHOLE_FILE_LIMIT};
use super::git::Git;
use anyhow::{Context, Result};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Keeps a diff to what the list reads: no color, whole paths, a submodule as its two commit ids whatever
/// uncommitted work it holds, and one algorithm. Naming it matters even though it is git's default: a configured one
/// changes the counts, and git keeps the one of a file's driver for every file after it.
pub(super) const DIFF_FLAGS: [&str; 5] = [
    "--no-color",
    "--no-relative",
    "--submodule=short",
    IGNORE_DIRTY,
    "--diff-algorithm=myers",
];
/// The renames the list finds: git's own defaults, whatever the config says.
const RENAMES: [&str; 2] = ["-M", "-l1000"];
/// Uncommitted work inside a submodule is not a change of this repo; a new commit checked out in it is.
const IGNORE_DIRTY: &str = "--ignore-submodules=dirty";
/// The main-branch candidates after `origin/HEAD`, best first.
const MAIN_REFS: [&str; 4] = [
    "refs/remotes/origin/main",
    "refs/remotes/origin/master",
    "refs/heads/main",
    "refs/heads/master",
];

/// The most one listing reads of untracked files, in path order. The first file that does not fit has no count, nor do
/// the ones after it, except empty files and links, which are not read.
pub const UNTRACKED_BUDGET: u64 = 64 * 1024 * 1024;

#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Base {
    pub commit: String,
    /// `None`: only uncommitted changes are shown.
    pub label: Option<String>,
}

#[derive(Serialize, Debug, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum ChangeKind {
    Added,
    Modified,
    Deleted,
    Renamed,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ChangedFile {
    pub path: String,
    pub old_path: Option<String>,
    pub kind: ChangeKind,
    pub uncommitted: bool,
    /// `None` for a binary, a file that cannot be read, or an untracked file over `WHOLE_FILE_LIMIT` or past
    /// `UNTRACKED_BUDGET`.
    pub added: Option<u32>,
    pub removed: Option<u32>,
    /// Changes whenever the file on disk does: "<mtime ns>:<size>", or "gone".
    pub stamp: String,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Changes {
    pub base: Base,
    /// Sorted by path.
    pub files: Vec<ChangedFile>,
}

/// Does `reference` name a commit? "Missing" is an answer; a git that cannot run is an error.
fn resolves(git: &Git, root: &Path, reference: &str) -> Result<bool> {
    let spec = format!("{reference}^{{commit}}");
    let out = git.run_with(
        root,
        &["rev-parse", "--verify", "--quiet", &spec],
        &[],
        &[0, 1],
    )?;
    Ok(!out.is_empty())
}

fn text(bytes: Vec<u8>) -> Option<String> {
    let text = String::from_utf8_lossy(&bytes).trim().to_owned();
    (!text.is_empty()).then_some(text)
}

/// The id of the empty tree, which depends on the repo's hash algorithm.
pub(super) fn empty_tree(git: &Git, root: &Path) -> Result<String> {
    let out = git.run_with(root, &["hash-object", "-t", "tree", "--stdin"], &[], &[0])?;
    Ok(text(out).unwrap_or_default())
}

/// First main-branch candidate that exists: `origin/HEAD`'s target, else the usual names.
fn main_ref(git: &Git, root: &Path) -> Result<Option<String>> {
    let origin_head = git.run_with(
        root,
        &["symbolic-ref", "--quiet", "refs/remotes/origin/HEAD"],
        &[],
        &[0, 1],
    )?;
    // A dangling `origin/HEAD` (its target is gone) falls through to the next candidate.
    let target = text(origin_head).filter(|t| t.starts_with("refs/remotes/"));
    for candidate in target.iter().map(String::as_str).chain(MAIN_REFS) {
        if resolves(git, root, candidate)? {
            return Ok(Some(candidate.to_owned()));
        }
    }
    Ok(None)
}

pub fn base(git: &Git, root: &Path) -> Result<Base> {
    if !resolves(git, root, "HEAD")? {
        return Ok(Base {
            commit: empty_tree(git, root)?,
            label: None,
        });
    }
    let only_loose = || Base {
        commit: "HEAD".to_owned(),
        label: None,
    };
    let Some(main) = main_ref(git, root)? else {
        return Ok(only_loose());
    };
    let current = text(git.run_with(root, &["symbolic-ref", "--quiet", "HEAD"], &[], &[0, 1])?);
    if current.as_deref() == Some(main.as_str()) {
        return Ok(only_loose());
    }
    let merge_base = git.run_with(root, &["merge-base", "HEAD", &main], &[], &[0, 1])?;
    let Some(commit) = text(merge_base) else {
        return Ok(only_loose());
    };
    let label = main
        .strip_prefix("refs/remotes/")
        .or_else(|| main.strip_prefix("refs/heads/"))
        .unwrap_or(&main);
    Ok(Base {
        commit,
        label: Some(label.to_owned()),
    })
}

pub fn changes(git: &Git, root: &Path) -> Result<Changes> {
    let base = base(git, root)?;
    let loose = uncommitted_paths(git, root)?;
    let untracked = untracked_paths(git, root)?;
    let entries = diff_entries(git, root, &[RENAMES[0], RENAMES[1], &base.commit, "--"])?;
    // Deleted from the index but present on disk: a modification, or nothing if the file is the base's.
    let lost: Vec<&Entry> = entries
        .iter()
        .filter(|entry| entry.kind == ChangeKind::Deleted && untracked.contains(&entry.path))
        .collect();
    let mut recreated = recreated(git, root, &lost)?;
    let known: HashSet<Vec<u8>> = entries.iter().map(|entry| entry.path.clone()).collect();
    let mut files = Vec::new();
    for mut entry in entries {
        let mut uncommitted = loose.contains(&entry.path);
        match recreated.remove(&entry.path) {
            Some(Recreated::Same) => continue,
            Some(Recreated::Changed(counts)) => {
                (entry.kind, entry.counts, uncommitted) = (ChangeKind::Modified, counts, true);
            }
            None => {}
        }
        files.push(ChangedFile {
            path: lossy(&entry.path),
            old_path: entry.old_path.as_deref().map(lossy),
            kind: entry.kind,
            uncommitted,
            added: entry.counts.0,
            removed: entry.counts.1,
            stamp: stamp(&on_disk(root, &entry.path)),
        });
    }
    let mut budget = UNTRACKED_BUDGET;
    for path in untracked.iter().filter(|path| !known.contains(*path)) {
        let abs = on_disk(root, path);
        let added = match untracked_lines(&abs, &mut budget) {
            Ok(lines) => lines,
            // Gone since git listed it: nothing left to show.
            Err(error) if is_gone(&error) => continue,
            Err(_) => None,
        };
        files.push(ChangedFile {
            path: lossy(path),
            old_path: None,
            kind: ChangeKind::Added,
            uncommitted: true,
            added,
            removed: added.map(|_| 0),
            stamp: stamp(&abs),
        });
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(Changes { base, files })
}

/// Lines added and removed; `None` where git says binary.
type Counts = (Option<u32>, Option<u32>);

pub(super) struct Entry {
    /// The exact bytes git printed, as names need not be UTF-8.
    pub(super) path: Vec<u8>,
    old_path: Option<Vec<u8>>,
    pub(super) kind: ChangeKind,
    /// The old side: its mode, and its id in hexadecimal.
    old_mode: u32,
    old_id: Vec<u8>,
    /// The new side is a submodule.
    pub(super) is_submodule: bool,
    /// The new side is the file on disk; otherwise the index answers for it (nothing changed since, or git was
    /// told not to look).
    pub(super) on_disk: bool,
    counts: Counts,
}

/// The raw records `diff --raw --no-abbrev -z` prints first (`:<modes> <ids> <status>`, then the path, or two for a
/// rename), and what follows them.
pub(super) fn raw_entries(out: &[u8]) -> (Vec<Entry>, &[u8]) {
    fn token<'a>(rest: &mut &'a [u8]) -> &'a [u8] {
        let end = rest.iter().position(|b| *b == 0).unwrap_or(rest.len());
        let (head, tail) = rest.split_at(end);
        *rest = tail.strip_prefix(&[0]).unwrap_or(tail);
        head
    }
    let mut rest = out;
    let mut entries = Vec::new();
    // A path never starts a record: each raw record consumes its own path tokens before the next one is read.
    while rest.starts_with(b":") {
        let record = token(&mut rest);
        // `:<old mode> <new mode> <old id> <new id> <status>`; an id of zeros is content git has not stored.
        let fields: Vec<&[u8]> = record[1..].split(|b| *b == b' ').collect();
        let field = |at: usize| fields.get(at).copied().unwrap_or_default();
        let status = field(4).first().copied().unwrap_or(b'M');
        let first = token(&mut rest).to_vec();
        let (path, old_path) = match status {
            b'R' | b'C' => (token(&mut rest).to_vec(), Some(first)),
            _ => (first, None),
        };
        let kind = match status {
            b'A' => ChangeKind::Added,
            b'D' => ChangeKind::Deleted,
            b'R' => ChangeKind::Renamed,
            _ => ChangeKind::Modified,
        };
        entries.push(Entry {
            path,
            old_path,
            kind,
            old_mode: std::str::from_utf8(field(0))
                .ok()
                .and_then(|mode| u32::from_str_radix(mode, 8).ok())
                .unwrap_or(0),
            old_id: field(2).to_vec(),
            is_submodule: field(1) == b"160000",
            on_disk: field(3).iter().all(|b| *b == b'0'),
            counts: (None, None),
        });
    }
    (entries, rest)
}

/// The entries of `diff --raw --numstat -z <what>`: raw records, followed by numstat records
/// (`<added>\t<removed>\t<path>`, or an empty path then two for a rename).
fn diff_entries(git: &Git, root: &Path, what: &[&str]) -> Result<Vec<Entry>> {
    let mut args = vec!["diff", "--raw", "--no-abbrev", "--numstat", "-z"];
    args.extend(DIFF_FLAGS);
    args.extend(what);
    let out = git.run(root, &args)?;
    let (mut entries, rest) = raw_entries(&out);
    let mut tokens = rest.split(|b| *b == 0).filter(|t| !t.is_empty());
    let mut counts = HashMap::new();
    while let Some(record) = tokens.next() {
        let mut parts = record.splitn(3, |b| *b == b'\t');
        let (added, removed, path) = (parts.next(), parts.next(), parts.next().unwrap_or_default());
        let path = if path.is_empty() {
            tokens.next(); // the old name; counts are keyed by the new one
            tokens.next().unwrap_or_default()
        } else {
            path
        };
        counts.insert(path, (count(added), count(removed)));
    }
    // Without a numstat record the content is the base's and only the timestamp differs (`diff` still lists it
    // when it may not refresh the index): not a change.
    entries.retain_mut(|entry| match counts.get(entry.path.as_slice()) {
        Some(found) => {
            entry.counts = *found;
            true
        }
        None => false,
    });
    Ok(entries)
}

/// Does the list see `path` as deleted? Not when git paired it with the new name of a rename: then whatever is at
/// `path` now is a file of its own. Only the whole diff knows.
pub(super) fn is_deleted(git: &Git, root: &Path, commit: &str, path: &[u8]) -> Result<bool> {
    let mut args = vec!["diff", "--raw", "--no-abbrev", "-z"];
    args.extend(DIFF_FLAGS);
    args.extend(RENAMES);
    args.extend([commit, "--"]);
    let out = git.run(root, &args)?;
    let (entries, _) = raw_entries(&out);
    Ok(entries
        .iter()
        .any(|entry| entry.kind == ChangeKind::Deleted && entry.path == path))
}

/// What a file the index lost is next to the base.
enum Recreated {
    Same,
    Changed(Counts),
}

/// The `lost` entries that are on disk, compared with the base in a single run. One that went away since has no
/// answer here.
fn recreated(git: &Git, root: &Path, lost: &[&Entry]) -> Result<HashMap<Vec<u8>, Recreated>> {
    let (mut readable, mut closed) = readable(root, lost);
    let compared = compare(git, root, &readable).or_else(|error| {
        // Git fails as a whole for one file it cannot read: did one go away, or close, since it was looked at?
        let before = readable.len();
        (readable, closed) = self::readable(root, lost);
        if readable.len() == before {
            return Err(error);
        }
        compare(git, root, &readable)
    })?;
    let mut found = HashMap::new();
    for entry in readable {
        found.insert(entry.path.clone(), Recreated::Same);
    }
    // A file that cannot be read has no counts; the rest of the list does not depend on it.
    for entry in closed {
        found.insert(entry.path.clone(), Recreated::Changed((None, None)));
    }
    for entry in compared {
        if entry.kind == ChangeKind::Deleted {
            found.remove(&entry.path);
        } else {
            found.insert(entry.path, Recreated::Changed(entry.counts));
        }
    }
    Ok(found)
}

fn compare(git: &Git, root: &Path, files: &[&Entry]) -> Result<Vec<Entry>> {
    if files.is_empty() {
        return Ok(Vec::new());
    }
    let index = BaseIndex::new(git, files)?;
    diff_entries(&index.git, root, &["--no-renames", "--"])
}

/// Splits `entries` into those git will be able to read on disk and those it will not; one that is gone is in
/// neither.
fn readable<'a>(root: &Path, entries: &[&'a Entry]) -> (Vec<&'a Entry>, Vec<&'a Entry>) {
    let (mut readable, mut closed) = (Vec::new(), Vec::new());
    for entry in entries {
        let path = on_disk(root, &entry.path);
        let opened = fs::symlink_metadata(&path).and_then(|meta| match meta.is_file() {
            true => open_regular(&path).map(drop),
            false => Ok(()),
        });
        match opened {
            Ok(()) => readable.push(*entry),
            Err(error) if is_gone(&error) => {}
            Err(_) => closed.push(*entry),
        }
    }
    (readable, closed)
}

/// An index of its own, outside the repo, that holds some files as the base has them. With it git compares those
/// files with the disk as it does any tracked one: mode, type, filters and attributes included. It is written here
/// and not by `git update-index`, which can run the author's hooks and write into the repo (`core.splitIndex`).
pub(super) struct BaseIndex {
    path: PathBuf,
    /// Reads this index.
    pub(super) git: Git,
}

impl BaseIndex {
    /// `files` are entries whose old side is the base.
    pub(super) fn new(git: &Git, files: &[&Entry]) -> Result<BaseIndex> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let next = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("kyra-index-{}-{next}", std::process::id()));
        // Left by a process that was killed and had this one's id.
        let _ = fs::remove_file(&path);
        let mut file = File::options()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .context("could not create a temporary index")?;
        // From here on, dropping it removes the file.
        let index = BaseIndex {
            git: git.with_index(&path),
            path,
        };
        file.write_all(&index_of(files)?)
            .context("could not write a temporary index")?;
        Ok(index)
    }
}

impl Drop for BaseIndex {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// Git's index format, version 2 (gitformat-index). The times and sizes are zero, so git reads every file instead of
/// trusting them.
fn index_of(files: &[&Entry]) -> Result<Vec<u8>> {
    // Git wants the entries in the order of their names.
    let files: BTreeMap<&[u8], &Entry> = files.iter().map(|f| (f.path.as_slice(), *f)).collect();
    let mut out = b"DIRC".to_vec();
    out.extend(2u32.to_be_bytes());
    out.extend(u32::try_from(files.len())?.to_be_bytes());
    let mut id_len = 0;
    for (name, entry) in files {
        let id = entry
            .old_id
            .chunks(2)
            .map(|pair| Ok(u8::from_str_radix(std::str::from_utf8(pair)?, 16)?))
            .collect::<Result<Vec<u8>>>()?;
        id_len = id.len();
        let start = out.len();
        // Times, device and inode, then the mode, then owner and size.
        out.extend([0; 24]);
        out.extend(entry.old_mode.to_be_bytes());
        out.extend([0; 12]);
        out.extend(id);
        // The flags hold the length of the name, or all ones when it does not fit.
        out.extend((name.len().min(0xfff) as u16).to_be_bytes());
        out.extend(name);
        // One to eight zeros, up to a multiple of eight.
        let len = out.len() - start;
        out.resize(start + (len / 8 + 1) * 8, 0);
    }
    // The checksum: zeros say there is none.
    out.resize(out.len() + id_len, 0);
    Ok(out)
}

/// `-` is git's "binary".
fn count(field: Option<&[u8]>) -> Option<u32> {
    std::str::from_utf8(field?).ok()?.parse().ok()
}

fn lossy(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn on_disk(root: &Path, path: &[u8]) -> PathBuf {
    root.join(OsStr::from_bytes(path))
}

/// The name, or a folder on the way to it, is not there any more.
fn is_gone(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
    )
}

/// Every path with a change that is not committed: staged, unstaged or untracked.
fn uncommitted_paths(git: &Git, root: &Path) -> Result<HashSet<Vec<u8>>> {
    let out = git.run(
        root,
        &[
            "status",
            "--porcelain=v2",
            "-z",
            "--untracked-files=all",
            "--no-renames",
            IGNORE_DIRTY,
        ],
    )?;
    // With `--no-renames` every record is one token: `1 <XY> ...` and `u <XY> ...` end in the path, `? <path>`.
    let paths = out.split(|b| *b == 0).filter_map(|record| {
        let fields = match record.first()? {
            b'1' => 9,
            b'u' => 11,
            b'?' => 2,
            _ => return None,
        };
        record
            .splitn(fields, |b| *b == b' ')
            .nth(fields - 1)
            .map(<[u8]>::to_vec)
    });
    Ok(paths.collect())
}

/// Untracked files that are not ignored; a folder (a nested repo) is not a file.
fn untracked_paths(git: &Git, root: &Path) -> Result<BTreeSet<Vec<u8>>> {
    let out = git.run(root, &["ls-files", "-o", "--exclude-standard", "-z"])?;
    Ok(out
        .split(|b| *b == 0)
        .filter(|name| !name.is_empty() && !name.ends_with(b"/"))
        .map(<[u8]>::to_vec)
        .collect())
}

/// Lines in an untracked file: a symlink is its target path and is never followed; a binary, a file over `WHOLE_FILE_LIMIT`
/// or bigger than what is left of `budget`, or anything that is not a regular file has no count.
fn untracked_lines(path: &Path, budget: &mut u64) -> io::Result<Option<u32>> {
    let meta = fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() {
        return Ok(count_lines(fs::read_link(path)?.as_os_str().as_bytes()));
    }
    if !meta.is_file() || meta.len() > WHOLE_FILE_LIMIT {
        return Ok(None);
    }
    // The first file that does not fit ends it for all but empty ones, so that which files have counts follows from
    // their order and sizes alone.
    let left = budget.checked_sub(meta.len());
    *budget = left.unwrap_or(0);
    if left.is_none() {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    open_regular(path)?
        .take(WHOLE_FILE_LIMIT + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > WHOLE_FILE_LIMIT || is_binary(&bytes) {
        return Ok(None);
    }
    Ok(count_lines(&bytes))
}

fn count_lines(bytes: &[u8]) -> Option<u32> {
    let newlines = bytes.iter().filter(|b| **b == b'\n').count();
    let unterminated = bytes.last().is_some_and(|last| *last != b'\n');
    u32::try_from(newlines + usize::from(unterminated)).ok()
}

/// "<mtime ns>:<size>" of the entry itself (a link is not followed), or "gone".
fn stamp(path: &Path) -> String {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            let nanos = i128::from(meta.mtime()) * 1_000_000_000 + i128::from(meta.mtime_nsec());
            format!("{nanos}:{}", meta.len())
        }
        Err(_) => "gone".to_owned(),
    }
}

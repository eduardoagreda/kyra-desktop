//! What a branch changed: from where it left the main branch up to what is on disk, untracked files included.

use super::file::WHOLE_FILE_LIMIT;
use super::git::Git;
use anyhow::Result;
use serde::Serialize;
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

/// Git's own test for binary: a NUL in the first 8000 bytes.
const BINARY_SNIFF: usize = 8000;
/// Keeps a diff to what the list reads: no user-configured external tool, no filter, no color, whole paths,
/// a submodule as its two commit ids whatever uncommitted work it holds, and one algorithm. Naming it matters even
/// though it is git's default: a configured one changes the counts, and git keeps the one of a file's driver for
/// every file after it.
pub(super) const DIFF_FLAGS: [&str; 7] = [
    "--no-ext-diff",
    "--no-textconv",
    "--no-color",
    "--no-relative",
    "--submodule=short",
    IGNORE_DIRTY,
    "--diff-algorithm=myers",
];
/// Uncommitted work inside a submodule is not a change of this repo; a new commit checked out in it is.
const IGNORE_DIRTY: &str = "--ignore-submodules=dirty";
/// The main-branch candidates after `origin/HEAD`, best first.
const MAIN_REFS: [&str; 4] = [
    "refs/remotes/origin/main",
    "refs/remotes/origin/master",
    "refs/heads/main",
    "refs/heads/master",
];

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
    /// `None` for a binary, or an untracked file over `WHOLE_FILE_LIMIT`.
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
    let mut files = BTreeMap::new();
    // Untracked paths the diff already accounts for, as a deletion that is really a new version.
    let mut recreated = HashSet::new();
    for mut entry in diff_entries(git, root, &base.commit)? {
        let mut uncommitted = loose.contains(&entry.path);
        if entry.kind == ChangeKind::Deleted && untracked.contains(&entry.path) {
            // Deleted from the index but present on disk: a modification, or nothing if the content is the base's.
            recreated.insert(entry.path.clone());
            let counts = match recreated_counts(git, root, &base.commit, &entry.path) {
                Ok(Some(counts)) => Some(counts),
                Ok(None) => continue,
                // Gone since git listed it: deleted after all.
                Err(_) if fs::symlink_metadata(root.join(&entry.path)).is_err() => None,
                // A file that cannot be read has no counts; the rest of the list does not depend on it.
                Err(_) => Some((None, None)),
            };
            if let Some((added, removed)) = counts {
                (entry.kind, entry.added, entry.removed, uncommitted) =
                    (ChangeKind::Modified, added, removed, true);
            }
        }
        let stamp = stamp(&root.join(&entry.path));
        files.insert(
            entry.path.clone(),
            ChangedFile {
                path: entry.path,
                old_path: entry.old_path,
                kind: entry.kind,
                uncommitted,
                added: entry.added,
                removed: entry.removed,
                stamp,
            },
        );
    }
    for path in untracked {
        if files.contains_key(&path) || recreated.contains(&path) {
            continue;
        }
        let abs = root.join(&path);
        let added = match untracked_lines(&abs) {
            Ok(lines) => lines,
            // Gone since git listed it: nothing left to show.
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(_) => None,
        };
        let stamp = stamp(&abs);
        let removed = added.map(|_| 0);
        let file = ChangedFile {
            path: path.clone(),
            old_path: None,
            kind: ChangeKind::Added,
            uncommitted: true,
            added,
            removed,
            stamp,
        };
        files.insert(path, file);
    }
    Ok(Changes {
        base,
        files: files.into_values().collect(),
    })
}

pub(super) struct Entry {
    pub(super) path: String,
    pub(super) old_path: Option<String>,
    pub(super) kind: ChangeKind,
    /// The new side is a submodule.
    pub(super) is_submodule: bool,
    /// The new side is the file on disk; otherwise the index answers for it (nothing changed since, or git was
    /// told not to look).
    pub(super) on_disk: bool,
    added: Option<u32>,
    removed: Option<u32>,
}

/// The raw records `diff --raw -z` prints first (`:<modes> <ids> <status>`, then the path, or two for a rename),
/// and what follows them.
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
        let status = record
            .rsplit(|b| *b == b' ')
            .next()
            .and_then(|s| s.first())
            .copied()
            .unwrap_or(b'M');
        // `:<old mode> <new mode> <old id> <new id> <status>`; an id of zeros is content git has not stored.
        let mut fields = record.split(|b| *b == b' ').skip(1);
        let is_submodule = fields.next() == Some(b"160000");
        let on_disk = fields
            .nth(1)
            .is_some_and(|id| id.iter().all(|b| *b == b'0'));
        let first = lossy(token(&mut rest));
        let (path, old_path) = match status {
            b'R' | b'C' => (lossy(token(&mut rest)), Some(first)),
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
            is_submodule,
            on_disk,
            added: None,
            removed: None,
        });
    }
    (entries, rest)
}

/// `diff --raw --numstat -z` against `commit`: raw records, followed by numstat records
/// (`<added>\t<removed>\t<path>`, or an empty path then two for a rename).
fn diff_entries(git: &Git, root: &Path, commit: &str) -> Result<Vec<Entry>> {
    let mut args = vec!["diff", "--raw", "--numstat", "-z"];
    args.extend(DIFF_FLAGS);
    args.extend(["-M", commit, "--"]);
    let out = git.run(root, &args)?;
    let (mut entries, rest) = raw_entries(&out);
    let mut tokens = rest.split(|b| *b == 0).filter(|t| !t.is_empty());
    let mut next = tokens.next();
    let mut counts = BTreeMap::new();
    while let Some(record) = next {
        let mut parts = record.splitn(3, |b| *b == b'\t');
        let (added, removed, path) = (parts.next(), parts.next(), parts.next().unwrap_or_default());
        let path = if path.is_empty() {
            tokens.next(); // the old name; counts are keyed by the new one
            lossy(tokens.next().unwrap_or_default())
        } else {
            lossy(path)
        };
        counts.insert(path, (count(added), count(removed)));
        next = tokens.next();
    }
    // Without a numstat record the content is the base's and only the timestamp differs (`diff` still lists it
    // when it may not refresh the index): not a change.
    entries.retain_mut(|entry| match counts.get(&entry.path) {
        Some((added, removed)) => {
            (entry.added, entry.removed) = (*added, *removed);
            true
        }
        None => false,
    });
    Ok(entries)
}

/// Does the list see `path` as deleted? Not when git paired it with the new name of a rename: then whatever is at
/// `path` now is a file of its own. Only the whole diff knows.
pub(super) fn is_deleted(git: &Git, root: &Path, commit: &str, path: &str) -> Result<bool> {
    let mut args = vec!["diff", "--raw", "-z"];
    args.extend(DIFF_FLAGS);
    args.extend(["-M", commit, "--"]);
    let out = git.run(root, &args)?;
    let (entries, _) = raw_entries(&out);
    Ok(entries
        .iter()
        .any(|entry| entry.kind == ChangeKind::Deleted && entry.path == path))
}

/// Counts of the file on disk against its content at `commit`; `None` when they are the same.
fn recreated_counts(
    git: &Git,
    root: &Path,
    commit: &str,
    path: &str,
) -> Result<Option<(Option<u32>, Option<u32>)>> {
    let out = base_against_disk(git, root, commit, path, &["--numstat", "-z"])?;
    let Some(record) = out.split(|b| *b == 0).find(|t| !t.is_empty()) else {
        return Ok(None);
    };
    let mut fields = record.split(|b| *b == b'\t');
    Ok(Some((count(fields.next()), count(fields.next()))))
}

/// `path` at `commit` against the file on disk, printed as `format` says. A path the index no longer knows
/// (deleted in a commit, then recreated) is read this way by the list and by the file view alike. Empty
/// when the content is the same. A submodule's content is the line git prints for it. `-` reads one side from
/// stdin: the base content never touches the disk.
pub(super) fn base_against_disk(
    git: &Git,
    root: &Path,
    commit: &str,
    path: &str,
    format: &[&str],
) -> Result<Vec<u8>> {
    // `<mode> commit <id>\t<name>`: the commit itself is not in this repo.
    let entry = git.run(root, &["ls-tree", "-z", commit, "--", path])?;
    let mut fields = entry.split(|b| b" \t".contains(b)).skip(1);
    let base = match (fields.next(), fields.next()) {
        (Some(b"commit"), Some(id)) => [b"Subproject commit ", id, b"\n"].concat(),
        _ => git.run(root, &["cat-file", "blob", &format!("{commit}:{path}")])?,
    };
    // A lone `-` would read as stdin.
    let disk = if path == "-" { "./-" } else { path };
    let mut args = vec!["diff", "--no-index"];
    args.extend(format);
    args.extend(DIFF_FLAGS);
    args.extend(["--", "-", disk]);
    // Exit 1 means "there are differences".
    git.run_with(root, &args, &base, &[0, 1])
}

/// `-` is git's "binary".
fn count(field: Option<&[u8]>) -> Option<u32> {
    std::str::from_utf8(field?).ok()?.parse().ok()
}

fn lossy(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// Every path with a change that is not committed: staged, unstaged or untracked.
fn uncommitted_paths(git: &Git, root: &Path) -> Result<HashSet<String>> {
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
            .map(lossy)
    });
    Ok(paths.collect())
}

/// Untracked files that are not ignored; a folder (a nested repo) is not a file.
fn untracked_paths(git: &Git, root: &Path) -> Result<HashSet<String>> {
    let out = git.run(root, &["ls-files", "-o", "--exclude-standard", "-z"])?;
    Ok(out
        .split(|b| *b == 0)
        .filter(|name| !name.is_empty() && !name.ends_with(b"/"))
        .map(lossy)
        .collect())
}

/// Lines in an untracked file: a symlink is one line and is never followed; a binary, a file over `WHOLE_FILE_LIMIT`
/// or anything that is not a regular file has no count.
fn untracked_lines(path: &Path) -> io::Result<Option<u32>> {
    let meta = fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() {
        return Ok(Some(1));
    }
    if !meta.is_file() || meta.len() > WHOLE_FILE_LIMIT {
        return Ok(None);
    }
    // NOFOLLOW: the name may have become a link since the check. NONBLOCK: or a pipe, which would stall.
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let mut bytes = Vec::new();
    file.take(WHOLE_FILE_LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > WHOLE_FILE_LIMIT || bytes[..bytes.len().min(BINARY_SNIFF)].contains(&0)
    {
        return Ok(None);
    }
    let newlines = bytes.iter().filter(|b| **b == b'\n').count();
    let unterminated = bytes.last().is_some_and(|last| *last != b'\n');
    Ok(u32::try_from(newlines + usize::from(unterminated)).ok())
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

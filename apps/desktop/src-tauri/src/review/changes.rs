//! What a branch changed: from where it left the main branch up to what is on disk, untracked files included.
//!
//! Git fails as a whole for one file it cannot compare: one it may not read, whose required filter fails, or whose old
//! content is not on this computer. Then the files are asked for in parts (`Comparison::in_parts`), so that only those
//! are listed without counts.

use super::file::{is_binary, WHOLE_FILE_LIMIT};
use super::git::{Failed, Git, EXACT_NAMES};
use anyhow::{Context, Result};
use kyra_os::files::{
    changed_at, file_clock_now, modified_nanos, open_regular, path_in, path_to_git,
};
use kyra_os::private;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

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
/// The most runs of git one comparison spends on finding the files it cannot compare. What is left then has no counts.
const PARTS: usize = 32;
/// The most bytes of names one run is given. A Mac takes 1 MiB of arguments and environment.
const NAMES_LIMIT: usize = 400 * 1024;
/// Uncommitted work inside a submodule is not a change of this repo; a new commit checked out in it is.
const IGNORE_DIRTY: &str = "--ignore-submodules=dirty";
/// The mode of a submodule.
const SUBMODULE: u32 = 0o160000;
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
    /// The id of a commit, or of the empty tree in a repo without commits. Never a name such as `HEAD`: a commit has to
    /// change it, as it changes what is shown of a file that stays the same on disk.
    pub commit: String,
    /// `None`: only uncommitted changes are shown.
    pub label: Option<String>,
    /// The base is the one Kyra remembered, not the usual one (the merge base with the main branch, or `HEAD` on it).
    pub unusual: bool,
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
    /// `None` for a binary, a file git could not compare, or an untracked file that cannot be read, is over
    /// `WHOLE_FILE_LIMIT` or is past `UNTRACKED_BUDGET`.
    pub added: Option<u32>,
    pub removed: Option<u32>,
    /// Changes whenever the file on disk does: "<mtime ns>:<size>", or "gone".
    pub stamp: String,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Changes {
    pub base: Base,
    /// The commit that was listed (`HEAD`); `None` in a repo without commits.
    pub head: Option<String>,
    /// Sorted by path.
    pub files: Vec<ChangedFile>,
    /// What `docs::only_code` took out of `files`: it is read as a document, and a mark takes it too.
    pub documents: Vec<ChangedFile>,
}

/// The id of the commit `reference` names. "Missing" is an answer; a git that cannot run is an error.
pub(super) fn commit_id(git: &Git, root: &Path, reference: &str) -> Result<Option<String>> {
    let spec = format!("{reference}^{{commit}}");
    let out = git.run_with(
        root,
        &["rev-parse", "--verify", "--quiet", &spec],
        &[],
        &[0, 1],
    )?;
    Ok(text(out))
}

pub(super) fn text(bytes: Vec<u8>) -> Option<String> {
    let text = String::from_utf8_lossy(&bytes).trim().to_owned();
    (!text.is_empty()).then_some(text)
}

/// The id of the empty tree, which depends on the repo's hash algorithm.
pub(super) fn empty_tree(git: &Git, root: &Path) -> Result<String> {
    let out = git.run_with(root, &["hash-object", "-t", "tree", "--stdin"], &[], &[0])?;
    Ok(text(out).unwrap_or_default())
}

/// First main-branch candidate that exists: `origin/HEAD`'s target, else the usual names.
pub(super) fn main_ref(git: &Git, root: &Path) -> Result<Option<String>> {
    let origin_head = git.run_with(
        root,
        &["symbolic-ref", "--quiet", "refs/remotes/origin/HEAD"],
        &[],
        &[0, 1],
    )?;
    // A dangling `origin/HEAD` (its target is gone) falls through to the next candidate.
    let target = text(origin_head).filter(|t| t.starts_with("refs/remotes/"));
    for candidate in target.iter().map(String::as_str).chain(MAIN_REFS) {
        if commit_id(git, root, candidate)?.is_some() {
            return Ok(Some(candidate.to_owned()));
        }
    }
    Ok(None)
}

pub fn base(git: &Git, root: &Path) -> Result<Base> {
    usual(git, root).map(|(base, _)| base)
}

/// The usual base, and the commit `HEAD` names (`None` in a repo without commits).
pub(super) fn usual(git: &Git, root: &Path) -> Result<(Base, Option<String>)> {
    let Some(head) = commit_id(git, root, "HEAD")? else {
        let empty = Base {
            commit: empty_tree(git, root)?,
            label: None,
            unusual: false,
        };
        return Ok((empty, None));
    };
    let base = usual_from(git, root, &head)?;
    Ok((base, Some(head)))
}

fn usual_from(git: &Git, root: &Path, head: &str) -> Result<Base> {
    let only_loose = || Base {
        commit: head.to_owned(),
        label: None,
        unusual: false,
    };
    let Some(main) = main_ref(git, root)? else {
        return Ok(only_loose());
    };
    let current = text(git.run_with(root, &["symbolic-ref", "--quiet", "HEAD"], &[], &[0, 1])?);
    if current.as_deref() == Some(main.as_str()) {
        return Ok(only_loose());
    }
    let merge_base = git.run_with(root, &["merge-base", head, &main], &[], &[0, 1])?;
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
        unusual: false,
    })
}

pub fn changes(git: &Git, root: &Path) -> Result<Changes> {
    let (base, head) = usual(git, root)?;
    list(git, root, base, head)
}

/// What changed since `base`, up to what is on disk.
pub(super) fn list(git: &Git, root: &Path, base: Base, head: Option<String>) -> Result<Changes> {
    let untracked = untracked_paths(git, root)?;
    let started = file_clock_now();
    let loose = uncommitted_paths(git, root, &untracked)?;
    let whole = Comparison::with(git, root, &base.commit);
    let entries = whole.entries()?;
    // Deleted from the index but present on disk: a modification, or nothing if the file is the base's.
    let lost: Vec<&Entry> = entries
        .iter()
        .filter(|entry| entry.kind == ChangeKind::Deleted && untracked.contains(&entry.path))
        .collect();
    let mut recreated = recreated(git, root, &lost)?;
    let touched = touched_binaries(&whole, &entries, &loose, started);
    let known: HashSet<Vec<u8>> = entries.iter().map(|entry| entry.path.clone()).collect();
    let mut files = Vec::new();
    for mut entry in entries {
        if touched.contains(&entry.path) {
            continue;
        }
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
            stamp: stamp_of(root, &entry.path),
        });
    }
    let mut budget = UNTRACKED_BUDGET;
    for path in untracked.iter().filter(|path| !known.contains(*path)) {
        // A name that cannot be on disk is as one that is gone.
        let Some(abs) = on_disk(root, path) else {
            continue;
        };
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
    Ok(Changes {
        base,
        head,
        files,
        documents: Vec::new(),
    })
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
    /// Both sides are the same content: only the mode or the name changed.
    same_content: bool,
    /// Git compared it. Without counts it is then a binary.
    compared: bool,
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
            old_mode: mode(field(0)),
            old_id: field(2).to_vec(),
            is_submodule: mode(field(1)) == SUBMODULE,
            on_disk: field(3).iter().all(|b| *b == b'0'),
            same_content: field(2) == field(3),
            compared: true,
            counts: (None, None),
        });
    }
    (entries, rest)
}

/// What `diff --raw --numstat -z` prints: raw records, followed by numstat records (`<added>\t<removed>\t<path>`, or an
/// empty path then two for a rename), by the (new) path.
fn counted(out: &[u8]) -> (Vec<Entry>, HashMap<Vec<u8>, Counts>) {
    let (entries, rest) = raw_entries(out);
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
        counts.insert(path.to_vec(), (count(added), count(removed)));
    }
    (entries, counts)
}

/// Gives each entry its counts. Without a numstat record the content is the base's and only the timestamp differs
/// (`diff` still lists it when it may not refresh the index): not a change.
fn keep_counted(entries: &mut Vec<Entry>, counts: &HashMap<Vec<u8>, Counts>) {
    entries.retain_mut(|entry| match counts.get(&entry.path) {
        Some(found) => {
            entry.counts = *found;
            true
        }
        None => false,
    });
}

/// `None` when git ran and failed; any other error is still one.
fn unless_failed<T>(result: Result<T>) -> Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.is::<Failed>() => Ok(None),
        Err(error) => Err(error),
    }
}

/// A `git diff` of what is on disk with a commit, renames included, or with the index, without them.
struct Comparison<'a> {
    git: &'a Git,
    root: &'a Path,
    commit: Option<&'a str>,
}

impl<'a> Comparison<'a> {
    fn with(git: &'a Git, root: &'a Path, commit: &'a str) -> Self {
        Comparison {
            git,
            root,
            commit: Some(commit),
        }
    }

    fn with_index(git: &'a Git, root: &'a Path) -> Self {
        Comparison {
            git,
            root,
            commit: None,
        }
    }

    /// `settings` go before `diff`. No `paths` is all of them.
    fn diff(&self, settings: &[&str], what: &[&str], paths: &[&[u8]]) -> Result<Vec<u8>> {
        let mut args = settings.to_vec();
        args.extend(["diff", "--raw", "--no-abbrev", "-z"]);
        args.extend(DIFF_FLAGS);
        args.extend(what);
        args.extend(self.commit);
        args.push("--");
        self.git.run_on(self.root, &args, paths)
    }

    fn entries(&self) -> Result<Vec<Entry>> {
        let what: &[&str] = match self.commit {
            Some(_) => &["--numstat", RENAMES[0], RENAMES[1]],
            None => &["--numstat", "--no-renames"],
        };
        let out = match self.diff(&[], what, &[]) {
            Ok(out) => out,
            // Not even in parts: the first answer says why.
            Err(error) if error.is::<Failed>() => {
                return unless_failed(self.in_parts())?.ok_or(error)
            }
            Err(error) => return Err(error),
        };
        let (mut entries, counts) = counted(&out);
        keep_counted(&mut entries, &counts);
        Ok(entries)
    }

    /// The same entries when git cannot compare them all. The names come first and take no content; then the counts,
    /// halving each group git fails for; then the renames among the files it can read. A file it cannot read has no
    /// counts and is never part of a rename.
    fn in_parts(&self) -> Result<Vec<Entry>> {
        let mut entries = self.names()?;
        let mut unknown = self.unreadable(&entries)?;
        let paths = entries.iter().map(|entry| &entry.path[..]);
        let paths: Vec<&[u8]> = paths.filter(|path| !unknown.contains(path)).collect();
        let mut groups = self.groups(&paths)?;
        let mut counts = HashMap::new();
        // Half of what one run may take: a filter can be slow to fail.
        let deadline = Instant::now() + self.git.timeout() / 2;
        for _ in 0..PARTS {
            if Instant::now() >= deadline {
                break;
            }
            let Some(mut group) = groups.pop_front() else {
                break;
            };
            match unless_failed(self.diff(&EXACT_NAMES, &["--numstat", "--no-renames"], &group))? {
                Some(out) => counts.extend(counted(&out).1),
                None if group.len() == 1 => unknown.extend(group),
                None => {
                    let half = group.split_off(group.len() / 2);
                    groups.extend([group, half]);
                }
            }
        }
        unknown.extend(groups.into_iter().flatten());
        let unknown: HashSet<Vec<u8>> = unknown.into_iter().map(<[u8]>::to_vec).collect();
        for path in &unknown {
            counts.insert(path.clone(), (None, None));
        }
        keep_counted(&mut entries, &counts);
        for entry in &mut entries {
            entry.compared = !unknown.contains(&entry.path);
        }
        if self.commit.is_some() {
            self.pair(&mut entries, &unknown)?;
        }
        Ok(entries)
    }

    /// Every entry, without counts or renames. To name what changed git can still need the filters, for a file written
    /// in the same second as the index: they are off here.
    fn names(&self) -> Result<Vec<Entry>> {
        let list = ["config", "--name-only", "-z", "--get-regexp", "^filter\\."];
        let keys = self.git.run_with(self.root, &list, &[], &[0, 1])?;
        let off = filters_off(keys.split(|b| *b == 0));
        let off: Vec<&str> = off.iter().map(String::as_str).collect();
        Ok(raw_entries(&self.diff(&off, &["--no-renames"], &[])?).0)
    }

    /// The paths git is sure to fail for: files it may not read, and those whose old content is not here.
    fn unreadable<'e>(&self, entries: &'e [Entry]) -> Result<HashSet<&'e [u8]>> {
        let on_disk: Vec<&Entry> = entries.iter().filter(|entry| entry.on_disk).collect();
        let (_, mut found) = readable(self.root, &on_disk);
        let missing = self.missing(entries)?;
        found.extend(entries.iter().filter(|entry| {
            // An addition has no old content, and a submodule's commit is never here.
            let is_needed = entry.kind != ChangeKind::Added && entry.old_mode != SUBMODULE;
            is_needed && !entry.same_content && missing.contains(&entry.old_id)
        }));
        Ok(found.into_iter().map(|entry| &entry.path[..]).collect())
    }

    /// The ids of old contents that are not on this computer.
    fn missing(&self, entries: &[Entry]) -> Result<HashSet<Vec<u8>>> {
        let ids = lines(entries.iter().map(|entry| &entry.old_id[..]), b'\n');
        let asked = ["cat-file", "--batch-check"];
        let asked = self.git.run_with(self.root, &asked, &ids, &[0]);
        if let Some(objects) = unless_failed(asked)? {
            let lines = objects.split(|b| *b == b'\n');
            return Ok(lines
                .filter_map(|line| line.strip_suffix(b" missing"))
                .map(<[u8]>::to_vec)
                .collect());
        }
        // Git 2.39, the one of Xcode 16, fails for the first one missing. Going over all that the index and the commit
        // hold, it does name them.
        let mut walk = vec![
            "rev-list",
            "--objects",
            "--no-walk",
            "--missing=print",
            "--indexed-objects",
        ];
        walk.extend(self.commit);
        let objects = self.git.run(self.root, &walk)?;
        let lines = objects.split(|b| *b == b'\n');
        Ok(lines
            .filter_map(|line| line.strip_prefix(b"?"))
            .map(<[u8]>::to_vec)
            .collect())
    }

    /// `paths` to count together: first those without a filter, then those of each filter, as one that fails says
    /// nothing of another.
    fn groups<'e>(&self, paths: &[&'e [u8]]) -> Result<VecDeque<Vec<&'e [u8]>>> {
        let names = lines(paths.iter().copied(), 0);
        let filters = ["check-attr", "-z", "--stdin", "filter"];
        let filters = self.git.run_with(self.root, &filters, &names, &[0])?;
        // `<path>`, `filter`, `<value>`.
        let fields: Vec<&[u8]> = filters.split(|b| *b == 0).collect();
        let filter_of: HashMap<&[u8], &[u8]> = fields
            .chunks(3)
            .filter(|f| f.len() == 3 && !matches!(f[2], b"unspecified" | b"unset"))
            .map(|f| (f[0], f[2]))
            .collect();
        let mut by_filter: BTreeMap<Option<&[u8]>, Vec<&[u8]>> = BTreeMap::new();
        for path in paths {
            let filter = filter_of.get(path).copied();
            by_filter.entry(filter).or_default().push(path);
        }
        let mut groups = VecDeque::new();
        for paths in by_filter.into_values() {
            let mut size = NAMES_LIMIT;
            for path in paths {
                size += path.len() + 1;
                if size > NAMES_LIMIT {
                    groups.push_back(Vec::new());
                    size = path.len() + 1;
                }
                groups.back_mut().expect("just added").push(path);
            }
        }
        Ok(groups)
    }

    /// Joins the deletions and additions that are renames. When git cannot tell, they stay apart.
    fn pair(&self, entries: &mut Vec<Entry>, unknown: &HashSet<Vec<u8>>) -> Result<()> {
        let is_side = |entry: &&Entry| {
            matches!(entry.kind, ChangeKind::Added | ChangeKind::Deleted)
                && !unknown.contains(&entry.path)
        };
        let sides: Vec<&[u8]> = entries
            .iter()
            .filter(is_side)
            .map(|entry| &entry.path[..])
            .collect();
        if sides.is_empty() || size_of(&sides) > NAMES_LIMIT {
            return Ok(());
        }
        let what = ["--numstat", RENAMES[0], RENAMES[1]];
        let Some(out) = unless_failed(self.diff(&EXACT_NAMES, &what, &sides))? else {
            return Ok(());
        };
        let (mut pairs, counts) = counted(&out);
        keep_counted(&mut pairs, &counts);
        pairs.retain(|entry| entry.kind == ChangeKind::Renamed);
        let joined: HashSet<&[u8]> = pairs
            .iter()
            .flat_map(|pair| [Some(&pair.path[..]), pair.old_path.as_deref()])
            .flatten()
            .collect();
        entries.retain(|entry| !joined.contains(&entry.path[..]));
        entries.extend(pairs);
        Ok(())
    }
}

/// Does the list see `path` as deleted? Not when git paired it with the new name of a rename: then whatever is at
/// `path` now is a file of its own. Only the whole diff knows, made as the list makes it.
pub(super) fn is_deleted(git: &Git, root: &Path, commit: &str, path: &[u8]) -> Result<bool> {
    let entries = Comparison::with(git, root, commit).entries()?;
    Ok(entries
        .iter()
        .any(|entry| entry.kind == ChangeKind::Deleted && entry.path == path))
}

/// What a file the index lost is next to the base.
enum Recreated {
    Same,
    Changed(Counts),
}

/// The `lost` entries that are on disk, compared with the base all together. One that went away since has no
/// answer here.
fn recreated(git: &Git, root: &Path, lost: &[&Entry]) -> Result<HashMap<Vec<u8>, Recreated>> {
    let (readable, closed) = readable(root, lost);
    let compared = compare(git, root, &readable)?;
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

/// The tracked binaries that are as the base has them, by what git already said: a diff lists one like a changed one when
/// only its timestamp is another. The index has to hold the same as the base, and `loose`, read after `started`, has to
/// leave it out. Nothing is compared here: only the repo's own index tells git the mode and the line ends of a file.
fn touched_binaries(
    comparison: &Comparison,
    entries: &[Entry],
    loose: &HashSet<Vec<u8>>,
    started: SystemTime,
) -> HashSet<Vec<u8>> {
    let is_candidate = |entry: &&Entry| {
        let is_binary = entry.compared && entry.counts.0.is_none();
        let is_modified = entry.kind == ChangeKind::Modified && entry.on_disk;
        is_binary
            && is_modified
            && !loose.contains(&entry.path)
            && on_disk(comparison.root, &entry.path)
                .is_some_and(|path| !changed_since(&path, started))
    };
    let mut touched: HashSet<Vec<u8>> = entries
        .iter()
        .filter(is_candidate)
        .map(|entry| entry.path.clone())
        .collect();
    if touched.is_empty() {
        return touched;
    }
    // When git cannot tell, they stay in the list.
    let Ok(staged) = comparison.diff(&[], &["--cached", "--no-renames"], &[]) else {
        return HashSet::new();
    };
    for entry in raw_entries(&staged).0 {
        touched.remove(&entry.path);
    }
    touched
}

/// Could the file at `path` have changed in any way after `started`? One that cannot be read, yes. Its own time can be set
/// back; this one cannot.
fn changed_since(path: &Path, started: SystemTime) -> bool {
    let started = started.duration_since(UNIX_EPOCH).unwrap_or_default();
    let started = (started.as_secs() as i64, i64::from(started.subsec_nanos()));
    changed_at(path).map_or(true, |at| at >= started)
}

/// The binaries among the `files` the index lost that are as the base has them. `compared`, from an index without
/// timestamps, lists every one.
fn same_binaries(
    git: &Git,
    root: &Path,
    files: &[&Entry],
    compared: &[Entry],
) -> Result<HashSet<Vec<u8>>> {
    let binaries: HashSet<&[u8]> = compared
        .iter()
        .filter(|entry| entry.kind == ChangeKind::Modified)
        .filter(|entry| entry.compared && entry.counts.0.is_none())
        .map(|entry| &entry.path[..])
        .collect();
    let mut files = files.to_vec();
    files.retain(|entry| binaries.contains(&entry.path[..]));
    if files.is_empty() {
        return Ok(HashSet::new());
    }
    let index = BaseIndex::new(git, &files)?;
    // When git cannot tell, or not in time (it reads them whole), they stay in the list.
    let Ok(out) = index.git.run(root, &["ls-files", "-m", "-z"]) else {
        return Ok(HashSet::new());
    };
    let changed: HashSet<&[u8]> = out.split(|b| *b == 0).collect();
    let paths = files.iter().map(|entry| &entry.path);
    Ok(paths
        .filter(|path| !changed.contains(&path[..]))
        .cloned()
        .collect())
}

fn compare(git: &Git, root: &Path, files: &[&Entry]) -> Result<Vec<Entry>> {
    if files.is_empty() {
        return Ok(Vec::new());
    }
    let index = BaseIndex::new(git, files)?;
    let mut compared = Comparison::with_index(&index.git, root).entries()?;
    let same = same_binaries(git, root, files, &compared)?;
    compared.retain(|entry| !same.contains(&entry.path));
    Ok(compared)
}

/// Splits `entries` into those git will be able to read on disk and those it will not; one that is gone is in
/// neither.
fn readable<'a>(root: &Path, entries: &[&'a Entry]) -> (Vec<&'a Entry>, Vec<&'a Entry>) {
    let (mut readable, mut closed) = (Vec::new(), Vec::new());
    for entry in entries {
        let Some(path) = on_disk(root, &entry.path) else {
            continue;
        };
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
        let mut file = private::create_new(&path).context("could not create a temporary index")?;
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

/// What `paths` take as arguments.
fn size_of(paths: &[&[u8]]) -> usize {
    paths.iter().map(|path| path.len() + 1).sum()
}

/// Each of `items` followed by `end`.
fn lines<'a>(items: impl Iterator<Item = &'a [u8]>, end: u8) -> Vec<u8> {
    items.flat_map(|item| [item, &[end]].concat()).collect()
}

fn mode(octal: &[u8]) -> u32 {
    let text = std::str::from_utf8(octal).unwrap_or_default();
    u32::from_str_radix(text, 8).unwrap_or(0)
}

/// `-` is git's "binary".
fn count(field: Option<&[u8]>) -> Option<u32> {
    std::str::from_utf8(field?).ok()?.parse().ok()
}

pub(super) fn lossy(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// Where the entry `path` is on disk. `None` when the system cannot hold that name: then it is not there, and that is no
/// error of the others.
pub(super) fn on_disk(root: &Path, path: &[u8]) -> Option<PathBuf> {
    path_in(root, path).ok()
}

/// The name, or a folder on the way to it, is not there any more.
fn is_gone(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
    )
}

/// The settings that turn off the filters `keys` configure, such as `filter.lfs.clean`.
fn filters_off<'k>(keys: impl Iterator<Item = &'k [u8]>) -> Vec<String> {
    let drivers: BTreeSet<&str> = keys
        .filter_map(|key| std::str::from_utf8(key).ok()?.rsplit_once('.'))
        .map(|(driver, _)| driver)
        .collect();
    let off = |driver: &&str| {
        ["clean=", "process=", "required=false"].map(|set| format!("{driver}.{set}"))
    };
    let off = drivers.iter().flat_map(off);
    off.flat_map(|set| ["-c".to_owned(), set]).collect()
}

/// The filters that the repo's own configuration brings. Those of the user's stay: without Git LFS, a file it just
/// wrote could look changed.
fn own_filters_off(git: &Git, root: &Path) -> Result<Vec<String>> {
    let list = [
        "config",
        "--show-scope",
        "--name-only",
        "-z",
        "--get-regexp",
    ];
    let list = [&list[..], &["^filter\\."]].concat();
    let found = git.run_with(root, &list, &[], &[0, 1])?;
    // `<scope>`, `<key>`.
    let fields: Vec<&[u8]> = found.split(|b| *b == 0).collect();
    let own = fields
        .chunks(2)
        .filter(|field| field.len() == 2 && matches!(field[0], b"local" | b"worktree"));
    Ok(filters_off(own.map(|field| field[1])))
}

/// Where each file of `root` that is not committed is, on disk or deleted from it; `None` as `on_disk` says. Nobody may
/// have opened this repo: no program that its own configuration names is run.
pub(super) fn uncommitted_files(git: &Git, root: &Path) -> Result<Vec<Option<PathBuf>>> {
    let off = own_filters_off(git, root)?;
    let off: Vec<&str> = off.iter().map(String::as_str).collect();
    let paths = match unless_failed(status(git, root, &off, &[]))? {
        Some(paths) => paths,
        // The names alone, which need no content that git cannot read.
        None => {
            let head = match commit_id(git, root, "HEAD")? {
                Some(id) => id,
                None => empty_tree(git, root)?,
            };
            let tracked = Comparison::with(git, root, &head).names()?;
            let tracked = tracked.into_iter().map(|entry| entry.path);
            tracked.chain(untracked_paths(git, root)?).collect()
        }
    };
    Ok(paths.iter().map(|path| on_disk(root, path)).collect())
}

/// Every path with a change that is not committed: staged, unstaged or untracked.
fn uncommitted_paths(
    git: &Git,
    root: &Path,
    untracked: &BTreeSet<Vec<u8>>,
) -> Result<HashSet<Vec<u8>>> {
    if let Some(paths) = unless_failed(status(git, root, &[], &[]))? {
        return Ok(paths);
    }
    // The same from its two halves, which can leave out the content git cannot read.
    let head = match commit_id(git, root, "HEAD")? {
        Some(id) => id,
        None => empty_tree(git, root)?,
    };
    let staged = ["--cached", "--no-renames"];
    let staged = Comparison::with(git, root, &head).diff(&[], &staged, &[])?;
    let unstaged = Comparison::with_index(git, root).entries()?;
    // A diff also lists a binary of which only the timestamp changed.
    let (binary, unstaged): (Vec<_>, Vec<_>) = unstaged
        .into_iter()
        .partition(|entry| entry.compared && entry.counts.0.is_none());
    let binary: Vec<&[u8]> = binary.iter().map(|entry| &entry.path[..]).collect();
    let mut paths = untracked.clone();
    if !binary.is_empty() {
        let changed = match size_of(&binary) <= NAMES_LIMIT {
            true => unless_failed(status(git, root, &EXACT_NAMES, &binary))?,
            false => None,
        };
        // Better one too many than one that hides.
        paths.extend(changed.unwrap_or_else(|| binary.iter().map(|path| path.to_vec()).collect()));
    }
    let tracked = raw_entries(&staged).0.into_iter().chain(unstaged);
    paths.extend(tracked.map(|entry| entry.path));
    Ok(paths.into_iter().collect())
}

/// What `git status` says of `paths`, or of everything. `settings` go before it.
fn status(git: &Git, root: &Path, settings: &[&str], paths: &[&[u8]]) -> Result<HashSet<Vec<u8>>> {
    let mut args = settings.to_vec();
    args.extend(["status", "--porcelain=v2", "-z", "--untracked-files=all"]);
    args.extend(["--no-renames", IGNORE_DIRTY, "--"]);
    let out = git.run_on(root, &args, paths)?;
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
        return Ok(count_lines(&path_to_git(&fs::read_link(path)?)));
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

const GONE: &str = "gone";

/// "<mtime ns>:<size>" of the entry itself (a link is not followed), or "gone".
pub(super) fn stamp(path: &Path) -> String {
    match fs::symlink_metadata(path) {
        Ok(meta) => format!("{}:{}", modified_nanos(&meta), meta.len()),
        Err(_) => GONE.to_owned(),
    }
}

/// The `stamp` of the entry `path` of `root`.
pub(super) fn stamp_of(root: &Path, path: &[u8]) -> String {
    on_disk(root, path).map_or_else(|| GONE.to_owned(), |abs| stamp(&abs))
}

//! One changed file as lines to draw: the whole file with what was added and removed in its place, or, when the
//! file or its text is past 2 MiB, only the changes with their context. The list and this view are two readings of one diff: a tracked
//! file is whatever `git diff <base>` prints (so filters, encodings, attributes, binaries, type changes and
//! submodules come out as the list counted them), a renamed one is compared with the old name the list gives and
//! nothing is ever paired here, an untracked file is its bytes on disk, and a file the index no longer knows but the
//! base has is read through an index that holds it as the base does, as the list does.
//!
//! They differ in two places. An empty file is text with no lines, even where git calls its kind binary and the list
//! has no counts. And the list does not count an untracked file that is too big or past its budget, while the view
//! shows what it can of the one it is asked for.
//!
//! A file git cannot compare (it may not read it, its required filter fails, or its old content is not on this computer)
//! is listed without counts as a binary is, but its view is an error that says why. In a repo with many of those, the
//! list may stop looking before it has counted every other file; the view still shows them.

use super::changes::{
    empty_tree, is_deleted, raw_entries, BaseIndex, ChangeKind, Entry, DIFF_FLAGS,
};
use super::git::{Git, Head, EXACT_NAMES};
use anyhow::{bail, Context, Result};
use serde::Serialize;
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

/// Files above this size (on disk or in the base) are shown as changes with context only.
pub const WHOLE_FILE_LIMIT: u64 = 2_097_152;
/// Git's own test for binary: a NUL in the first 8000 bytes.
const BINARY_SNIFF: usize = 8000;
/// How much of a patch is read. Two sides within `WHOLE_FILE_LIMIT` always fit: at worst every line is empty and takes
/// two bytes. A longer patch is of a file too big to show whole, and the rest of it is not needed.
const PATCH_LIMIT: usize = 4 * WHOLE_FILE_LIMIT as usize + 64 * 1024;
/// Context lines around a change when the file is too big to show whole.
const CONTEXT: u32 = 3;

fn unified(context: u32) -> String {
    format!("-U{context}")
}

/// Context that reaches every line of a file within `WHOLE_FILE_LIMIT` (at most one line per byte): one hunk.
fn everything() -> String {
    format!("-U{WHOLE_FILE_LIMIT}")
}

#[derive(Serialize, Debug, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum LineKind {
    Same,
    Add,
    Del,
    /// Unshown lines between two parts.
    Gap,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Line {
    pub kind: LineKind,
    /// Line number in the base; `None` for an added line and a gap.
    pub old: Option<u32>,
    /// Line number on disk; `None` for a removed line and a gap.
    pub new: Option<u32>,
    pub text: String,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum FileView {
    Text {
        lines: Vec<Line>,
        /// Only changes and context.
        partial: bool,
    },
    Binary,
    /// Not on disk and not in the base either.
    Gone,
}

/// `path` under `root`; refuses absolute paths, any `..`, any spelling git does not use and git's own folder.
pub fn inside(root: &Path, path: &str) -> Result<PathBuf> {
    relative(path)?;
    Ok(root.join(path))
}

/// Only a relative path as git writes it. Another spelling (`./a`, `a//b`, `a/`) would open the same file but match
/// nothing git prints, and a changed file would look unchanged.
fn relative(path: &str) -> Result<()> {
    if path.split('/').any(|part| matches!(part, "" | "." | "..")) {
        bail!("{path:?} is not a path inside the checkout");
    }
    if path.split('/').any(is_git_dir) {
        bail!("{path:?} is inside git's own folder");
    }
    Ok(())
}

/// Can `.git` be opened by this name? What is in there is no file of the checkout, and its config can hold passwords.
/// A Mac's disk ignores case and, when it is HFS+, these invisible characters. Git refuses the same names.
fn is_git_dir(name: &str) -> bool {
    let is_invisible = |c: &char| matches!(c, '\u{200c}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{206a}'..='\u{206f}' | '\u{feff}');
    let seen: String = name.chars().filter(|c| !is_invisible(c)).collect();
    seen.eq_ignore_ascii_case(".git")
}

/// Only a commit or tree id, or `HEAD`, names the base: nothing git could read as an option or a range.
pub(super) fn check_base(base: &str) -> Result<()> {
    let id = !base.is_empty() && base.len() <= 64 && base.bytes().all(|b| b.is_ascii_hexdigit());
    if base != "HEAD" && !id {
        bail!("the base must be a commit or tree id, or HEAD");
    }
    Ok(())
}

/// `path` on disk against its content at `base` (read from `old_path` when it was renamed).
pub fn file_view(
    git: &Git,
    root: &Path,
    base: &str,
    path: &str,
    old_path: Option<&str>,
) -> Result<FileView> {
    check_base(base)?;
    let abs = inside(root, path)?;
    if let Some(old) = old_path {
        relative(old)?;
    }
    let found = git.run_with(
        root,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{base}^{{tree}}"),
        ],
        &[],
        &[0, 1],
    )?;
    if found.trim_ascii().is_empty() {
        bail!("the base {base} does not exist");
    }
    let disk = read_disk(root, &abs).with_context(|| format!("could not read {path}"))?;
    let big = base_size(git, root, base, path, old_path)?.max(disk.size()) > WHOLE_FILE_LIMIT;
    let context = if big { unified(CONTEXT) } else { everything() };
    let raw = |kind| match disk.bytes() {
        (bytes, _) if is_binary(bytes) => FileView::Binary,
        (bytes, truncated) => whole(kind, bytes, truncated),
    };
    let entry = raw_entry(git, root, base, path)?;
    let kind = entry.as_ref().map(|entry| entry.kind);
    let on_disk = !matches!(disk, Disk::Missing);
    let mut pair = None;
    let mut lost = None;
    if let (Some(old), Some(ChangeKind::Added)) = (old_path, kind) {
        pair = entry.map(|new| Pair { old, path, new });
    } else if matches!(kind, None | Some(ChangeKind::Deleted))
        && on_disk
        && is_untracked(git, root, path)?
    {
        // Untracked, but the base has it: the index lost it.
        lost = entry;
        if lost.is_none() || !is_deleted(git, root, base, path.as_bytes())? {
            return Ok(raw(LineKind::Add));
        }
    }
    // Git reads a lost file through an index that still has it.
    let index = lost
        .map(|entry| BaseIndex::new(git, &[&entry]))
        .transpose()?;
    let git = index.as_ref().map_or(git, |index| &index.git);
    let tracked = |context: &str| match &pair {
        Some(pair) => pair.patch(git, root, base, context),
        None => entry_patch(git, root, base, context, path),
    };
    let out = tracked(&context);
    // Git was given the name to open: it fails if the file went away since, and would follow a parent that
    // became a link.
    if pair
        .as_ref()
        .is_some_and(|p| p.new.on_disk && !p.new.is_submodule)
        && matches!(read_disk(root, &abs), Ok(Disk::Missing))
    {
        return Ok(FileView::Gone);
    }
    let out = out?;
    // A type change prints each side on its own, and an empty one prints nothing even when git calls it binary.
    if sections(&out.bytes).len() == 2 && has_no_counts(&numstat(git, root, &[base, "--", path])?) {
        return Ok(FileView::Binary);
    }
    if has_line(&out.bytes, b"@@ ") || has_line(&out.bytes, b"Binary files ") {
        return from_diff(&out, big, &tracked);
    }
    let empty = FileView::Text {
        lines: Vec::new(),
        partial: false,
    };
    // An empty file that went away: nothing to show, but not nothing at all.
    if has_line(&out.bytes, b"deleted file mode") {
        return Ok(empty);
    }
    // Git has nothing to print: the content did not change (a new mode, a new name), or it does not know the file.
    // What git makes of the file (filters, encoding, attributes) is what it prints against the empty tree.
    let content = entry_patch(git, root, &empty_tree(git, root)?, &everything(), path)?;
    if content.bytes.is_empty() {
        // Git has no entry for it: not on disk, or ignored.
        return match disk {
            // The list's stand-in for bytes that are not UTF-8: the name it came from cannot be asked for.
            Disk::Missing if path.contains(char::REPLACEMENT_CHARACTER) => {
                bail!("{path} is not the file's exact name")
            }
            Disk::Missing => Ok(FileView::Gone),
            _ => Ok(raw(LineKind::Same)),
        };
    }
    if has_line(&content.bytes, b"Binary files ") {
        return Ok(FileView::Binary);
    }
    // The same as the old name held, whose attributes also have a say in what is binary. Read from there: git may
    // take the new name's content from the disk, where a filter it no longer has leaves it different.
    let content = match &pair {
        Some(pair) => pair.old_content(git, root, base)?,
        None => content,
    };
    if has_line(&content.bytes, b"Binary files ") {
        return Ok(FileView::Binary);
    }
    Ok(unchanged(&content, big))
}

/// A file git printed as all of one side, when the other side is the same.
fn unchanged(content: &Head, big: bool) -> FileView {
    let (mut lines, over) = hunks(&content.bytes, room(big));
    for line in &mut lines {
        line.kind = LineKind::Same;
        line.old = line.old.or(line.new);
        line.new = line.new.or(line.old);
    }
    text_view(lines, big, content.cut || over)
}

/// The lines to show. With `more` after them, or of a `big` file, they are only a part.
fn text_view(lines: Vec<Line>, big: bool, more: bool) -> FileView {
    let partial = big || more;
    FileView::Text {
        lines: if partial { cap(lines, more) } else { lines },
        partial,
    }
}

/// What the list compares a renamed file with: `old` in the base. The pairing is the list's, made over the whole
/// repo; here it is only read, never made again.
struct Pair<'a> {
    old: &'a str,
    path: &'a str,
    /// What the base lacks: `path`. When it is no new name any more, there is no pair and it is compared with itself.
    new: Entry,
}

impl Pair<'_> {
    /// The patch between the two, nothing when they hold the same.
    fn patch(&self, git: &Git, root: &Path, base: &str, context: &str) -> Result<Head> {
        let old = format!("{base}:{}", self.old);
        if self.new.is_submodule {
            // Git only pairs a submodule with the same commit, which is not an object of this repo to compare.
            let id = git.run(
                root,
                &[&EXACT_NAMES[..], &["rev-parse", "--verify", &old]].concat(),
            )?;
            let line = [b"+Subproject commit ", id.trim_ascii()].concat();
            let patch = entry_patch(git, root, base, context, self.path)?;
            if !has_line(&patch.bytes, &line) {
                bail!("{} is not the submodule it was paired with", self.path);
            }
            return Ok(nothing());
        }
        // Both sides keep their names, and with them their attributes.
        let staged = format!(":0:{}", self.path);
        let mut args = EXACT_NAMES.to_vec();
        args.extend(["diff", context]);
        args.extend(DIFF_FLAGS);
        if self.new.on_disk {
            args.extend([&old, "--", self.path]);
        } else {
            args.extend([&old, &staged, "--"]);
        }
        git.run_head(root, &args, PATCH_LIMIT)
    }

    /// The old content, printed whole as an addition.
    fn old_content(&self, git: &Git, root: &Path, base: &str) -> Result<Head> {
        let (empty, context) = (empty_tree(git, root)?, everything());
        let mut args = EXACT_NAMES.to_vec();
        args.extend(["diff", &context, "--no-renames"]);
        args.extend(DIFF_FLAGS);
        args.extend([&empty, base, "--", self.old]);
        git.run_head(root, &args, PATCH_LIMIT)
    }
}

/// The entry of `path` itself in `git diff <commit>`, if it has one.
fn raw_entry(git: &Git, root: &Path, commit: &str, path: &str) -> Result<Option<Entry>> {
    let mut args = EXACT_NAMES.to_vec();
    args.extend(["diff", "--raw", "--no-abbrev", "-z", "--no-renames"]);
    args.extend(DIFF_FLAGS);
    args.extend([commit, "--", path]);
    let out = git.run(root, &args)?;
    let (entries, _) = raw_entries(&out);
    Ok(entries
        .into_iter()
        .find(|entry| entry.path == path.as_bytes()))
}

/// The counts git gives for a diff of one name, as the list reads them.
fn numstat(git: &Git, root: &Path, what: &[&str]) -> Result<Vec<u8>> {
    let mut args = EXACT_NAMES.to_vec();
    args.extend(["diff", "--numstat", "-z", "--no-renames"]);
    args.extend(DIFF_FLAGS);
    args.extend(what);
    git.run(root, &args)
}

/// `-` instead of a number is git's "binary".
fn has_no_counts(numstat: &[u8]) -> bool {
    numstat.starts_with(b"-\t-\t")
}

fn nothing() -> Head {
    Head {
        bytes: Vec::new(),
        cut: false,
    }
}

/// The patch of the one entry `path` in `git diff <commit>`, or nothing when git prints none for it. Limiting the
/// diff to `path` still matches whatever lies beneath it, so the raw records tell which part of the patch is its.
fn entry_patch(git: &Git, root: &Path, commit: &str, context: &str, path: &str) -> Result<Head> {
    let mut args = EXACT_NAMES.to_vec();
    args.extend(["diff", "--patch-with-raw", "--no-abbrev", "-z"]);
    args.extend([context, "--no-renames"]);
    args.extend(DIFF_FLAGS);
    args.extend([commit, "--", path]);
    let out = git.run_head(root, &args, PATCH_LIMIT)?;
    let (entries, rest) = raw_entries(&out.bytes);
    // An empty record ends the raw part.
    let patch = rest.strip_prefix(b"\0").unwrap_or(rest);
    if out.cut && patch.is_empty() {
        bail!("too many files changed beneath {path} to tell its own change");
    }
    let Some(at) = entries
        .iter()
        .position(|entry| entry.path == path.as_bytes())
    else {
        return Ok(nothing());
    };
    if entries.len() == 1 {
        return Ok(Head {
            bytes: patch.to_vec(),
            cut: out.cut,
        });
    }
    // A name with others beneath it is on one side and they are on the other: additions and deletions, which
    // print one section each, in order of name. So its own comes first, and a cut falls in it or after it.
    let sections = sections(patch);
    let found = match sections.get(at) {
        Some(found) if out.cut || sections.len() == entries.len() => found,
        _ => bail!("could not tell which part of git's diff belongs to {path}"),
    };
    Ok(Head {
        bytes: found.to_vec(),
        cut: out.cut && at + 1 == sections.len(),
    })
}

/// A patch cut at each `diff ` line. A line of a hunk starts with a space, `+`, `-` or `\`, never with `diff`.
fn sections(patch: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut at = 0;
    for line in patch.split_inclusive(|b| *b == b'\n') {
        if line.starts_with(b"diff ") {
            starts.push(at);
        }
        at += line.len();
    }
    let ends = starts.iter().skip(1).copied().chain([patch.len()]);
    starts
        .iter()
        .copied()
        .zip(ends)
        .map(|(from, to)| &patch[from..to])
        .collect()
}

/// The size of the biggest of `path` and `old_path` in the base; 0 for what it does not have.
fn base_size(
    git: &Git,
    root: &Path,
    base: &str,
    path: &str,
    old_path: Option<&str>,
) -> Result<u64> {
    let mut args = EXACT_NAMES.to_vec();
    args.extend(["ls-tree", "-l", "-z", base, "--", path]);
    args.extend(old_path);
    let out = git.run(root, &args)?;
    // `<mode> <type> <id> <size>\t<name>`; the size is `-` for anything that is not a blob.
    let sizes = out.split(|b| *b == 0).filter_map(|record| {
        let meta = record.split(|b| *b == b'\t').next()?;
        let size = meta.rsplit(|b| *b == b' ').next()?;
        std::str::from_utf8(size).ok()?.parse::<u64>().ok()
    });
    Ok(sizes.max().unwrap_or(0))
}

/// Is `path` a file git does not track and does not ignore?
fn is_untracked(git: &Git, root: &Path, path: &str) -> Result<bool> {
    let out = git.run(
        root,
        &["ls-files", "-o", "--exclude-standard", "-z", "--", path],
    )?;
    Ok(out.split(|b| *b == 0).any(|name| name == path.as_bytes()))
}

fn has_line(out: &[u8], prefix: &[u8]) -> bool {
    out.split(|b| *b == b'\n')
        .any(|line| line.starts_with(prefix))
}

/// The lines of a diff `git` printed. `rerun` prints it again with another amount of context.
fn from_diff(out: &Head, big: bool, rerun: &dyn Fn(&str) -> Result<Head>) -> Result<FileView> {
    if has_line(&out.bytes, b"Binary files ") {
        return Ok(FileView::Binary);
    }
    let shorter;
    let out = if big {
        out
    } else {
        let (lines, over) = hunks(&out.bytes, room(false));
        if !(out.cut || over) {
            // Only a whole view has to have the list's counts.
            let lines = match sections(&out.bytes)[..] {
                [old, new] => join_type_change(lines, old, new)?,
                _ => lines,
            };
            return Ok(text_view(lines, false, false));
        }
        // Its text is longer than the file: the first part of it could leave every change out.
        shorter = rerun(&unified(CONTEXT))?;
        &shorter
    };
    let mut lines = changes_only(out, CONTEXT, rerun)?;
    let is_change = |line: &Line| matches!(line.kind, LineKind::Add | LineKind::Del);
    if !lines.iter().any(is_change) {
        // The lines around the change left no room for it.
        lines = changes_only(&rerun(&unified(0))?, 0, rerun)?;
    }
    Ok(FileView::Text {
        lines,
        partial: true,
    })
}

/// What there is room for of a patch printed with `context` lines around each change.
fn changes_only(
    out: &Head,
    context: u32,
    rerun: &dyn Fn(&str) -> Result<Head>,
) -> Result<Vec<Line>> {
    let (lines, over) = hunks(&out.bytes, room(true));
    let mut more = out.cut || over;
    if !more && trailing_context(&lines) == context as usize {
        // The context after the last change fills up exactly when lines may follow it: one more line tells.
        let wider = rerun(&unified(context + 1))?;
        let (wider_lines, _) = hunks(&wider.bytes, |_| true);
        more = wider.cut || trailing_context(&wider_lines) > context as usize;
    }
    Ok(cap(lines, more))
}

/// A type change (a file, a link, a submodule) prints as all of one removed and then all of the other added, but the
/// list counts a line both have as unchanged. A link and a submodule are one line, so there is at most one to join.
fn join_type_change(mut lines: Vec<Line>, old: &[u8], new: &[u8]) -> Result<Vec<Line>> {
    let (old, new) = (side(old), side(new));
    let (olds, news): (Vec<_>, Vec<_>) = (
        old.split_inclusive(|b| *b == b'\n').collect(),
        new.split_inclusive(|b| *b == b'\n').collect(),
    );
    let Some((i, j)) = olds.iter().enumerate().find_map(|(i, line)| {
        let j = news.iter().position(|other| other == line)?;
        Some((i, j))
    }) else {
        return Ok(lines);
    };
    // A link whose target has newlines: more than one line could be shared.
    if olds.len() > 1 && news.len() > 1 {
        bail!("could not tell which lines a file and its link share");
    }
    let mut added = lines.split_off(olds.len());
    let removed = lines.remove(i);
    added[j].kind = LineKind::Same;
    added[j].old = removed.old;
    // One of the two sides had only this line, so the order of the other one is the order of all.
    let after = lines.split_off(i);
    lines.extend(added);
    lines.extend(after);
    Ok(lines)
}

/// The content of the only side a patch section has.
fn side(section: &[u8]) -> Vec<u8> {
    let mut content = Vec::new();
    let body = section
        .split_inclusive(|b| *b == b'\n')
        .skip_while(|line| !line.starts_with(b"@@ "))
        .skip(1);
    for line in body {
        if line.starts_with(b"\\") {
            content.pop();
        } else {
            content.extend_from_slice(&line[1..]);
        }
    }
    content
}

/// Is there room for one more line? A `big` file is shown up to `WHOLE_FILE_LIMIT` in all; any other is whole while
/// each of its sides, as text to show, is within it. Bytes that are not UTF-8 and filters can make it longer than the
/// file was.
fn room(big: bool) -> impl FnMut(&Line) -> bool {
    let (mut all, mut old, mut new) = (0, 0, 0);
    move |line| {
        let len = line.text.len() as u64 + 1;
        all += len;
        old += line.old.map_or(0, |_| len);
        new += line.new.map_or(0, |_| len);
        // The last line may have no newline to count.
        let used = if big { all } else { old.max(new) - 1 };
        used <= WHOLE_FILE_LIMIT
    }
}

/// Stops at the last whole line that keeps the text within `WHOLE_FILE_LIMIT`, or inside the first line when not even
/// that one fits. Ends in a gap when that, or `more`, leaves something out.
fn cap(mut lines: Vec<Line>, more: bool) -> Vec<Line> {
    let mut fits = room(true);
    let over = lines.iter().position(|line| !fits(line));
    if let Some(at) = over {
        lines.truncate(at + 1);
        if lines[..at].iter().all(|line| line.kind == LineKind::Gap) {
            let text = &mut lines[at].text;
            // Its newline and a gap before it take the other two.
            text.truncate(text.floor_char_boundary(WHOLE_FILE_LIMIT as usize - 2));
        } else {
            lines.pop();
        }
    }
    if more || over.is_some() {
        lines.pop_if(|last| last.kind == LineKind::Gap);
        lines.push(gap());
    }
    lines
}

fn trailing_context(lines: &[Line]) -> usize {
    lines
        .iter()
        .rev()
        .take_while(|l| l.kind == LineKind::Same)
        .count()
}

/// What the entry itself holds, never what it points to.
pub(super) enum Disk {
    Missing,
    /// A link is its target path.
    Link(Vec<u8>),
    /// The first `limit + 1` bytes, and the size.
    File {
        head: Vec<u8>,
        len: u64,
    },
}

impl Disk {
    /// The content to show, and whether the file has more than that.
    pub(super) fn bytes(&self) -> (&[u8], bool) {
        match self {
            Disk::Missing => (&[], false),
            Disk::Link(target) => (target, false),
            Disk::File { head, len } => {
                let shown = head.len().min(WHOLE_FILE_LIMIT as usize);
                (&head[..shown], *len > WHOLE_FILE_LIMIT)
            }
        }
    }

    fn size(&self) -> u64 {
        match self {
            Disk::Missing => 0,
            Disk::Link(target) => target.len() as u64,
            Disk::File { len, .. } => *len,
        }
    }
}

/// A file that is not there, or is not a file (a folder, a nested repo), is missing. So is one behind a parent
/// that is not a real folder (a link, as git sees it, or a file): nothing is ever read through a link.
pub(super) fn read_disk(root: &Path, abs: &Path) -> io::Result<Disk> {
    read_disk_up_to(root, abs, WHOLE_FILE_LIMIT)
}

/// `read_disk`, holding the first `limit + 1` bytes of a file.
pub(super) fn read_disk_up_to(root: &Path, abs: &Path, limit: u64) -> io::Result<Disk> {
    let rel = abs.strip_prefix(root).unwrap_or(abs);
    let mut dir = root.to_path_buf();
    for part in rel.parent().into_iter().flat_map(Path::components) {
        dir.push(part);
        match fs::symlink_metadata(&dir) {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => return Ok(Disk::Missing),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Disk::Missing),
            Err(error) => return Err(error),
        }
    }
    let path = abs;
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Disk::Missing),
        Err(error) => return Err(error),
    };
    if meta.file_type().is_symlink() {
        return match fs::read_link(path) {
            Ok(target) => Ok(Disk::Link(target.as_os_str().as_bytes().to_vec())),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Disk::Missing),
            Err(error) => Err(error),
        };
    }
    if !meta.is_file() {
        return Ok(Disk::Missing);
    }
    let file = match open_regular(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Disk::Missing),
        Err(error) => return Err(error),
    };
    let mut head = Vec::new();
    file.take(limit + 1).read_to_end(&mut head)?;
    Ok(Disk::File {
        head,
        len: meta.len(),
    })
}

/// Opens what was just seen to be a regular file.
pub(super) fn open_regular(path: &Path) -> io::Result<File> {
    // NOFOLLOW: the name may have become a link since. NONBLOCK: or a pipe, which would stall.
    File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
}

pub(super) fn is_binary(bytes: &[u8]) -> bool {
    bytes[..bytes.len().min(BINARY_SNIFF)].contains(&0)
}

/// Every line of `bytes` as `kind`. When the content was cut, only its whole lines count (or what there is of the
/// first) and a gap follows.
fn whole(kind: LineKind, bytes: &[u8], truncated: bool) -> FileView {
    let mut text = bytes;
    if truncated {
        // The cut may have split a line: keep what ends in a newline.
        text = &text[..text
            .iter()
            .rposition(|b| *b == b'\n')
            .map_or(text.len(), |at| at + 1)];
    }
    let mut lines = Vec::new();
    let mut fits = room(truncated);
    let mut more = truncated;
    for (index, raw) in split_lines(text).enumerate() {
        let number = Some(index as u32 + 1);
        let (old, new) = match kind {
            LineKind::Add => (None, number),
            LineKind::Del => (number, None),
            _ => (number, number),
        };
        let line = Line {
            kind,
            old,
            new,
            text: text_of(raw),
        };
        let over = !fits(&line);
        lines.push(line);
        if over {
            more = true;
            break;
        }
    }
    text_view(lines, truncated, more)
}

/// Lines split on `\n` only; the empty piece after a final newline is not a line.
fn split_lines(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    let body = bytes.strip_suffix(b"\n").unwrap_or(bytes);
    let pieces = if bytes.is_empty() {
        None
    } else {
        Some(body.split(|b| *b == b'\n'))
    };
    pieces.into_iter().flatten()
}

/// Lossy text without the `\r` of a CRLF line end.
fn text_of(line: &[u8]) -> String {
    String::from_utf8_lossy(line.strip_suffix(b"\r").unwrap_or(line)).into_owned()
}

fn gap() -> Line {
    Line {
        kind: LineKind::Gap,
        old: None,
        new: None,
        text: String::new(),
    }
}

/// The lines of every hunk, with a gap before the first and between hunks when lines were left out there (the
/// one after the last is the caller's to tell). Anything before the first `@@` is a header. Stops after the first line
/// that does not fit, and says so: `cap` takes that one out, or cuts it.
fn hunks(out: &[u8], mut fits: impl FnMut(&Line) -> bool) -> (Vec<Line>, bool) {
    let mut lines: Vec<Line> = Vec::new();
    let (mut old, mut new) = (1u32, 1u32);
    let mut started = false;
    // Only a cut patch has no newline at its end. Its broken line would look whole, so it is left out, unless it is all
    // there is to show.
    let end = out.iter().rposition(|b| *b == b'\n').map_or(0, |at| at + 1);
    let (body, broken) = out.split_at(end);
    let body = body.strip_suffix(b"\n").unwrap_or(body);
    let whole = body.split(|b| *b == b'\n').map(|raw| (raw, false));
    let broken = (!broken.is_empty()).then_some((broken, true));
    for (raw, is_broken) in whole.chain(broken) {
        if is_broken && lines.iter().any(|line| line.kind != LineKind::Gap) {
            break;
        }
        if raw.starts_with(b"@@ ") {
            let (start_old, start_new) = header(raw).unwrap_or((old, new));
            let hidden = if started {
                start_old > old || start_new > new
            } else {
                start_old > 1 || start_new > 1
            };
            if hidden {
                lines.push(gap());
            }
            (old, new, started) = (start_old, start_new, true);
            continue;
        }
        // A type change prints two files: the next one starts with its own header.
        if raw.starts_with(b"diff ") {
            started = false;
        }
        if !started {
            continue;
        }
        // An empty line is a blank context line git was told to print without its space.
        let (marker, text) = raw.split_first().map_or((b' ', raw), |(m, t)| (*m, t));
        let (kind, in_old, in_new) = match marker {
            b' ' => (LineKind::Same, true, true),
            b'-' => (LineKind::Del, true, false),
            b'+' => (LineKind::Add, false, true),
            // `\ No newline at end of file`.
            _ => continue,
        };
        let line = Line {
            kind,
            old: in_old.then_some(old),
            new: in_new.then_some(new),
            text: text_of(text),
        };
        let over = !fits(&line);
        lines.push(line);
        if over {
            return (lines, true);
        }
        old += u32::from(in_old);
        new += u32::from(in_new);
    }
    (lines, false)
}

/// The first line of each side of `@@ -a[,b] +c[,d] @@`. A side with no lines names the line before.
fn header(raw: &[u8]) -> Option<(u32, u32)> {
    let text = std::str::from_utf8(raw).ok()?;
    let mut sides = text.split(' ').skip(1);
    let mut start = |sign: char| -> Option<u32> {
        let range = sides.next()?.strip_prefix(sign)?;
        let (first, count) = range.split_once(',').unwrap_or((range, "1"));
        let first: u32 = first.parse().ok()?;
        Some(if count == "0" { first + 1 } else { first })
    };
    Some((start('-')?, start('+')?))
}

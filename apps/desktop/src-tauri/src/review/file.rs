//! One changed file as lines to draw: the whole file with what was added and removed in its place, or, past
//! 2 MiB, only the changes with their context. The list and this view are two readings of one diff: a tracked
//! file is whatever `git diff <base>` prints (so filters, encodings, attributes, binaries, type changes and
//! submodules come out as the list counted them), a renamed one is compared with the old name the list gives and
//! nothing is ever paired here, an untracked file is its bytes on disk, and a file the
//! index no longer knows but the base has is compared with the base content on stdin, as the list does.

use super::changes::{
    base_against_disk, empty_tree, is_deleted, raw_entries, ChangeKind, Entry, DIFF_FLAGS,
};
use super::git::{Git, EXACT_NAMES};
use anyhow::{bail, Context, Result};
use serde::Serialize;
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Component, Path, PathBuf};

/// Files above this size (on disk or in the base) are shown as changes with context only.
pub const WHOLE_FILE_LIMIT: u64 = 2_097_152;
/// Git's own test for binary: a NUL in the first 8000 bytes.
const BINARY_SNIFF: usize = 8000;
/// Context lines around a change when the file is too big to show whole.
const CONTEXT: u32 = 3;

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

/// `path` under `root`; refuses absolute paths and any `..`.
pub fn inside(root: &Path, path: &str) -> Result<PathBuf> {
    relative(path)?;
    Ok(root.join(path))
}

/// Only a plain relative path with no `..`.
fn relative(path: &str) -> Result<()> {
    let plain = Path::new(path)
        .components()
        .all(|part| matches!(part, Component::Normal(_) | Component::CurDir));
    if path.is_empty() || !plain {
        bail!("{path:?} is not a path inside the checkout");
    }
    Ok(())
}

/// Only a commit or tree id, or `HEAD`, names the base: nothing git could read as an option or a range.
fn check_base(base: &str) -> Result<()> {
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
    let context = if big {
        format!("-U{CONTEXT}")
    } else {
        everything()
    };
    let pair = match old_path {
        Some(old) => Pair::find(git, root, base, path, old)?,
        None => None,
    };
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
    let raw = |kind| match disk.bytes() {
        (bytes, _) if is_binary(bytes) => FileView::Binary,
        (bytes, truncated) => whole(kind, bytes, truncated),
    };
    // A deletion of a file that is on disk and untracked: the index lost it, the checkout has it again.
    if has_line(&out, b"deleted file mode")
        && !matches!(disk, Disk::Missing)
        && is_untracked(git, root, path)?
    {
        if !is_deleted(git, root, base, path)? {
            return Ok(raw(LineKind::Add));
        }
        let compared = |format: &[&str]| base_against_disk(git, root, base, path, format);
        if has_no_counts(&compared(&["--numstat", "-z"])?) {
            return Ok(FileView::Binary);
        }
        let changed = compared(&[&context])?;
        if !has_line(&changed, b"@@ ") {
            // The same content: what git printed as deleted.
            return Ok(if has_line(&out, b"Binary files ") {
                FileView::Binary
            } else {
                unchanged(hunks(&out), big)
            });
        }
        return from_diff(changed, big, &|context| compared(&[context]));
    }
    // A type change prints each side on its own, and an empty one prints nothing even when git calls it binary.
    if sections(&out).len() == 2 && has_no_counts(&numstat(git, root, &[base, "--", path])?) {
        return Ok(FileView::Binary);
    }
    if has_line(&out, b"@@ ") || has_line(&out, b"Binary files ") {
        return from_diff(out, big, &tracked);
    }
    let empty = FileView::Text {
        lines: Vec::new(),
        partial: false,
    };
    // An empty file that went away: nothing to show, but not nothing at all.
    if has_line(&out, b"deleted file mode") {
        return Ok(empty);
    }
    // Git has nothing to print: a file it does not track, or one whose content did not change (a new mode, a
    // new name).
    if !matches!(disk, Disk::Missing) && is_untracked(git, root, path)? {
        return Ok(raw(LineKind::Add));
    }
    // What git makes of the file (filters, encoding, attributes) is what it prints against the empty tree.
    let content = entry_patch(git, root, &empty_tree(git, root)?, &everything(), path)?;
    if content.is_empty() {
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
    if has_line(&content, b"Binary files ") {
        return Ok(FileView::Binary);
    }
    // The same as the old name held, whose attributes also have a say in what is binary. Read from there: git may
    // take the new name's content from the disk, where a filter it no longer has leaves it different.
    let content = match &pair {
        Some(pair) => pair.old_content(git, root, base)?,
        None => content,
    };
    if has_line(&content, b"Binary files ") {
        return Ok(FileView::Binary);
    }
    Ok(unchanged(hunks(&content), big))
}

/// A file git printed as all of one side, when the other side is the same.
fn unchanged(lines: Vec<Line>, big: bool) -> FileView {
    let lines = lines
        .into_iter()
        .map(|line| Line {
            kind: LineKind::Same,
            old: line.old.or(line.new),
            new: line.new.or(line.old),
            ..line
        })
        .collect();
    FileView::Text {
        lines: if big { cap(lines) } else { lines },
        partial: big,
    }
}

/// What the list compares a renamed file with: `old` in the base. The pairing is the list's, made over the whole
/// repo; here it is only read, never made again.
struct Pair<'a> {
    old: &'a str,
    new: Entry,
}

impl<'a> Pair<'a> {
    /// `None` when `path` is not a new name in the base any more: it is then compared with itself.
    fn find(
        git: &Git,
        root: &Path,
        base: &str,
        path: &str,
        old: &'a str,
    ) -> Result<Option<Pair<'a>>> {
        let mut args = EXACT_NAMES.to_vec();
        args.extend(["diff", "--raw", "--no-abbrev", "-z", "--no-renames"]);
        args.extend(DIFF_FLAGS);
        args.extend([base, "--", path]);
        let out = git.run(root, &args)?;
        let (entries, _) = raw_entries(&out);
        let new = entries
            .into_iter()
            .find(|entry| entry.path == path && entry.kind == ChangeKind::Added);
        Ok(new.map(|new| Pair { old, new }))
    }

    /// The patch between the two, nothing when they hold the same.
    fn patch(&self, git: &Git, root: &Path, base: &str, context: &str) -> Result<Vec<u8>> {
        let old = format!("{base}:{}", self.old);
        if self.new.is_submodule {
            // Git only pairs a submodule with the same commit, which is not an object of this repo to compare.
            let id = git.run(
                root,
                &[&EXACT_NAMES[..], &["rev-parse", "--verify", &old]].concat(),
            )?;
            let line = [b"+Subproject commit ", id.trim_ascii()].concat();
            if !has_line(
                &entry_patch(git, root, base, context, &self.new.path)?,
                &line,
            ) {
                bail!("{} is not the submodule it was paired with", self.new.path);
            }
            return Ok(Vec::new());
        }
        // Both sides keep their names, and with them their attributes.
        let staged = format!(":0:{}", self.new.path);
        let mut args = EXACT_NAMES.to_vec();
        args.extend(["diff", context]);
        args.extend(DIFF_FLAGS);
        if self.new.on_disk {
            args.extend([&old, "--", &self.new.path]);
        } else {
            args.extend([&old, &staged, "--"]);
        }
        git.run(root, &args)
    }

    /// The old content, printed whole as an addition.
    fn old_content(&self, git: &Git, root: &Path, base: &str) -> Result<Vec<u8>> {
        let (empty, context) = (empty_tree(git, root)?, everything());
        let mut args = EXACT_NAMES.to_vec();
        args.extend(["diff", &context, "--no-renames"]);
        args.extend(DIFF_FLAGS);
        args.extend([&empty, base, "--", self.old]);
        git.run(root, &args)
    }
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

/// The patch of the one entry `path` in `git diff <commit>`, or nothing when git prints none for it. Limiting the
/// diff to `path` still matches whatever lies beneath it, so the raw records tell which part of the patch is its.
fn entry_patch(git: &Git, root: &Path, commit: &str, context: &str, path: &str) -> Result<Vec<u8>> {
    let mut args = EXACT_NAMES.to_vec();
    args.extend(["diff", "--patch-with-raw", "-z", context, "--no-renames"]);
    args.extend(DIFF_FLAGS);
    args.extend([commit, "--", path]);
    let out = git.run(root, &args)?;
    let (entries, rest) = raw_entries(&out);
    let Some(at) = entries.iter().position(|entry| entry.path == path) else {
        return Ok(Vec::new());
    };
    // An empty record ends the raw part.
    let patch = rest.strip_prefix(b"\0").unwrap_or(rest);
    if entries.len() == 1 {
        return Ok(patch.to_vec());
    }
    // A name with others beneath it is on one side and they are on the other: additions and deletions, which
    // print one section each.
    let sections = sections(patch);
    if sections.len() != entries.len() {
        bail!("could not tell which part of git's diff belongs to {path}");
    }
    Ok(sections[at].to_vec())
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
fn from_diff(out: Vec<u8>, big: bool, rerun: &dyn Fn(&str) -> Result<Vec<u8>>) -> Result<FileView> {
    if has_line(&out, b"Binary files ") {
        return Ok(FileView::Binary);
    }
    let mut lines = hunks(&out);
    if let [old, new] = sections(&out)[..] {
        join_type_change(&mut lines, old, new)?;
    }
    // The context after the last change fills up exactly when lines may follow it: one more line tells.
    if big && trailing_context(&lines) == CONTEXT as usize {
        let wider = hunks(&rerun(&format!("-U{}", CONTEXT + 1))?);
        if trailing_context(&wider) > CONTEXT as usize {
            lines.push(gap());
        }
    }
    if big {
        lines = cap(lines);
    }
    Ok(FileView::Text {
        lines,
        partial: big,
    })
}

/// A file that became a link, or the reverse, prints as all of one removed and then all of the other added, but
/// the list counts a line both have as unchanged. A link is one line with no newline after it, so that can only be
/// the last one.
fn join_type_change(lines: &mut Vec<Line>, old: &[u8], new: &[u8]) -> Result<()> {
    let (old, new) = (side(old), side(new));
    let (olds, news): (Vec<_>, Vec<_>) = (
        old.split_inclusive(|b| *b == b'\n').collect(),
        new.split_inclusive(|b| *b == b'\n').collect(),
    );
    let (few, many) = if olds.len() < news.len() {
        (&olds, &news)
    } else {
        (&news, &olds)
    };
    if few.len() > 1 && few.iter().any(|line| many.contains(line)) {
        bail!("could not tell which lines a file and its link share");
    }
    if few.len() == 1 && few.last() == many.last() {
        let added = lines.pop();
        let removed = lines.remove(olds.len() - 1);
        lines.extend(added.map(|line| Line {
            kind: LineKind::Same,
            old: removed.old,
            ..line
        }));
    }
    Ok(())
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

/// Stops at the last whole line that keeps the text within `WHOLE_FILE_LIMIT`, and says lines follow.
fn cap(mut lines: Vec<Line>) -> Vec<Line> {
    let mut bytes = 0;
    let over = lines.iter().position(|line| {
        bytes += line.text.len() + 1;
        bytes as u64 > WHOLE_FILE_LIMIT
    });
    if let Some(at) = over {
        lines.truncate(at);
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
enum Disk {
    Missing,
    /// A link is its target path.
    Link(Vec<u8>),
    /// The first `WHOLE_FILE_LIMIT + 1` bytes, and the size.
    File {
        head: Vec<u8>,
        len: u64,
    },
}

impl Disk {
    /// The content to show, and whether the file has more than that.
    fn bytes(&self) -> (&[u8], bool) {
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
fn read_disk(root: &Path, abs: &Path) -> io::Result<Disk> {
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
    // NOFOLLOW: the name may have become a link since the check. NONBLOCK: or a pipe, which would stall.
    let file = match File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Disk::Missing),
        Err(error) => return Err(error),
    };
    let mut head = Vec::new();
    file.take(WHOLE_FILE_LIMIT + 1).read_to_end(&mut head)?;
    Ok(Disk::File {
        head,
        len: meta.len(),
    })
}

fn is_binary(bytes: &[u8]) -> bool {
    bytes[..bytes.len().min(BINARY_SNIFF)].contains(&0)
}

/// Every line of `bytes` as `kind`. When the content was cut, only its whole lines count and a gap follows.
fn whole(kind: LineKind, bytes: &[u8], truncated: bool) -> FileView {
    let mut text = bytes;
    if truncated {
        // The cut may have split a line: keep what ends in a newline.
        text = &text[..text
            .iter()
            .rposition(|b| *b == b'\n')
            .map_or(0, |at| at + 1)];
    }
    let mut lines = Vec::new();
    for (index, raw) in split_lines(text).enumerate() {
        let number = Some(index as u32 + 1);
        let (old, new) = match kind {
            LineKind::Add => (None, number),
            LineKind::Del => (number, None),
            _ => (number, number),
        };
        lines.push(Line {
            kind,
            old,
            new,
            text: text_of(raw),
        });
    }
    if truncated {
        lines.push(gap());
    }
    FileView::Text {
        lines,
        partial: truncated,
    }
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
/// one after the last is the caller's to tell). Anything before the first `@@` is a header.
fn hunks(out: &[u8]) -> Vec<Line> {
    let mut lines = Vec::new();
    let (mut old, mut new) = (1u32, 1u32);
    let mut started = false;
    let mut pieces: Vec<&[u8]> = out.split(|b| *b == b'\n').collect();
    // What follows the last newline.
    pieces.pop();
    for raw in pieces {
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
        match marker {
            b' ' => {
                lines.push(Line {
                    kind: LineKind::Same,
                    old: Some(old),
                    new: Some(new),
                    text: text_of(text),
                });
                (old, new) = (old + 1, new + 1);
            }
            b'-' => {
                lines.push(Line {
                    kind: LineKind::Del,
                    old: Some(old),
                    new: None,
                    text: text_of(text),
                });
                old += 1;
            }
            b'+' => {
                lines.push(Line {
                    kind: LineKind::Add,
                    old: None,
                    new: Some(new),
                    text: text_of(text),
                });
                new += 1;
            }
            // `\ No newline at end of file`.
            _ => {}
        }
    }
    lines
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

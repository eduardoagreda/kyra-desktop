//! One changed file as lines to draw: the whole file with what was added and removed in its place, or, past
//! 2 MiB, only the changes with their context. The list and this view are two readings of one diff: a tracked
//! file is whatever `git diff <base>` prints (so filters, encodings, attributes, binaries, type changes and
//! submodules come out as the list counted them), an untracked file is its bytes on disk, and a file the
//! index no longer knows but the base has is compared with the base content on stdin, as the list does.

use super::changes::{base_against_disk, empty_tree, raw_entries, Entry, DIFF_FLAGS};
use super::git::Git;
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
    let against =
        |commit: &str, context: &str| entry_patch(git, root, commit, context, path, old_path);
    let tracked = |context: &str| against(base, context);
    let out = tracked(&context)?;
    // A deletion of a file that is on disk and untracked: the index lost it, the checkout has it again.
    if has_line(&out, b"deleted file mode")
        && !matches!(disk, Disk::Missing)
        && is_untracked(git, root, path)?
    {
        let compared = |context: &str| base_against_disk(git, root, base, path, &[context]);
        return from_diff(compared(&context)?, &disk, big, &compared);
    }
    if has_line(&out, b"@@ ") || has_line(&out, b"Binary files ") {
        return from_diff(out, &disk, big, &tracked);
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
    let raw = |kind| match disk.bytes() {
        (bytes, _) if is_binary(bytes) => FileView::Binary,
        (bytes, truncated) => whole(kind, bytes, truncated),
    };
    if !matches!(disk, Disk::Missing) && is_untracked(git, root, path)? {
        return Ok(raw(LineKind::Add));
    }
    // What git makes of the file (filters, encoding, attributes) is what it prints against the empty tree.
    let content = against(&empty_tree(git, root)?, &everything())?;
    if content.is_empty() {
        // Git has no entry for it: not on disk, or ignored.
        return Ok(match disk {
            Disk::Missing => FileView::Gone,
            _ => raw(LineKind::Same),
        });
    }
    if has_line(&content, b"Binary files ") {
        return Ok(FileView::Binary);
    }
    let lines = hunks(&content)
        .into_iter()
        .map(|line| Line {
            kind: LineKind::Same,
            old: line.new,
            ..line
        })
        .collect();
    Ok(FileView::Text {
        lines: if big { cap(lines) } else { lines },
        partial: big,
    })
}

/// The patch of the one entry `path` in `git diff <commit>`, whole file or with `context`, or nothing when git
/// prints none for it. The diff is limited to `path` and `old_path`, which still matches whatever lies beneath
/// them, so the entries are read from the raw records and the patch sections that belong to them taken in turn.
fn entry_patch(
    git: &Git,
    root: &Path,
    commit: &str,
    context: &str,
    path: &str,
    old_path: Option<&str>,
) -> Result<Vec<u8>> {
    let mut args = vec!["diff", "--patch-with-raw", "-z", context, "-M"];
    args.extend(DIFF_FLAGS);
    args.extend([commit, "--", path]);
    args.extend(old_path);
    let out = git.run(root, &args)?;
    let (entries, rest) = raw_entries(&out);
    // An empty record ends the raw part.
    let patch = rest.strip_prefix(b"\0").unwrap_or(rest);
    let sections = sections(patch);
    // A type change prints two files. An entry git lists but has nothing to print for (a file only touched)
    // makes the counts differ; that is only safe to read when it is the one entry there is.
    let wanted: usize = entries.iter().map(sections_of).sum();
    if sections.len() != wanted && !(entries.len() == 1 && sections.is_empty()) {
        bail!("could not tell which part of git's diff belongs to {path}");
    }
    let mut next = 0;
    let mut mine = Vec::new();
    for entry in &entries {
        let count = if sections.is_empty() {
            0
        } else {
            sections_of(entry)
        };
        if entry.path == path {
            sections[next..next + count]
                .iter()
                .for_each(|part| mine.extend_from_slice(part));
        }
        next += count;
    }
    Ok(mine)
}

fn sections_of(entry: &Entry) -> usize {
    if entry.status == b'T' {
        2
    } else {
        1
    }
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
    let mut args = vec!["ls-tree", "-l", "-z", base, "--", path];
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
fn from_diff(
    out: Vec<u8>,
    disk: &Disk,
    big: bool,
    rerun: &dyn Fn(&str) -> Result<Vec<u8>>,
) -> Result<FileView> {
    if has_line(&out, b"Binary files ") {
        return Ok(FileView::Binary);
    }
    if !has_line(&out, b"@@ ") {
        // The same content.
        let (bytes, truncated) = disk.bytes();
        return Ok(whole(LineKind::Same, bytes, truncated));
    }
    let mut lines = hunks(&out);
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

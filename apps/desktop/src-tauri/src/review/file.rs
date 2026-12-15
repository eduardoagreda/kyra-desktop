//! One changed file as lines to draw: the whole file with what was added and removed in its place, or, past
//! 1 MB, only the changes with their context. Every comparison runs through `git diff --no-index` against the
//! base content on stdin, so a file the index no longer knows (deleted in a commit, then recreated) reads the
//! same as any other, and nothing here depends on the state of the index.

use super::changes::DIFF_FLAGS;
use super::git::Git;
use anyhow::{bail, Context, Result};
use serde::Serialize;
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Component, Path, PathBuf};

/// Files above this size (on disk or in the base) are shown as changes with context only.
pub const WHOLE_FILE_LIMIT: u64 = 1_048_576;
/// Git's own test for binary: a NUL in the first 8000 bytes.
const BINARY_SNIFF: usize = 8000;
/// Context lines around a change when the file is too big to show whole.
const CONTEXT: &str = "-U3";
/// More context than any file has lines that fit in `WHOLE_FILE_LIMIT`: one hunk with everything.
const EVERYTHING: &str = "-U1000000";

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

/// `path` under `root`; refuses absolute paths and any `..`, and a parent folder that leads out of `root`
/// through a symlink. The last component is never followed.
pub fn inside(root: &Path, path: &str) -> Result<PathBuf> {
    relative(path)?;
    let joined = root.join(path);
    let real_root = root
        .canonicalize()
        .with_context(|| format!("could not resolve {}", root.display()))?;
    // A parent that does not exist leads nowhere: the file is simply not there.
    if let Some(Ok(real_parent)) = joined.parent().map(Path::canonicalize) {
        if !real_parent.starts_with(&real_root) {
            bail!("{path} leads outside the checkout");
        }
    }
    Ok(joined)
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

/// Anything starting with `-` could be an option, and so could "main" be a branch moved under us: only a
/// commit or tree id, or `HEAD`, names the base.
fn check_base(base: &str) -> Result<()> {
    let id = !base.is_empty() && base.len() <= 64 && base.bytes().all(|b| b.is_ascii_hexdigit());
    if base != "HEAD" && !id {
        bail!("the base must be a commit or tree id, or HEAD");
    }
    Ok(())
}

fn check_name(path: &str) -> Result<()> {
    relative(path)?;
    if path.starts_with('-') {
        bail!("{path:?} could be read as an option");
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
    check_name(path)?;
    if let Some(old) = old_path {
        check_name(old)?;
    }
    let abs = inside(root, path)?;
    let before = base_blob(git, root, base, old_path.unwrap_or(path))?;
    let now = read_disk(&abs).with_context(|| format!("could not read {path}"))?;
    Ok(match (before, now) {
        (None, Disk::Missing) => FileView::Gone,
        (Some(old), Disk::Missing) => removed(&old),
        (None, disk) => match disk.bytes() {
            (bytes, _) if is_binary(bytes) => FileView::Binary,
            (bytes, truncated) => whole(LineKind::Add, bytes, truncated),
        },
        (Some(old), disk) => {
            if is_binary(&old) || is_binary(disk.bytes().0) {
                return Ok(FileView::Binary);
            }
            if let Disk::Link(target) = &disk {
                return Ok(replaced(&old, target));
            }
            match compare(git, root, path, &old, &disk) {
                Ok(view) => view,
                // The file went away while git was reading it: the base is all that is left to say.
                Err(_) if matches!(read_disk(&abs), Ok(Disk::Missing)) => removed(&old),
                Err(error) => return Err(error),
            }
        }
    })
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

/// A file that is not there, or is not a file (a folder, a nested repo), is missing.
fn read_disk(path: &Path) -> io::Result<Disk> {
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

/// The blob `path` has at `base`; `None` when the base has no such file (or has a folder or a nested repo there).
fn base_blob(git: &Git, root: &Path, base: &str, path: &str) -> Result<Option<Vec<u8>>> {
    let spec = format!("{base}:{path}");
    let id = git.run_with(
        root,
        &["rev-parse", "--verify", "--quiet", &spec],
        &[],
        &[0, 1],
    )?;
    let id = String::from_utf8_lossy(&id).trim().to_owned();
    if id.is_empty() {
        return Ok(None);
    }
    let kind = git.run(root, &["cat-file", "-t", &id])?;
    if kind.trim_ascii() != b"blob" {
        return Ok(None);
    }
    Ok(Some(git.run(root, &["cat-file", "blob", &id])?))
}

fn is_binary(bytes: &[u8]) -> bool {
    bytes[..bytes.len().min(BINARY_SNIFF)].contains(&0)
}

/// A file that only the base has: all of it removed.
fn removed(old: &[u8]) -> FileView {
    if is_binary(old) {
        return FileView::Binary;
    }
    let limit = WHOLE_FILE_LIMIT as usize;
    whole(
        LineKind::Del,
        &old[..old.len().min(limit)],
        old.len() > limit,
    )
}

/// A link against a base file: git would call it a type change and print a deletion and an addition, so the two
/// sides are laid out here. A link is one line, its target.
fn replaced(old: &[u8], target: &[u8]) -> FileView {
    if old == target {
        return whole(LineKind::Same, target, false);
    }
    let (FileView::Text { mut lines, partial }, FileView::Text { lines: added, .. }) =
        (removed(old), whole(LineKind::Add, target, false))
    else {
        return FileView::Binary;
    };
    // A cut base ends in a gap, which belongs after the new line.
    let cut = lines.pop_if(|last| last.kind == LineKind::Gap);
    lines.extend(added);
    lines.extend(cut);
    FileView::Text { lines, partial }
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

/// The base content on stdin against what is on disk.
fn compare(git: &Git, root: &Path, path: &str, old: &[u8], disk: &Disk) -> Result<FileView> {
    let big = old.len() as u64 > WHOLE_FILE_LIMIT || disk.size() > WHOLE_FILE_LIMIT;
    let mut args = vec!["diff", "--no-index", if big { CONTEXT } else { EVERYTHING }];
    args.extend(DIFF_FLAGS);
    args.extend(["--", "-", path]);
    // Exit 1 means "there are differences".
    let out = git.run_with(root, &args, old, &[0, 1])?;
    if !contains(&out, b"\n@@ ") && !out.starts_with(b"@@ ") {
        if out.starts_with(b"Binary files ") || contains(&out, b"\nBinary files ") {
            return Ok(FileView::Binary);
        }
        // Same content, maybe another mode: the file as it is.
        let (bytes, truncated) = disk.bytes();
        return Ok(whole(LineKind::Same, bytes, truncated));
    }
    let total = big.then(|| count_lines(disk, root, path));
    Ok(FileView::Text {
        lines: hunks(&out, total.transpose()?),
        partial: big,
    })
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

/// Lines on disk, counted without holding the file in memory.
fn count_lines(disk: &Disk, root: &Path, path: &str) -> Result<u32> {
    let count = match disk {
        Disk::Missing => 0,
        Disk::Link(_) => 1,
        Disk::File { .. } => {
            let file = File::options()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(root.join(path))
                .with_context(|| format!("could not read {path}"))?;
            let (mut reader, mut buffer) = (file, [0u8; 64 * 1024]);
            let (mut lines, mut last) = (0u64, b'\n');
            loop {
                let read = reader
                    .read(&mut buffer)
                    .with_context(|| format!("could not read {path}"))?;
                if read == 0 {
                    break;
                }
                lines += buffer[..read].iter().filter(|b| **b == b'\n').count() as u64;
                last = buffer[read - 1];
            }
            lines + u64::from(last != b'\n')
        }
    };
    Ok(u32::try_from(count).unwrap_or(u32::MAX))
}

/// The lines of every hunk after the first `@@`, with a gap wherever lines were left out. `total` is the number
/// of lines on disk, needed to tell whether lines follow the last hunk.
fn hunks(out: &[u8], total: Option<u32>) -> Vec<Line> {
    let mut lines = Vec::new();
    let (mut old, mut new) = (1u32, 1u32);
    let mut started = false;
    for raw in out.split(|b| *b == b'\n') {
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
        if !started {
            continue;
        }
        let Some((&marker, text)) = raw.split_first() else {
            continue;
        };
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
    if total.is_some_and(|total| new <= total) {
        lines.push(gap());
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

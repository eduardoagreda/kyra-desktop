//! A name is any bytes, and the mode says what can be run.

use std::borrow::Cow;
use std::ffi::OsStr;
use std::fs::{self, File, Metadata};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub(super) fn open_regular(path: &Path) -> io::Result<File> {
    // NOFOLLOW: the name may have become a link since. NONBLOCK: or a pipe, which would stall.
    File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
}

pub(super) fn modified_nanos(meta: &Metadata) -> i128 {
    i128::from(meta.mtime()) * 1_000_000_000 + i128::from(meta.mtime_nsec())
}

pub(super) fn changed_at(path: &Path) -> io::Result<(i64, i64)> {
    fs::symlink_metadata(path).map(|meta| (meta.ctime(), meta.ctime_nsec()))
}

#[cfg(target_os = "linux")]
pub(super) fn file_clock_now() -> SystemTime {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: the place outlives the call, which only writes it. It does not fail for a clock the system has.
    unsafe { libc::clock_gettime(libc::CLOCK_REALTIME_COARSE, &mut now) };
    std::time::UNIX_EPOCH + std::time::Duration::new(now.tv_sec as u64, now.tv_nsec as u32)
}

#[cfg(not(target_os = "linux"))]
pub(super) fn file_clock_now() -> SystemTime {
    SystemTime::now()
}

pub(super) fn is_program(_: &Path, meta: &Metadata) -> bool {
    meta.mode() & 0o111 != 0
}

pub(super) fn path_in(root: &Path, entry: &[u8]) -> io::Result<PathBuf> {
    Ok(root.join(path_from_git(entry)))
}

pub(super) fn path_from_git(bytes: &[u8]) -> PathBuf {
    PathBuf::from(OsStr::from_bytes(bytes))
}

pub(super) fn path_to_git(path: &Path) -> Cow<'_, [u8]> {
    Cow::Borrowed(path.as_os_str().as_bytes())
}

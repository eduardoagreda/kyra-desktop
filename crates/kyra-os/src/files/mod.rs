//! What a file on disk says of itself, and the names `git` writes for it.

use std::borrow::Cow;
use std::fs::{File, Metadata};
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix as system;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as system;

/// Opens what was just seen to be a regular file, to read: never through a link, never waiting on a pipe.
pub fn open_regular(path: &Path) -> io::Result<File> {
    system::open_regular(path)
}

/// When the content was last modified, in nanoseconds since the epoch; negative before it.
pub fn modified_nanos(meta: &Metadata) -> i128 {
    system::modified_nanos(meta)
}

/// The seconds and nanoseconds of the last change of any kind to what is at `path`, permissions included; a link is
/// not followed. Unlike the time of the content, it cannot be set back. On Windows it is the change time the volume
/// keeps (NTFS), which a program can set back through the system's own calls; a volume that keeps none gives the time
/// of the content.
pub fn changed_at(path: &Path) -> io::Result<(i64, i64)> {
    system::changed_at(path)
}

/// The time now, by the clock that stamps what [`changed_at`] reads: a file changed after this call is not dated before
/// it. Linux stamps files from a coarse clock, up to a tick behind the one `SystemTime::now` reads.
pub fn file_clock_now() -> SystemTime {
    system::file_clock_now()
}

/// Whether the file at `path`, of which `meta` was read, can be run: it has any of the three execute bits. A system
/// without them tells by the name.
pub fn is_program(path: &Path, meta: &Metadata) -> bool {
    system::is_program(path, meta)
}

/// Where the entry of a tree that `git` writes as `entry` is on disk, below `root`. An error (`InvalidInput`) when the
/// system cannot hold that name. macOS and Linux hold any; Windows refuses what is not UTF-8, what it gives another
/// meaning (`CON` and the like, a colon, a final dot or space) and what would leave `root`. On Windows a name that could
/// be a short one, up to 8 characters ending in `~` and digits before the extension, is refused too, although a file
/// may really be called so.
pub fn path_in(root: &Path, entry: &[u8]) -> io::Result<PathBuf> {
    system::path_in(root, entry)
}

/// The path that `git` writes as `bytes` (on Windows UTF-8 with `/`; what is not UTF-8 is lost): a folder it says of the disk, or one to give back to it as an argument. For
/// an entry of a tree there is [`path_in`].
pub fn path_from_git(bytes: &[u8]) -> PathBuf {
    system::path_from_git(bytes)
}

/// The bytes `git` writes for `path`.
pub fn path_to_git(path: &Path) -> Cow<'_, [u8]> {
    system::path_to_git(path)
}

#[cfg(test)]
mod clock_tests {
    use super::*;
    use std::time::UNIX_EPOCH;

    #[test]
    fn a_file_written_after_the_clock_was_read_is_not_dated_before_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("file");
        for turn in 0..200 {
            let before = file_clock_now().duration_since(UNIX_EPOCH).expect("now");
            std::fs::write(&file, [turn]).expect("written");
            let (seconds, nanos) = changed_at(&file).expect("changed");
            let changed = (seconds as u64, nanos as u32);
            let before = (before.as_secs(), before.subsec_nanos());
            assert!(changed >= before, "turn {turn}: {changed:?} < {before:?}");
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::ffi::CString;
    use std::fs;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{symlink, PermissionsExt};
    use std::sync::mpsc;
    use std::thread;
    use std::time::{Duration, UNIX_EPOCH};

    fn set_mode(path: &Path, mode: u32) {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("mode");
    }

    fn meta(path: &Path) -> fs::Metadata {
        fs::metadata(path).expect("metadata")
    }

    #[test]
    fn a_link_is_not_followed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("file");
        fs::write(&file, b"x").expect("file");
        let link = dir.path().join("link");
        symlink(&file, &link).expect("link");
        open_regular(&file).expect("a regular file");
        let error = open_regular(&link).expect_err("a link");
        assert_eq!(error.raw_os_error(), Some(libc::ELOOP));
    }

    #[test]
    fn a_pipe_does_not_stall_the_open() {
        let dir = tempfile::tempdir().expect("tempdir");
        let pipe = dir.path().join("pipe");
        let name = CString::new(pipe.as_os_str().as_bytes()).expect("name");
        // SAFETY: `name` is a C string that outlives the call.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        let (done, opened) = mpsc::channel();
        // Nobody writes to the pipe: an open that waited would never come back.
        thread::spawn(move || done.send(open_regular(&pipe).map(drop)));
        opened
            .recv_timeout(Duration::from_secs(1))
            .expect("the open stalled")
            .expect("open");
    }

    #[test]
    fn a_change_of_permissions_counts_as_a_change() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("file");
        fs::write(&file, b"x").expect("file");
        set_mode(&file, 0o600);
        let (before, changed) = (meta(&file), changed_at(&file).expect("before"));
        // Some systems keep these times to a few milliseconds.
        thread::sleep(Duration::from_millis(20));
        set_mode(&file, 0o640);
        let after = meta(&file);
        assert!(changed_at(&file).expect("after") > changed);
        assert_eq!(modified_nanos(&after), modified_nanos(&before));
    }

    #[test]
    fn the_change_of_a_link_is_its_own() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("file");
        fs::write(&file, b"x").expect("file");
        let link = dir.path().join("link");
        symlink(&file, &link).expect("link");
        let made = changed_at(&link).expect("link");
        // Some systems keep these times to a few milliseconds.
        thread::sleep(Duration::from_millis(20));
        set_mode(&file, 0o640);
        assert_eq!(changed_at(&link).expect("link"), made);
        assert!(changed_at(&file).expect("file") > made);
        fs::remove_file(&file).expect("remove");
        assert_eq!(changed_at(&link).expect("to nothing"), made);
        let gone = changed_at(&file).expect_err("gone");
        assert_eq!(gone.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn a_time_is_told_in_nanoseconds_before_1970_too() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("file");
        let file = File::create(&path).expect("file");
        file.set_modified(UNIX_EPOCH + Duration::new(1_234_567_890, 123_456_789))
            .expect("after");
        assert_eq!(modified_nanos(&meta(&path)), 1_234_567_890_123_456_789);
        file.set_modified(UNIX_EPOCH - Duration::from_millis(1500))
            .expect("before");
        assert_eq!(modified_nanos(&meta(&path)), -1_500_000_000);
    }

    #[test]
    fn a_program_is_told_by_any_execute_bit() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("file");
        fs::write(&file, b"x").expect("file");
        for (mode, program) in [(0o644, false), (0o744, true), (0o654, true), (0o645, true)] {
            set_mode(&file, mode);
            assert_eq!(is_program(&file, &meta(&file)), program, "{mode:o}");
        }
    }

    #[test]
    fn a_name_that_is_not_text_comes_back_the_same() {
        let bytes = b"a/\xff\xfe.md";
        let path = path_from_git(bytes);
        assert!(path.to_str().is_none());
        assert!(path.starts_with("a"));
        assert_eq!(&path_to_git(&path)[..], bytes);
    }

    #[test]
    fn an_entry_whose_name_is_not_text_is_found_on_disk() {
        let root = Path::new("/r");
        let path = path_in(root, b"a/\xff\xfe.md").expect("a name");
        assert!(path.to_str().is_none());
        assert_eq!(path.as_os_str().as_bytes(), b"/r/a/\xff\xfe.md");
        // Names that another system would refuse.
        for name in ["CON", "a:b", "a.", "a "] {
            let path = path_in(root, name.as_bytes()).expect("a name");
            assert_eq!(path, root.join(name));
        }
    }
}

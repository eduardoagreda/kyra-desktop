//! What a file on disk says of itself, and the names `git` writes for it.

use std::borrow::Cow;
use std::fs::{File, Metadata};
use std::io;
use std::path::{Path, PathBuf};

mod unix;

/// Opens what was just seen to be a regular file, to read: never through a link, never waiting on a pipe.
pub fn open_regular(path: &Path) -> io::Result<File> {
    unix::open_regular(path)
}

/// When the content was last modified, in nanoseconds since the epoch; negative before it.
pub fn modified_nanos(meta: &Metadata) -> i128 {
    unix::modified_nanos(meta)
}

/// The seconds and nanoseconds of the last change of any kind, permissions included. Unlike the time of the content,
/// it cannot be set back.
pub fn changed_at(meta: &Metadata) -> (i64, i64) {
    unix::changed_at(meta)
}

/// Has any of the three execute bits.
pub fn is_program(meta: &Metadata) -> bool {
    unix::is_program(meta)
}

/// The path, or the target of a link, that `git` writes as `bytes`.
pub fn path_from_git(bytes: &[u8]) -> PathBuf {
    unix::path_from_git(bytes)
}

/// The bytes `git` writes for `path`.
pub fn path_to_git(path: &Path) -> Cow<'_, [u8]> {
    unix::path_to_git(path)
}

#[cfg(test)]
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
        let before = meta(&file);
        // Some systems keep these times to a few milliseconds.
        thread::sleep(Duration::from_millis(20));
        set_mode(&file, 0o640);
        let after = meta(&file);
        assert!(changed_at(&after) > changed_at(&before));
        assert_eq!(modified_nanos(&after), modified_nanos(&before));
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
            assert_eq!(is_program(&meta(&file)), program, "{mode:o}");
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
}

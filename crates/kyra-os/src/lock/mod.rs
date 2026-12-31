//! One holder for each lock file, freed when its process ends, however it ends.

use std::fs::File;
use std::io;
use std::path::Path;

#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix as system;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as system;

/// Holding this value holds the lock; it is freed when dropped or when its process ends.
pub struct Lock {
    _file: File,
}

impl Lock {
    /// Takes the lock at `path` without waiting, creating the file for its owner alone; `None` when somebody else
    /// holds it. The error names its step, "open" or "lock": see [`crate::step_of`].
    pub fn acquire(path: &Path) -> io::Result<Option<Lock>> {
        Ok(system::acquire(path)?.map(|file| Lock { _file: file }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ended::soon;
    #[cfg(unix)]
    use std::os::unix::io::AsRawFd;

    #[test]
    fn a_second_holder_is_told() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("lock");
        let first = Lock::acquire(&path).expect("first");
        assert!(first.is_some());
        assert!(Lock::acquire(&path).expect("second").is_none());
        drop(first);
        // Until every program another test is starting lets its copy of the file go, the lock is held.
        assert!(soon(|| Lock::acquire(&path).expect("third")).is_some());
    }

    #[cfg(unix)]
    #[test]
    fn a_lock_held_by_an_earlier_kyra_is_seen() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("lock");
        // What an installed Kyra does, without this crate.
        let file = std::fs::File::create(&path).expect("file");
        // SAFETY: flock on a descriptor this test owns.
        let held = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        assert_eq!(held, 0);
        assert!(Lock::acquire(&path).expect("acquire").is_none());
    }

    #[test]
    fn a_lock_that_cannot_be_opened_says_so() {
        let dir = tempfile::tempdir().expect("tempdir");
        let error = Lock::acquire(dir.path()).err().expect("a folder");
        assert!(error.to_string().starts_with("open: "), "{error}");
    }
}

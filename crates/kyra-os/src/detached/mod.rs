//! A program that goes on by itself after the one that started it ends.

use std::ffi::OsStr;
use std::io;
use std::path::Path;
use std::process::Child;

mod unix;

/// Starts `program` with `env` added to the caller's variables, in a session of its own: no input, its output and
/// errors appended to `log`, a file for its owner alone, and nothing else the caller had open. The error names its
/// step, "open", "clone" or "start": see [`crate::step_of`].
pub fn start(
    program: &Path,
    args: &[&str],
    env: &[(&str, &OsStr)],
    log: &Path,
) -> io::Result<Child> {
    unix::start(program, args, env, log)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::Read;
    use std::os::fd::{FromRawFd, OwnedFd};
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;
    use std::process::Child;
    use std::time::{Duration, Instant};

    /// Ends the program a test started, whether its assertions held or not.
    struct Ended(Child);

    impl Drop for Ended {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn sleeper(log: &Path) -> Ended {
        Ended(start(Path::new("/bin/sleep"), &["5"], &[], log).expect("start"))
    }

    #[test]
    fn it_goes_on_in_a_session_of_its_own() {
        let dir = tempfile::tempdir().expect("tempdir");
        let child = sleeper(&dir.path().join("log"));
        let pid = child.0.id() as libc::pid_t;
        // SAFETY: a plain query about a process this test started.
        assert_eq!(unsafe { libc::getsid(pid) }, pid);
    }

    #[test]
    fn what_the_caller_had_open_does_not_live_on() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut ends = [0; 2];
        // SAFETY: `pipe` fills the two descriptors, without close-on-exec, and each gets one owner.
        let (read, write) = unsafe {
            assert_eq!(libc::pipe(ends.as_mut_ptr()), 0);
            (OwnedFd::from_raw_fd(ends[0]), OwnedFd::from_raw_fd(ends[1]))
        };
        let _child = sleeper(&dir.path().join("log"));
        drop(write);
        let asked = Instant::now();
        let read = fs::File::from(read).read(&mut [0]).expect("read");
        assert_eq!(read, 0);
        assert!(
            asked.elapsed() < Duration::from_secs(1),
            "the program holds the pipe"
        );
    }

    #[test]
    fn what_it_says_is_added_to_the_log() {
        let dir = tempfile::tempdir().expect("tempdir");
        let log = dir.path().join("log");
        for word in ["one", "two"] {
            let child = start(Path::new("/bin/echo"), &[word], &[], &log).expect("start");
            Ended(child).0.wait().expect("wait");
        }
        assert_eq!(fs::read_to_string(&log).expect("log"), "one\ntwo\n");
        let mode = fs::metadata(&log).expect("metadata").permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn a_failure_says_which_step_failed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let step = |program: &str, log: &Path| {
            let error = start(Path::new(program), &[], &[], log).expect_err("no start");
            let (step, cause) = crate::step_of(error);
            assert_eq!(cause.raw_os_error(), Some(libc::ENOENT));
            step
        };
        assert_eq!(
            step("/bin/echo", &dir.path().join("gone/log")),
            Some("open")
        );
        assert_eq!(step("/nonexistent", &dir.path().join("log")), Some("start"));
    }
}

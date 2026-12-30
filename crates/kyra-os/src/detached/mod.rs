//! A program that goes on by itself after the one that started it ends.

use std::ffi::OsStr;
use std::io;
use std::path::Path;

mod unix;

/// A program that was started. Dropping this neither ends it nor collects it.
#[derive(Debug)]
pub struct Started(unix::Program);

impl Started {
    /// Its number.
    pub fn id(&self) -> u32 {
        self.0.id()
    }

    /// Waits until it ends, and collects it.
    pub fn wait(&mut self) -> io::Result<()> {
        unix::wait(&mut self.0)
    }
}

/// Starts `program` with `env` added to the caller's variables, in a session of its own: no input, its output and
/// errors appended to `log`, a file for its owner alone, and nothing else the caller had open on a descriptor below
/// 4096, or below the system's own limit if that is lower: one at or past it is inherited. The error names its step,
/// "open", "clone" or "start": see [`crate::step_of`].
pub fn start(
    program: &Path,
    args: &[&str],
    env: &[(&str, &OsStr)],
    log: &Path,
) -> io::Result<Started> {
    unix::start(program, args, env, log).map(Started)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ended::Ended;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;

    fn sleeper(log: &Path) -> Ended {
        Ended(
            start(Path::new("/bin/sleep"), &["5"], &[], log)
                .expect("start")
                .0,
        )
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
    fn what_it_says_is_added_to_the_log() {
        let dir = tempfile::tempdir().expect("tempdir");
        let log = dir.path().join("log");
        for word in ["one", "two"] {
            let mut child = start(Path::new("/bin/echo"), &[word], &[], &log).expect("start");
            child.wait().expect("wait");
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

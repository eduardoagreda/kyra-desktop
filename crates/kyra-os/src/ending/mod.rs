//! Asking a process to end, and being asked.

use std::io;

mod unix;

/// Asks the process `pid` to end. One that is gone already is not an error.
pub fn ask(pid: u32) -> io::Result<()> {
    unix::ask(pid)
}

/// Whether `pid` is a process of this user that is alive; one that ended and nobody collected still counts.
/// [`crate::processes::exists`] differs: it counts someone else's too.
pub fn is_running(pid: u32) -> bool {
    unix::is_running(pid)
}

/// Runs `last` on a thread of its own when this process is asked to end, then lets it end. It ends too when `last`
/// panics, and a second request ends it while `last` is stuck.
pub fn on_request(last: impl FnOnce() + Send + 'static) -> io::Result<()> {
    unix::on_request(last)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ended::Ended;
    use crate::pid::signalable;
    use std::io;
    use std::os::unix::process::ExitStatusExt;
    use std::process::Command;

    fn sleeper() -> Ended {
        Ended(Command::new("/bin/sleep").arg("5").spawn().expect("sleep"))
    }

    #[test]
    fn asking_ends_one_that_is_running() {
        let mut child = sleeper();
        assert!(is_running(child.0.id()));
        ask(child.0.id()).expect("ask");
        let status = child.0.wait().expect("wait");
        assert_eq!(status.signal(), Some(libc::SIGTERM));
    }

    #[test]
    fn asking_one_that_ended_is_not_an_error() {
        let mut child = sleeper();
        child.0.kill().expect("kill");
        child.0.wait().expect("wait");
        assert!(!is_running(child.0.id()));
        ask(child.0.id()).expect("already gone");
    }

    #[test]
    fn a_number_that_is_no_process_is_never_signalled() {
        // To `kill`, 0 is the caller's group, 1 the system's first process and `u32::MAX` every process.
        for pid in [0, 1, u32::MAX] {
            // Checked first: with the guard broken, the calls below would reach every process of the person.
            assert_eq!(signalable(pid), None, "{pid}");
            let error = ask(pid).expect_err("no process");
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "{pid}");
            assert!(!is_running(pid), "{pid}");
        }
    }
}

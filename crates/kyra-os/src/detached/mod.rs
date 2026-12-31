//! A program that goes on by itself after the one that started it ends.

use std::ffi::OsStr;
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

/// A program that was started. Dropping this neither ends it nor collects it.
#[derive(Debug)]
pub struct Started(system::Program);

impl Started {
    /// Its number.
    pub fn id(&self) -> u32 {
        self.0.id()
    }

    /// Waits until it ends, and collects it.
    pub fn wait(&mut self) -> io::Result<()> {
        system::wait(&mut self.0)
    }
}

/// Starts `program` with `env` added to the caller's variables, in a session of its own: no input, its output and
/// errors appended to `log`, a file for its owner alone, and nothing else the caller had open on a descriptor below
/// 4096, or below the system's own limit if that is lower: one at or past it is inherited. The error names its step,
/// "open", "clone" or "start": see [`crate::step_of`].
///
/// On Windows the program has no console and a group of its own, `program` is a path that is not looked for in
/// `PATH`, and it inherits no handle but those of its input and its log, however many the caller has.
pub fn start(
    program: &Path,
    args: &[&str],
    env: &[(&str, &OsStr)],
    log: &Path,
) -> io::Result<Started> {
    system::start(program, args, env, log).map(Started)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use crate::ended::Ended;
    #[cfg(windows)]
    use std::ffi::OsStr;
    use std::fs;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;

    #[cfg(unix)]
    fn sleeper(log: &Path) -> Ended {
        Ended(
            start(Path::new("/bin/sleep"), &["5"], &[], log)
                .expect("start")
                .0,
        )
    }

    #[cfg(unix)]
    #[test]
    fn it_goes_on_in_a_session_of_its_own() {
        let dir = tempfile::tempdir().expect("tempdir");
        let child = sleeper(&dir.path().join("log"));
        let pid = child.0.id() as libc::pid_t;
        // SAFETY: a plain query about a process this test started.
        assert_eq!(unsafe { libc::getsid(pid) }, pid);
    }

    #[cfg(unix)]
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

    #[cfg(unix)]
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

    /// `cmd.exe`, told to run `command`.
    #[cfg(windows)]
    fn told(command: &str, env: &[(&str, &OsStr)], log: &Path) -> Started {
        let cmd = std::env::var_os("ComSpec").expect("ComSpec");
        start(Path::new(&cmd), &["/d", "/c", command], env, log).expect("start")
    }

    #[cfg(windows)]
    #[test]
    fn what_it_says_reaches_the_log() {
        let dir = tempfile::tempdir().expect("tempdir");
        let log = dir.path().join("log");
        for command in ["echo one", "echo two 1>&2"] {
            told(command, &[], &log).wait().expect("wait");
        }
        let said = fs::read_to_string(&log).expect("log");
        let words: Vec<_> = said.split_whitespace().collect();
        assert_eq!(words, ["one", "two"]);
        crate::win::tests::assert_of_this_account_alone(&crate::win::tests::access_list_of(&log));
    }

    #[cfg(windows)]
    #[test]
    fn it_gets_the_callers_variables_and_those_added() {
        let dir = tempfile::tempdir().expect("tempdir");
        let log = dir.path().join("log");
        let added = [("KYRA_TEST_ADDED", OsStr::new("added"))];
        told("echo %KYRA_TEST_ADDED% %SystemRoot%", &added, &log)
            .wait()
            .expect("wait");
        let said = fs::read_to_string(&log).expect("log");
        let root = std::env::var("SystemRoot").expect("SystemRoot");
        assert_eq!(said.trim(), format!("added {root}"));
    }

    /// Run by the next test, as a program of its own.
    #[cfg(windows)]
    #[test]
    #[ignore = "a program that another test starts"]
    fn says_its_code_page() {
        // SAFETY: a plain query; 0 with no console.
        let page = unsafe { windows_sys::Win32::System::Console::GetConsoleCP() };
        println!("code page: {page}.");
    }

    #[cfg(windows)]
    #[test]
    fn it_has_no_console() {
        let dir = tempfile::tempdir().expect("tempdir");
        let log = dir.path().join("log");
        let this = std::env::current_exe().expect("this program");
        let args = [
            "--exact",
            "detached::tests::says_its_code_page",
            "--ignored",
            "--nocapture",
        ];
        start(&this, &args, &[], &log)
            .expect("start")
            .wait()
            .expect("wait");
        let said = fs::read_to_string(&log).expect("log");
        assert!(said.contains("code page: 0."), "{said}");
    }

    #[cfg(windows)]
    #[test]
    fn a_failure_names_the_step_that_failed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let step = |program: &Path, log: &Path| {
            let error = start(program, &[], &[], log).expect_err("no start");
            let (step, cause) = crate::step_of(error);
            assert_eq!(cause.kind(), io::ErrorKind::NotFound, "{cause}");
            step
        };
        let cmd = std::env::var_os("ComSpec").expect("ComSpec");
        assert_eq!(
            step(Path::new(&cmd), &dir.path().join("gone/log")),
            Some("open")
        );
        assert_eq!(
            step(&dir.path().join("none.exe"), &dir.path().join("log")),
            Some("start")
        );
    }
}

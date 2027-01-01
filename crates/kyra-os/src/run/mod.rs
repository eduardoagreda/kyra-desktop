//! Running a program within limits of time and output.

use anyhow::Result;
use std::process::{Command, ExitStatus};
use std::time::Duration;

#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix as system;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as system;

/// What a run may take.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// The most bytes read of its output.
    pub output: usize,
    /// How much of the end of its errors is kept.
    pub errors: usize,
    pub time: Duration,
}

/// What a program that ran printed, and how it ended.
pub struct Captured {
    /// The beginning of its output, up to the limit.
    pub stdout: Vec<u8>,
    /// There was more, and it was stopped there.
    pub cut: bool,
    pub status: ExitStatus,
    errors: system::Tail,
}

impl Captured {
    /// The end of what it printed on stderr. Everyone who could hold that pipe is gone, unless one left the group:
    /// it is not waited for long.
    pub fn stderr(&mut self) -> &[u8] {
        self.errors.end()
    }
}

/// Runs `command` in a process group of its own, giving it `stdin`, within `limits`; `what` names it in the errors.
/// Whatever happens, nothing of the group is left, nor a thread or a pipe of this process. On Windows the group is a
/// job, no console window shows, and the flags `command` is created with are replaced. There a thread that reads a pipe
/// which a program outside the job keeps open may be left behind, when it cannot be taken out of its read.
pub fn capture(
    command: &mut Command,
    what: &str,
    stdin: &[u8],
    limits: Limits,
) -> Result<Captured> {
    system::capture(command, what, stdin, limits)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::processes::exists;
    use std::fs;
    use std::thread;
    use std::time::Instant;

    fn sh(script: &str) -> Command {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", script]);
        command
    }

    fn limits(time: Duration) -> Limits {
        Limits {
            output: 2 * 1024 * 1024,
            errors: 1024,
            time,
        }
    }

    const PLENTY: Duration = Duration::from_secs(10);

    #[test]
    fn what_it_says_and_how_it_ended() {
        let mut command = sh("echo out; echo wrong >&2; exit 3");
        let mut run = capture(&mut command, "sh", &[], limits(PLENTY)).expect("run");
        assert_eq!(run.stdout, b"out\n");
        assert!(!run.cut);
        assert_eq!(run.status.code(), Some(3));
        assert_eq!(run.stderr(), b"wrong\n");
    }

    #[test]
    fn more_than_the_limit_is_cut_and_told() {
        let started = Instant::now();
        let ten = Limits {
            output: 10,
            ..limits(PLENTY)
        };
        // It ends by itself: with the signal broken, one that never stops would fill its pipe and be waited for ever.
        let mut command = sh("echo 12345678901234567890; sleep 30");
        let run = capture(&mut command, "sh", &[], ten).expect("run");
        assert_eq!(run.stdout, b"1234567890");
        assert!(run.cut);
        assert!(started.elapsed() < PLENTY, "the cut ended it");
    }

    #[test]
    fn it_ends_at_its_limit_of_time() {
        let time = Duration::from_millis(200);
        let error = capture(&mut sh("sleep 30"), "sh", &[], limits(time))
            .err()
            .expect("too long");
        assert_eq!(error.to_string(), "sh timed out after 200 ms");
    }

    #[test]
    fn a_helper_that_keeps_the_output_does_not_hold_the_run() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let file = tmp.path().join("helper");
        // What a run that timed out printed is not given back: the helper's number is also left in a file.
        let mut command = sh(r#"sleep 30 & echo $!; echo $! > "$0""#);
        command.arg(&file);
        // Long enough for the shell to start and leave the number on a loaded computer.
        let time = Duration::from_secs(2);
        let error = capture(&mut command, "sh", &[], limits(time))
            .err()
            .expect("the output stays open");
        assert_eq!(error.to_string(), "sh timed out after 2000 ms");
        let said = fs::read_to_string(&file).expect("its number");
        let helper: u32 = said.trim().parse().expect("a number");
        // Whoever adopted it collects it in a moment.
        let deadline = Instant::now() + Duration::from_secs(2);
        while exists(helper) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        assert!(!exists(helper), "nothing stays behind");
    }

    #[test]
    fn a_large_input_and_a_large_output_do_not_block() {
        let input: Vec<u8> = (0..=u8::MAX).cycle().take(1024 * 1024).collect();
        let run = capture(&mut sh("cat"), "sh", &input, limits(PLENTY)).expect("run");
        assert!(run.stdout == input, "{} bytes", run.stdout.len());
        assert!(!run.cut);
        assert!(run.status.success());
    }

    #[test]
    fn only_the_end_of_its_errors_is_kept() {
        // More than a pipe holds: it is read while the program runs.
        let mut command = sh("yes | head -c 1000000 >&2; printf END >&2");
        let four = Limits {
            errors: 4,
            ..limits(PLENTY)
        };
        let mut run = capture(&mut command, "sh", &[], four).expect("run");
        assert!(run.status.success());
        assert_eq!(run.stderr(), b"\nEND");
    }
}

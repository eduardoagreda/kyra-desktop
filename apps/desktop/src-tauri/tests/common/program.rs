//! Programs a test writes and then runs, such as a fake `git`.
//!
//! Linux refuses to run a file that any process holds open for writing (`ETXTBSY`). Tests run in
//! threads, so a child forked by one thread inherits whatever another has open until it execs: a test
//! that writes a program itself can find it busy. Here a child process does the writing, so this
//! process never has a write descriptor to the program for anyone to inherit. The child is waited for,
//! and whatever it forks is its own, so every write descriptor is closed when these return.

use std::ffi::OsStr;
use std::path::Path;
use std::process::{Command, Stdio};

/// Writes `text` at `path` and makes it executable.
pub fn write_program(path: &Path, text: &str) {
    // The text travels as an argument: no pipe for another thread's child to hold open.
    run(
        "/bin/sh",
        &[
            "-c".as_ref(),
            r#"printf '%s' "$2" > "$1" && chmod 755 "$1""#.as_ref(),
            "sh".as_ref(),
            path.as_os_str(),
            text.as_ref(),
        ],
    );
}

/// Copies the program at `from` to `to`, keeping its mode.
pub fn copy_program(from: &Path, to: &Path) {
    run("/bin/cp", &[from.as_os_str(), to.as_os_str()]);
}

fn run(program: &str, args: &[&OsStr]) {
    let status = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .status()
        .expect(program);
    assert!(status.success(), "{program}: {status}");
}

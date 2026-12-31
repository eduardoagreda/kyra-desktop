//! SIGTERM ends a process that watches for it, whatever becomes of its last words. Each case runs
//! `on_sigterm` in a process of its own: this test binary, re-run as the helper.
// Signals are Unix's own. Windows' request to end is tested in `kyra-os`.
#![cfg(unix)]

use kyra_sessiond::shutdown::on_sigterm;
use std::os::unix::process::ExitStatusExt;
use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

const DEADLINE: Duration = Duration::from_secs(5);
const HELPER: &str = "helper_watches_for_sigterm";
/// Where the helper writes its marker files.
const DIR: &str = "KYRA_TEST_DIR";
/// What the helper's last words do: `panic` or `hang`.
const LAST: &str = "KYRA_TEST_LAST";

#[test]
#[ignore = "helper process for the SIGTERM tests"]
fn helper_watches_for_sigterm() {
    let Some(dir) = std::env::var_os(DIR).map(PathBuf::from) else {
        return;
    };
    let hang = std::env::var(LAST).expect("mode") == "hang";
    let started = dir.join("last");
    on_sigterm(move || {
        std::fs::write(started, "").expect("marker");
        assert!(hang, "the last words failed");
        loop {
            sleep(Duration::from_secs(1));
        }
    })
    .expect("watch");
    std::fs::write(dir.join("ready"), "").expect("marker");
    // Ends by itself if the test that started it is gone.
    sleep(Duration::from_secs(30));
}

/// Killed when the test ends.
struct Helper(Child);

impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Helper {
    fn start(dir: &std::path::Path, last: &str) -> Self {
        let child = Command::new(std::env::current_exe().expect("exe"))
            .args(["--ignored", "--exact", HELPER])
            .env(DIR, dir)
            .env(LAST, last)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("helper");
        let helper = Helper(child);
        wait_for(&dir.join("ready"));
        helper
    }

    fn terminate(&self) {
        // SAFETY: SIGTERM to the helper this test started and has not reaped.
        unsafe { libc::kill(self.0.id() as i32, libc::SIGTERM) };
    }

    fn ended(&mut self) -> Option<ExitStatus> {
        let start = Instant::now();
        while start.elapsed() < DEADLINE {
            if let Some(status) = self.0.try_wait().expect("wait") {
                return Some(status);
            }
            sleep(Duration::from_millis(20));
        }
        None
    }
}

fn wait_for(marker: &std::path::Path) {
    let start = Instant::now();
    while !marker.exists() {
        assert!(start.elapsed() < DEADLINE, "no {}", marker.display());
        sleep(Duration::from_millis(20));
    }
}

#[test]
fn last_words_that_panic_still_let_the_signal_end_the_process() {
    let dir = tempfile::tempdir().expect("dir");
    let mut helper = Helper::start(dir.path(), "panic");

    helper.terminate();

    let status = helper.ended().expect("it ends");
    assert_eq!(status.signal(), Some(libc::SIGTERM));
}

#[test]
fn a_second_signal_ends_a_process_whose_last_words_are_stuck() {
    let dir = tempfile::tempdir().expect("dir");
    let mut helper = Helper::start(dir.path(), "hang");
    helper.terminate();
    wait_for(&dir.path().join("last"));
    assert!(helper.0.try_wait().expect("wait").is_none(), "it is stuck");

    helper.terminate();

    let status = helper.ended().expect("it ends");
    assert_eq!(status.signal(), Some(libc::SIGTERM));
}

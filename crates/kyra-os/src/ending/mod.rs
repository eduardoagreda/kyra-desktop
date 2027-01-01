//! Asking a process to end, and being asked.

use std::io;

#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix as system;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as system;

/// Asks the process `pid` to end. One that is gone already is not an error, and another account's is refused with
/// `PermissionDenied`. On Windows only a process that called [`on_request`] can be asked: for another that is alive
/// this fails.
pub fn ask(pid: u32) -> io::Result<()> {
    system::ask(pid)
}

/// Whether `pid` is a process of this user that is alive; one that ended and nobody collected still counts.
/// [`crate::processes::exists`] differs: it counts someone else's too.
pub fn is_running(pid: u32) -> bool {
    system::is_running(pid)
}

/// Runs `last` on a thread of its own when this process is asked to end, then lets it end. It ends too when `last`
/// panics, and a second request ends it while `last` is stuck. On Windows the close of the session asks too, and so does a
/// request to close its window.
pub fn on_request(last: impl FnOnce() + Send + 'static) -> io::Result<()> {
    system::on_request(last)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ended::Ended;
    use crate::pid::signalable;
    use std::io;
    #[cfg(unix)]
    use std::os::unix::process::ExitStatusExt;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::thread;
    use std::time::{Duration, Instant};

    #[cfg(unix)]
    fn sleeper() -> Ended {
        Ended(Command::new("/bin/sleep").arg("5").spawn().expect("sleep"))
    }

    #[cfg(unix)]
    #[test]
    fn asking_ends_one_that_is_running() {
        let mut child = sleeper();
        assert!(is_running(child.0.id()));
        ask(child.0.id()).expect("ask");
        let status = child.0.wait().expect("wait");
        assert_eq!(status.signal(), Some(libc::SIGTERM));
    }

    #[cfg(unix)]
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

    #[cfg(windows)]
    #[test]
    fn one_of_another_account_may_not_be_asked() {
        // 4 is the system's own process.
        let error = ask(4).expect_err("not ours");
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied, "{error}");
        assert!(!is_running(4));
    }

    /// Run by the tests below, as a program of its own: it says its last words to the files of a folder.
    #[test]
    #[ignore = "a program that another test starts"]
    fn listens_until_asked() {
        let folder = PathBuf::from(std::env::var_os("KYRA_TEST_FOLDER").expect("folder"));
        let stuck = std::env::var_os("KYRA_TEST_STUCK").is_some();
        let said = folder.join("last");
        on_request(move || {
            std::fs::write(said, b"said").expect("last words");
            if stuck {
                loop {
                    thread::park();
                }
            }
        })
        .expect("listen");
        std::fs::write(folder.join("ready"), b"").expect("ready");
        // Ends by itself if nobody asks.
        thread::sleep(Duration::from_secs(20));
    }

    /// A program that listens, once it does.
    fn listener(folder: &Path, stuck: bool) -> Ended {
        let mut command = Command::new(std::env::current_exe().expect("this program"));
        command
            .args(["--exact", "ending::tests::listens_until_asked", "--ignored"])
            .env("KYRA_TEST_FOLDER", folder);
        if stuck {
            command.env("KYRA_TEST_STUCK", "1");
        }
        let child = Ended(command.spawn().expect("spawn"));
        appears(&folder.join("ready"));
        child
    }

    fn appears(path: &Path) {
        assert!(
            within_10_s(|| path.exists().then_some(())).is_some(),
            "{} never appeared",
            path.display()
        );
    }

    fn within_10_s<T>(mut ask: impl FnMut() -> Option<T>) -> Option<T> {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(10) {
            if let Some(given) = ask() {
                return Some(given);
            }
            thread::sleep(Duration::from_millis(10));
        }
        None
    }

    fn ends(child: &mut Ended) {
        assert!(
            within_10_s(|| child.0.try_wait().expect("wait")).is_some(),
            "it goes on"
        );
    }

    #[test]
    fn one_that_listens_says_its_last_words_and_ends() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut child = listener(dir.path(), false);
        assert!(is_running(child.0.id()));
        ask(child.0.id()).expect("ask");
        ends(&mut child);
        assert_eq!(
            std::fs::read(dir.path().join("last")).expect("said"),
            b"said"
        );
        assert!(!is_running(child.0.id()));
    }

    #[test]
    fn a_second_request_ends_one_stuck_in_its_last_words() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut child = listener(dir.path(), true);
        ask(child.0.id()).expect("ask");
        appears(&dir.path().join("last"));
        assert!(is_running(child.0.id()));
        ask(child.0.id()).expect("ask again");
        ends(&mut child);
    }

    #[cfg(windows)]
    #[test]
    fn the_close_of_the_session_is_heard_too() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            FindWindowW, SendMessageW, WM_ENDSESSION,
        };
        let dir = tempfile::tempdir().expect("tempdir");
        let mut child = listener(dir.path(), false);
        let class = crate::win::wide("kyra-end").expect("class");
        let title = crate::win::wide(child.0.id().to_string()).expect("title");
        // SAFETY: both end in NUL.
        let window = unsafe { FindWindowW(class.as_ptr(), title.as_ptr()) };
        assert!(!window.is_null(), "no window");
        // What Windows sends when the session does close; it comes back once the program is done with it.
        // SAFETY: a message with no pointers.
        unsafe { SendMessageW(window, WM_ENDSESSION, 1, 0) };
        ends(&mut child);
        assert_eq!(
            std::fs::read(dir.path().join("last")).expect("said"),
            b"said"
        );
    }

    #[cfg(windows)]
    fn window_of(child: &Ended) -> windows_sys::Win32::Foundation::HWND {
        use windows_sys::Win32::UI::WindowsAndMessaging::FindWindowW;
        let class = crate::win::wide("kyra-end").expect("class");
        let title = crate::win::wide(child.0.id().to_string()).expect("title");
        // SAFETY: both end in NUL.
        let window = unsafe { FindWindowW(class.as_ptr(), title.as_ptr()) };
        assert!(!window.is_null(), "no window");
        window
    }

    #[cfg(windows)]
    #[test]
    fn a_close_of_its_window_asks_too() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_CLOSE};
        let dir = tempfile::tempdir().expect("tempdir");
        let mut child = listener(dir.path(), false);
        // SAFETY: a message with no pointers.
        unsafe { SendMessageW(window_of(&child), WM_CLOSE, 0, 0) };
        ends(&mut child);
        assert_eq!(
            std::fs::read(dir.path().join("last")).expect("said"),
            b"said"
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_request_ends_one_stuck_in_its_last_words_at_the_close_of_the_session() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{SendNotifyMessageW, WM_ENDSESSION};
        let dir = tempfile::tempdir().expect("tempdir");
        let mut child = listener(dir.path(), true);
        // Without waiting for it: it does not come back.
        // SAFETY: a message with no pointers.
        assert_ne!(
            unsafe { SendNotifyMessageW(window_of(&child), WM_ENDSESSION, 1, 0) },
            0
        );
        appears(&dir.path().join("last"));
        assert!(is_running(child.0.id()));
        ask(child.0.id()).expect("ask");
        ends(&mut child);
    }

    /// A program that ends by itself and does not listen.
    #[cfg(windows)]
    fn deaf() -> Ended {
        Ended(
            Command::new("ping")
                .args(["-n", "6", "127.0.0.1"])
                .stdout(std::process::Stdio::null())
                .spawn()
                .expect("ping"),
        )
    }

    #[cfg(windows)]
    #[test]
    fn one_that_does_not_listen_cannot_be_asked() {
        let child = deaf();
        assert!(is_running(child.0.id()));
        let error = ask(child.0.id()).expect_err("no event");
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
    }

    #[cfg(windows)]
    #[test]
    fn one_that_ended_is_neither_running_nor_an_error_to_ask() {
        let mut child = deaf();
        child.0.kill().expect("kill");
        child.0.wait().expect("wait");
        // Its number is still its own, as `child` keeps a handle on it.
        assert!(!is_running(child.0.id()));
        ask(child.0.id()).expect("already gone");
    }
}

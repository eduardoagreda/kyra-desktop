//! What the tests share, now that some of them start programs beside the others.

use std::process::Child;
use std::thread;
use std::time::{Duration, Instant};

/// Ends the program a test started, whether its assertions held or not.
pub(crate) struct Ended(pub(crate) Child);

impl Drop for Ended {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// What `ask` gives, asked again for up to 2 s while it gives nothing. For what a test let go of: a program that
/// another test is starting holds a copy of every descriptor of this process until it runs its own code, so a lock or
/// a listener may go on for a moment. On macOS a socket is made and marked in two steps, and a program started between
/// them holds it for its whole life: that is too rare to wait for.
pub(crate) fn soon<T>(mut ask: impl FnMut() -> Option<T>) -> Option<T> {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let given = ask();
        if given.is_some() || Instant::now() >= deadline {
            return given;
        }
        thread::sleep(Duration::from_millis(10));
    }
}

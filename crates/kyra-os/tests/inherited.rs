//! What a program started apart does not take with it. Alone in this file, and so in a process of its own: a program
//! that another test started would hold the pipe too, and its end would never come.

use kyra_os::detached::{self, Started};
use kyra_os::stop;
use std::fs::File;
use std::io::Read;
use std::os::fd::{FromRawFd, OwnedFd};
use std::path::Path;
use std::time::{Duration, Instant};

/// Ends the program, whether the assertions held or not.
struct Ended(Started);

impl Drop for Ended {
    fn drop(&mut self) {
        let _ = stop::kill_hard(self.0.id());
        let _ = self.0.wait();
    }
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
    let log = dir.path().join("log");
    let _child = Ended(detached::start(Path::new("/bin/sleep"), &["5"], &[], &log).expect("start"));
    drop(write);
    let asked = Instant::now();
    let read = File::from(read).read(&mut [0]).expect("read");
    assert_eq!(read, 0);
    assert!(
        asked.elapsed() < Duration::from_secs(1),
        "the program holds the pipe"
    );
}

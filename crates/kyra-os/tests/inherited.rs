//! What a program started apart does not take with it. Alone in this file, and so in a process of its own: a program
//! that another test started would hold the pipe too, and its end would never come.

use kyra_os::detached;
#[cfg(unix)]
use kyra_os::detached::Started;
#[cfg(unix)]
use kyra_os::stop;
use std::fs::File;
use std::io::Read;
#[cfg(unix)]
use std::os::fd::{FromRawFd, OwnedFd};
use std::path::Path;
use std::time::{Duration, Instant};

#[cfg(unix)]
/// Ends the program, whether the assertions held or not.
struct Ended(Started);

#[cfg(unix)]
impl Drop for Ended {
    fn drop(&mut self) {
        let _ = stop::kill_hard(self.0.id());
        let _ = self.0.wait();
    }
}

#[cfg(unix)]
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

#[cfg(windows)]
#[test]
fn no_handle_of_the_callers_lives_on() {
    use std::os::windows::io::{FromRawHandle, OwnedHandle};
    use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
    use windows_sys::Win32::System::Pipes::CreatePipe;

    let dir = tempfile::tempdir().expect("tempdir");
    let inheritable = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: std::ptr::null_mut(),
        bInheritHandle: 1,
    };
    let (mut read, mut write) = (std::ptr::null_mut(), std::ptr::null_mut());
    // SAFETY: `CreatePipe` fills the two handles, and each gets one owner.
    let (read, write) = unsafe {
        assert_ne!(CreatePipe(&mut read, &mut write, &inheritable, 0), 0);
        (
            OwnedHandle::from_raw_handle(read),
            OwnedHandle::from_raw_handle(write),
        )
    };
    // Some 4 s, by itself.
    let ping =
        Path::new(&std::env::var_os("SystemRoot").expect("SystemRoot")).join(r"System32\PING.EXE");
    let log = dir.path().join("log");
    let mut child = detached::start(&ping, &["-n", "5", "127.0.0.1"], &[], &log).expect("start");
    drop(write);
    let asked = Instant::now();
    // The end of a pipe whose writers are all gone.
    let read = File::from(read).read(&mut [0]).expect("read");
    assert_eq!(read, 0);
    assert!(
        asked.elapsed() < Duration::from_secs(1),
        "the program holds the pipe"
    );
    child.wait().expect("wait");
}

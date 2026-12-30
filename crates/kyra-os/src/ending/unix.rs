//! SIGTERM, sent and received.

use crate::pid::signalable;
use std::io::{self, Read};
use std::os::fd::IntoRawFd;
use std::os::unix::net::UnixStream;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicI32, Ordering};
use std::thread;

/// Write end of the pair the handler wakes the waiting thread through.
static WAKE: AtomicI32 = AtomicI32::new(-1);

extern "C" fn wake(_: libc::c_int) {
    // SAFETY: `write` is async-signal-safe and reads one byte of a static.
    unsafe { libc::write(WAKE.load(Ordering::SeqCst), b"!".as_ptr().cast(), 1) };
}

pub(super) fn ask(pid: u32) -> io::Result<()> {
    let pid = signalable(pid).ok_or(io::ErrorKind::InvalidInput)?;
    // SAFETY: plain syscall on one process.
    if unsafe { libc::kill(pid, libc::SIGTERM) } == -1 {
        let error = io::Error::last_os_error();
        if error.raw_os_error() != Some(libc::ESRCH) {
            return Err(error);
        }
    }
    Ok(())
}

pub(super) fn is_running(pid: u32) -> bool {
    // SAFETY: signal 0 only probes for existence.
    signalable(pid).is_some_and(|pid| unsafe { libc::kill(pid, 0) } == 0)
}

/// SIGTERM, caught by a handler rather than a blocked mask: programs started from here get the default back.
pub(super) fn on_request(last: impl FnOnce() + Send + 'static) -> io::Result<()> {
    let (mut woken, waker) = UnixStream::pair()?;
    WAKE.store(waker.into_raw_fd(), Ordering::SeqCst);
    thread::Builder::new()
        .name("kyra-term".into())
        .spawn(move || {
            if woken.read_exact(&mut [0]).is_ok() {
                // A panic is already reported by the hook; the process still has to end.
                let _ = catch_unwind(AssertUnwindSafe(last));
            }
            // SAFETY: plain syscalls: the default action comes back and the signal is raised again.
            unsafe {
                libc::signal(libc::SIGTERM, libc::SIG_DFL);
                libc::raise(libc::SIGTERM);
            }
        })?;
    // SAFETY: a zeroed `sigaction` with an empty mask is valid, and `wake` is async-signal-safe.
    let installed = unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = wake as extern "C" fn(libc::c_int) as libc::sighandler_t;
        // The default action is back after the first delivery, so a second signal cannot be held.
        action.sa_flags = libc::SA_RESTART | libc::SA_RESETHAND;
        libc::sigemptyset(&mut action.sa_mask);
        libc::sigaction(libc::SIGTERM, &action, std::ptr::null_mut())
    };
    if installed == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

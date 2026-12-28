//! Last words before SIGTERM ends the service.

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

/// Runs `last` on a thread of its own when SIGTERM arrives, then lets the signal end the process.
/// The signal ends it too when `last` panics, and a second one does while `last` is stuck.
///
/// A handler rather than a blocked mask: programs started from here get the default back.
pub fn on_sigterm(last: impl FnOnce() + Send + 'static) -> io::Result<()> {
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

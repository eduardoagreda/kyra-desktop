//! What a Unix terminal says: who is in front of it, and how its end shows.

use portable_pty::{ExitStatus, MasterPty};
use std::io;

/// Leader of the terminal's foreground process group.
pub(super) fn foreground_pid(master: &(dyn MasterPty + Send)) -> Option<u32> {
    u32::try_from(master.process_group_leader()?).ok()
}

/// Whether the child's pid may now belong to someone else. Only a finished wait (`Ok`) or ECHILD
/// (someone already reaped it) say so; any other error leaves the child unreaped and still ours.
pub(super) fn was_reaped(wait: &io::Result<ExitStatus>) -> bool {
    match wait {
        Ok(_) => true,
        Err(error) => error.raw_os_error() == Some(libc::ECHILD),
    }
}

/// True for the errors a PTY reader sees when the child side closes (EIO on macOS/Linux).
pub fn is_pty_closed(error: &io::Error) -> bool {
    error.raw_os_error() == Some(libc::EIO)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_wait_leaves_the_child_killable() {
        let interrupted = io::Error::from_raw_os_error(libc::EINTR);
        assert!(!was_reaped(&Err(interrupted)));
        // Only these two mean the pid is free to be reused by someone else.
        let no_child = io::Error::from_raw_os_error(libc::ECHILD);
        assert!(was_reaped(&Err(no_child)));
        assert!(was_reaped(&Ok(ExitStatus::with_exit_code(0))));
    }
}

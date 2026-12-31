//! Signal 0: whether a process is there, without a word to it.

use crate::pid::signalable;
use std::io;
use std::path::{Path, PathBuf};

pub(super) fn exists(pid: u32) -> bool {
    signalable(pid).is_some_and(|pid| {
        // SAFETY: signal 0 only checks existence and permission.
        unsafe {
            libc::kill(pid, 0) == 0
                || io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
        }
    })
}

pub(super) fn programs_in(_: &Path) -> Vec<(u32, PathBuf)> {
    Vec::new()
}

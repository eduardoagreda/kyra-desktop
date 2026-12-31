//! `LockFileEx` on a file, which the system releases with the handle.

use crate::private::windows::open;
use crate::{failed, win};
use std::fs::File;
use std::io;
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use windows_sys::Win32::Foundation::{ERROR_LOCK_VIOLATION, GENERIC_READ, GENERIC_WRITE};
use windows_sys::Win32::Storage::FileSystem::{
    LockFileEx, LOCKFILE_EXCLUSIVE_LOCK, LOCKFILE_FAIL_IMMEDIATELY, OPEN_ALWAYS,
};

/// The locked file, or `None` when the lock is held.
pub(super) fn acquire(path: &Path) -> io::Result<Option<File>> {
    let lock = open(path, GENERIC_READ | GENERIC_WRITE, OPEN_ALWAYS, 0).map_err(failed("open"))?;
    // SAFETY: all zeroes asks for the lock from the first byte.
    let mut from = unsafe { std::mem::zeroed() };
    // SAFETY: a handle `lock` owns; with `FAIL_IMMEDIATELY` the call is over when it returns, and `from` with it.
    let locked = win::check(unsafe {
        LockFileEx(
            lock.as_raw_handle(),
            LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY,
            0,
            1,
            0,
            &mut from,
        )
    });
    match locked {
        Ok(()) => Ok(Some(lock)),
        Err(error) if error.raw_os_error() == Some(ERROR_LOCK_VIOLATION as i32) => Ok(None),
        Err(error) => Err(failed("lock")(error)),
    }
}

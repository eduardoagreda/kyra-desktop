//! The private home directory and the lock that keeps one daemon per home.

use super::IpcError;
use std::fs::{DirBuilder, File, OpenOptions};
use std::io;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};

/// Holding this value holds the lock; it is released when the process exits.
pub struct Instance {
    home: PathBuf,
    _lock: File,
}

impl Instance {
    /// Creates `home` (mode 0700) if missing and takes an exclusive, non-blocking lock on `sessiond.lock`.
    pub fn acquire(home: &Path) -> Result<Self, IpcError> {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(home)
            .map_err(|e| IpcError::io(format!("create {}", home.display()), e))?;
        let lock_path = home.join("sessiond.lock");
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .mode(0o600)
            .open(&lock_path)
            .map_err(|e| IpcError::io(format!("open {}", lock_path.display()), e))?;
        // SAFETY: flock on a descriptor this process owns for the lifetime of `lock`.
        if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == -1 {
            let error = io::Error::last_os_error();
            return Err(if error.raw_os_error() == Some(libc::EWOULDBLOCK) {
                IpcError::AlreadyRunning(lock_path)
            } else {
                IpcError::io(format!("lock {}", lock_path.display()), error)
            });
        }
        Ok(Self {
            home: home.to_path_buf(),
            _lock: lock,
        })
    }

    pub fn socket_path(&self) -> PathBuf {
        self.home.join("sessiond.sock")
    }
}

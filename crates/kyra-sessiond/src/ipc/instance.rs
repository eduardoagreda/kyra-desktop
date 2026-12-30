//! The private home directory and the lock that keeps one daemon per home.

use super::IpcError;
use kyra_os::lock::Lock;
use kyra_os::private;
use std::path::{Path, PathBuf};

/// Holding this value holds the lock; it is released when the process exits.
pub struct Instance {
    home: PathBuf,
    _lock: Lock,
}

impl Instance {
    /// Creates `home` (mode 0700) if missing and takes an exclusive, non-blocking lock on `sessiond.lock`.
    pub fn acquire(home: &Path) -> Result<Self, IpcError> {
        private::create_folder(home)
            .map_err(|e| IpcError::io(format!("create {}", home.display()), e))?;
        let lock_path = home.join("sessiond.lock");
        let lock = Lock::acquire(&lock_path).map_err(|error| {
            let (step, cause) = kyra_os::step_of(error);
            let step = step.unwrap_or("lock");
            IpcError::io(format!("{step} {}", lock_path.display()), cause)
        })?;
        let Some(lock) = lock else {
            return Err(IpcError::AlreadyRunning(lock_path));
        };
        Ok(Self {
            home: home.to_path_buf(),
            _lock: lock,
        })
    }

    pub fn socket_path(&self) -> PathBuf {
        self.home.join("sessiond.sock")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refusal(home: &Path) -> String {
        Instance::acquire(home).err().expect("refused").to_string()
    }

    #[test]
    fn a_refusal_says_what_failed() {
        let home = tempfile::tempdir().expect("tempdir");
        let lock = home.path().join("sessiond.lock");

        let held = Instance::acquire(home.path()).expect("first");
        let running = format!("already running (lock held: {})", lock.display());
        assert_eq!(refusal(home.path()), running);
        drop(held);

        std::fs::remove_file(&lock).expect("remove");
        std::fs::create_dir(&lock).expect("in the way");
        let open = format!("open {}: ", lock.display());
        assert!(refusal(home.path()).starts_with(&open));

        std::fs::write(home.path().join("file"), "").expect("file");
        let under = home.path().join("file/inner");
        let create = format!("create {}: ", under.display());
        assert!(refusal(&under).starts_with(&create));
    }
}

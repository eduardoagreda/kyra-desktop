//! Writing a private file all at once: a new temporary file next to it,
//! then a rename. A reader sees the old bytes or the new ones, never half.

use std::io::{self, Write};
use std::path::Path;

/// Writes `bytes` to `path` through a temporary file that is created new
/// (never following an existing file or symlink), readable by its owner
/// only, and removed if anything fails.
pub(crate) fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    #[cfg(test)]
    if test_hook::write_fails(path) {
        return Err(io::Error::other("the file could not be written"));
    }
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::other("a file path needs a file name"))?
        .to_string_lossy()
        .into_owned();
    let mut attempts = 0;
    let (tmp, mut file) = loop {
        let tmp = path.with_file_name(format!("{name}.tmp-{}", suffix()));
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(&tmp) {
            Ok(file) => break (tmp, file),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && attempts < 8 => attempts += 1,
            Err(e) => return Err(e),
        }
    };
    let result = file
        .write_all(bytes)
        .and_then(|_| file.sync_all())
        .and_then(|_| {
            drop(file);
            std::fs::rename(&tmp, path)
        });
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
        return result;
    }
    // The new bytes are in place once the rename succeeded: a directory
    // that cannot be flushed only makes the rename less durable after a
    // crash, so the write still counts as saved.
    let _ = sync_parent(path);
    Ok(())
}

/// Makes the rename itself durable: the directory entry is flushed too.
#[cfg(unix)]
fn sync_parent(path: &Path) -> io::Result<()> {
    #[cfg(test)]
    if test_hook::dir_sync_fails() {
        return Err(io::Error::other("the directory could not be flushed"));
    }
    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    std::fs::File::open(parent)?.sync_all()
}

#[cfg(not(unix))]
fn sync_parent(_path: &Path) -> io::Result<()> {
    Ok(())
}

/// A random name part for the temporary file.
fn suffix() -> String {
    #[cfg(test)]
    if let Some(forced) = test_hook::next() {
        return forced;
    }
    let mut bytes = [0u8; 8];
    rand::fill(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Lets a test choose the temporary names, so it can plant a file at the
/// exact name a write will try first.
#[cfg(test)]
pub(crate) mod test_hook {
    use std::cell::RefCell;
    use std::collections::{HashMap, VecDeque};
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;

    /// Shared by every thread: a proxy saves on a thread of its own. Tests
    /// do not meet here, each writing under its own directory.
    static FAILING: Mutex<Option<HashMap<PathBuf, u32>>> = Mutex::new(None);

    /// The next `times` writes of `path` fail.
    pub(crate) fn fail_writes(path: &Path, times: u32) {
        let mut failing = FAILING.lock().unwrap_or_else(|e| e.into_inner());
        failing
            .get_or_insert_default()
            .insert(path.to_path_buf(), times);
    }

    /// How many of the failures armed for `path` have not happened.
    pub(crate) fn failures_left(path: &Path) -> u32 {
        let failing = FAILING.lock().unwrap_or_else(|e| e.into_inner());
        let left = failing.as_ref().and_then(|f| f.get(path));
        left.copied().unwrap_or(0)
    }

    pub(super) fn write_fails(path: &Path) -> bool {
        let mut failing = FAILING.lock().unwrap_or_else(|e| e.into_inner());
        match failing.as_mut().and_then(|f| f.get_mut(path)) {
            Some(left) if *left > 0 => {
                *left -= 1;
                true
            }
            _ => false,
        }
    }

    thread_local! {
        static FORCED: RefCell<VecDeque<String>> = const { RefCell::new(VecDeque::new()) };
        static DIR_SYNC_FAILS: RefCell<bool> = const { RefCell::new(false) };
    }

    /// The next writes on this thread fail to flush their directory.
    pub(crate) fn fail_dir_sync() {
        DIR_SYNC_FAILS.with(|f| *f.borrow_mut() = true);
    }

    pub(super) fn dir_sync_fails() -> bool {
        DIR_SYNC_FAILS.with(|f| *f.borrow())
    }

    /// The next writes on this thread use these suffixes, in order.
    pub(crate) fn force(suffixes: &[&str]) {
        FORCED.with(|f| {
            f.borrow_mut()
                .extend(suffixes.iter().map(|s| s.to_string()))
        });
    }

    pub(super) fn next() -> Option<String> {
        FORCED.with(|f| f.borrow_mut().pop_front())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn leftovers(dir: &Path) -> Vec<String> {
        std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.contains(".tmp-"))
            .collect()
    }

    #[test]
    fn it_replaces_the_file_and_leaves_no_temporary_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.json");
        write_private(&path, b"one").unwrap();
        write_private(&path, b"two").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"two");
        assert!(leftovers(dir.path()).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn the_file_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.json");
        write_private(&path, b"x").unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn a_directory_that_cannot_be_flushed_after_the_rename_still_counts_as_saved() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.json");
        test_hook::fail_dir_sync();
        write_private(&path, b"new").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        assert!(leftovers(dir.path()).is_empty());
    }

    #[test]
    fn a_failed_rename_removes_the_temporary_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.json");
        // A directory cannot be replaced by a file, so the rename fails.
        std::fs::create_dir(&path).unwrap();
        assert!(write_private(&path, b"x").is_err());
        assert!(leftovers(dir.path()).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn it_never_follows_a_symlink_planted_at_the_temporary_name() {
        let dir = tempfile::tempdir().unwrap();
        let victim = dir.path().join("victim");
        std::fs::write(&victim, b"keep").unwrap();
        let path = dir.path().join("a.json");
        // The first name the write tries is taken by a symlink to the victim.
        let planted = dir.path().join("a.json.tmp-planted");
        std::os::unix::fs::symlink(&victim, &planted).unwrap();
        test_hook::force(&["planted", "fresh"]);
        write_private(&path, b"new").unwrap();
        assert_eq!(std::fs::read(&victim).unwrap(), b"keep");
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        // The symlink is still a symlink: it was neither written nor replaced.
        assert!(std::fs::symlink_metadata(&planted)
            .unwrap()
            .file_type()
            .is_symlink());
        assert!(!dir.path().join("a.json.tmp-fresh").exists());
    }
}

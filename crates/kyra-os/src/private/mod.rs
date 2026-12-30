//! Folders and files only their owner reads, and a file replaced whole or not at all.

use crate::failed;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;

mod unix;

/// Creates `path` and its missing parents for the owner alone. A folder that is there already is left as it is.
pub fn create_folder(path: &Path) -> io::Result<()> {
    unix::create_folder(path)
}

/// A new file for the owner alone, to write. Fails if there is anything at `path`, a link included.
pub fn create_new(path: &Path) -> io::Result<File> {
    unix::create_new(path)
}

/// `path`, emptied or new, to write, for the owner alone even if it was looser.
pub fn create_over(path: &Path) -> io::Result<File> {
    unix::create_over(path)
}

/// `path` to append to; created for the owner alone if it is missing.
pub fn open_append(path: &Path) -> io::Result<File> {
    unix::open_append(path)
}

/// Makes `path` readable and writable by its owner alone.
pub fn tighten(path: &Path) -> io::Result<()> {
    unix::tighten(path)
}

/// Flushes the folder, so that a file just created or renamed in it survives a crash.
pub fn sync_folder(path: &Path) -> io::Result<()> {
    unix::sync_folder(path)
}

/// Writes `bytes` as `dir/name` through a temp file, `<name>.tmp`, that is fsynced and renamed over the old one, so
/// a crash leaves one whole file. `dir` must exist. The error names its step, "write", "rename" or "sync": see
/// [`crate::step_of`].
pub fn replace(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    let tmp = dir.join(format!("{name}.tmp"));
    create_over(&tmp)
        .and_then(|mut file| {
            file.write_all(bytes)?;
            file.sync_all()
        })
        .map_err(failed("write"))?;
    fs::rename(&tmp, dir.join(name)).map_err(failed("rename"))?;
    sync_folder(dir).map_err(failed("sync"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::{self, Write};
    use std::os::unix::fs::{symlink, PermissionsExt};
    use std::path::Path;

    fn mode_of(path: &Path) -> u32 {
        fs::metadata(path).expect("metadata").permissions().mode() & 0o777
    }

    fn loosen(path: &Path, mode: u32) {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("loosen");
    }

    #[test]
    fn a_replaced_file_is_whole_and_its_owners_alone() {
        let dir = tempfile::tempdir().expect("tempdir");
        let tmp = dir.path().join("a.json.tmp");
        fs::write(&tmp, "x".repeat(10_000)).expect("stale tmp");
        loosen(&tmp, 0o644);
        replace(dir.path(), "a.json", b"new").expect("replace");
        let path = dir.path().join("a.json");
        assert_eq!(fs::read(&path).expect("read"), b"new");
        assert_eq!(mode_of(&path), 0o600);
        assert!(!tmp.exists());
    }

    #[test]
    fn a_replacement_says_which_step_failed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let gone = replace(&dir.path().join("gone"), "a", b"x").expect_err("no folder");
        assert_eq!(gone.kind(), io::ErrorKind::NotFound);
        let (step, cause) = crate::step_of(gone);
        assert_eq!(step, Some("write"));
        assert_eq!(cause.raw_os_error(), Some(libc::ENOENT));
        // A folder cannot be replaced by a file.
        fs::create_dir(dir.path().join("taken")).expect("folder");
        let taken = replace(dir.path(), "taken", b"x").expect_err("a folder");
        assert!(taken.to_string().starts_with("rename: "), "{taken}");
    }

    #[test]
    fn a_new_file_never_goes_over_a_link() {
        let dir = tempfile::tempdir().expect("tempdir");
        let victim = dir.path().join("victim");
        fs::write(&victim, b"keep").expect("victim");
        let link = dir.path().join("link");
        symlink(&victim, &link).expect("link");
        let error = create_new(&link).expect_err("taken");
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&victim).expect("read"), b"keep");
        let fresh = dir.path().join("fresh");
        create_new(&fresh).expect("new");
        assert_eq!(mode_of(&fresh), 0o600);
    }

    #[test]
    fn a_file_written_over_or_appended_to_is_its_owners_alone() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("log");
        open_append(&path)
            .and_then(|mut file| file.write_all(b"one"))
            .expect("append");
        open_append(&path)
            .and_then(|mut file| file.write_all(b"two"))
            .expect("append");
        assert_eq!(fs::read(&path).expect("read"), b"onetwo");
        assert_eq!(mode_of(&path), 0o600);
        loosen(&path, 0o644);
        create_over(&path)
            .and_then(|mut file| file.write_all(b"3"))
            .expect("over");
        assert_eq!(fs::read(&path).expect("read"), b"3");
        assert_eq!(mode_of(&path), 0o600);
        loosen(&path, 0o644);
        tighten(&path).expect("tighten");
        assert_eq!(mode_of(&path), 0o600);
    }

    #[test]
    fn a_new_folder_is_its_owners_alone() {
        let dir = tempfile::tempdir().expect("tempdir");
        let inner = dir.path().join("a/b");
        create_folder(&inner).expect("create");
        assert_eq!(mode_of(&inner), 0o700);
        assert_eq!(mode_of(&dir.path().join("a")), 0o700);
        sync_folder(&inner).expect("sync");
    }

    #[test]
    fn a_folder_that_exists_keeps_its_permissions() {
        let dir = tempfile::tempdir().expect("tempdir");
        let folder = dir.path().join("open");
        fs::create_dir(&folder).expect("folder");
        loosen(&folder, 0o755);
        create_folder(&folder).expect("create");
        assert_eq!(mode_of(&folder), 0o755);
    }
}

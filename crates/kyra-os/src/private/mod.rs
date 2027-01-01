//! Folders and files only their owner reads, and a file replaced whole or not at all.

use crate::failed;
use std::fs::File;
use std::io::{self, Write};
use std::path::Path;

#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix as system;
#[cfg(windows)]
pub(crate) mod windows;
#[cfg(windows)]
use windows as system;

/// Creates `path` and its missing parents for the owner alone. A folder that is there already is left as it is.
pub fn create_folder(path: &Path) -> io::Result<()> {
    system::create_folder(path)
}

/// A new file for the owner alone, to write. Fails if there is anything at `path`, a link included.
pub fn create_new(path: &Path) -> io::Result<File> {
    system::create_new(path)
}

/// `path`, emptied or new, to write, for the owner alone even if it was looser.
pub fn create_over(path: &Path) -> io::Result<File> {
    system::create_over(path)
}

/// `path` to append to; created for the owner alone if it is missing.
pub fn open_append(path: &Path) -> io::Result<File> {
    system::open_append(path)
}

/// Makes `path` readable and writable by its owner alone.
pub fn tighten(path: &Path) -> io::Result<()> {
    system::tighten(path)
}

/// Flushes the folder, so that a file just created or renamed in it survives a crash. Windows has no such step, and
/// there this does nothing.
pub fn sync_folder(path: &Path) -> io::Result<()> {
    system::sync_folder(path)
}

/// Writes `bytes` as `dir/name` through a temp file, `<name>.tmp`, that is fsynced and renamed over the old one, so
/// a crash leaves one whole file. `dir` must exist. The error names its step, "write", "rename" or "sync": see
/// [`crate::step_of`].
pub fn replace(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    write_and_rename(dir, &dir.join(format!("{name}.tmp")), name, bytes)
}

/// [`replace`] for a file that several processes may write at once: each through a temp file of its own,
/// `<name>.<pid>.tmp`, so that none publishes what another has half written. What a process that is gone left under way
/// is removed.
pub fn replace_shared(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    remove_left(dir, name);
    let tmp = dir.join(format!("{name}.{}.tmp", std::process::id()));
    write_and_rename(dir, &tmp, name, bytes).inspect_err(|_| {
        // Not there when it could not be made.
        let _ = std::fs::remove_file(&tmp);
    })
}

/// The temp files of `name` whose process is gone. One that cannot be listed or removed only takes room.
fn remove_left(dir: &Path, name: &str) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let file = entry.file_name();
        let pid = file
            .to_str()
            .and_then(|file| file.strip_prefix(name)?.strip_prefix('.'))
            .and_then(|rest| rest.strip_suffix(".tmp")?.parse().ok());
        if pid.is_some_and(|pid| !crate::ending::is_running(pid)) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

fn write_and_rename(dir: &Path, tmp: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    create_over(tmp)
        .and_then(|mut file| {
            file.write_all(bytes)?;
            file.sync_all()
        })
        .map_err(failed("write"))?;
    system::rename(tmp, &dir.join(name)).map_err(failed("rename"))?;
    sync_folder(dir).map_err(failed("sync"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    use crate::win::tests::{access_list_of, assert_of_this_account_alone};
    use std::fs;
    use std::io::{self, Write};
    #[cfg(unix)]
    use std::os::unix::fs::{symlink, PermissionsExt};
    use std::path::Path;
    #[cfg(windows)]
    use std::time::{Duration, Instant};

    #[cfg(unix)]
    fn mode_of(path: &Path) -> u32 {
        fs::metadata(path).expect("metadata").permissions().mode() & 0o777
    }

    #[cfg(unix)]
    fn loosen(path: &Path, mode: u32) {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("loosen");
    }

    #[cfg(unix)]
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

    #[cfg(unix)]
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
    fn a_shared_file_goes_through_a_temp_file_of_its_process() {
        let dir = tempfile::tempdir().expect("tempdir");
        let own = dir.path().join(format!("a.{}.tmp", std::process::id()));
        fs::create_dir(&own).expect("folder");
        let taken = replace_shared(dir.path(), "a", b"x").expect_err("taken");
        assert!(taken.to_string().starts_with("write: "), "{taken}");
        fs::remove_dir(own).expect("free");
        replace_shared(dir.path(), "a", b"new").expect("replace");
        assert_eq!(fs::read(dir.path().join("a")).expect("read"), b"new");
        assert_eq!(fs::read_dir(dir.path()).expect("list").count(), 1);
    }

    #[test]
    fn what_a_process_that_is_gone_left_under_way_is_removed() {
        let dir = tempfile::tempdir().expect("tempdir");
        // No process has this number; the one that runs this test keeps its own.
        let gone = dir.path().join(format!("a.{}.tmp", u32::MAX));
        let running = dir.path().join("a.tmp");
        let another = dir.path().join(format!("b.{}.tmp", u32::MAX));
        for path in [&gone, &running, &another] {
            fs::write(path, "half").expect("left");
        }
        replace_shared(dir.path(), "a", b"new").expect("replace");
        assert!(!gone.exists());
        assert!(running.exists() && another.exists());
    }

    #[cfg(unix)]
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

    #[cfg(unix)]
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

    #[cfg(unix)]
    #[test]
    fn a_new_folder_is_its_owners_alone() {
        let dir = tempfile::tempdir().expect("tempdir");
        let inner = dir.path().join("a/b");
        create_folder(&inner).expect("create");
        assert_eq!(mode_of(&inner), 0o700);
        assert_eq!(mode_of(&dir.path().join("a")), 0o700);
        sync_folder(&inner).expect("sync");
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_that_exists_keeps_its_permissions() {
        let dir = tempfile::tempdir().expect("tempdir");
        let folder = dir.path().join("open");
        fs::create_dir(&folder).expect("folder");
        loosen(&folder, 0o755);
        create_folder(&folder).expect("create");
        assert_eq!(mode_of(&folder), 0o755);
    }

    /// A file with what its folder gives, which lets more than this account in.
    #[cfg(windows)]
    fn loose(path: &Path) {
        fs::write(path, "x".repeat(10_000)).expect("loose file");
        assert!(!access_list_of(path).starts_with("D:P"));
    }

    #[cfg(windows)]
    #[test]
    fn a_replaced_file_is_whole_and_of_this_account_alone() {
        let dir = tempfile::tempdir().expect("tempdir");
        let tmp = dir.path().join("a.json.tmp");
        loose(&tmp);
        replace(dir.path(), "a.json", b"new").expect("replace");
        let path = dir.path().join("a.json");
        assert_eq!(fs::read(&path).expect("read"), b"new");
        assert_of_this_account_alone(&access_list_of(&path));
        assert!(!tmp.exists());
    }

    #[cfg(windows)]
    #[test]
    fn a_replacement_names_the_step_that_failed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let gone = replace(&dir.path().join("gone"), "a", b"x").expect_err("no folder");
        assert_eq!(gone.kind(), io::ErrorKind::NotFound);
        assert_eq!(crate::step_of(gone).0, Some("write"));
        // A folder cannot be replaced by a file.
        fs::create_dir(dir.path().join("taken")).expect("folder");
        let taken = replace(dir.path(), "taken", b"x").expect_err("a folder");
        assert!(taken.to_string().starts_with("rename: "), "{taken}");
    }

    #[cfg(windows)]
    #[test]
    fn a_replacement_over_a_folder_is_told_without_a_wait() {
        let dir = tempfile::tempdir().expect("tempdir");
        fs::create_dir(dir.path().join("taken")).expect("folder");
        let start = Instant::now();
        replace(dir.path(), "taken", b"x").expect_err("a folder");
        // Half of the time a rename is tried again for.
        assert!(start.elapsed() < Duration::from_millis(500));
    }

    #[cfg(windows)]
    #[test]
    fn a_new_file_never_goes_over_what_is_there() {
        let dir = tempfile::tempdir().expect("tempdir");
        let fresh = dir.path().join("fresh");
        create_new(&fresh).expect("new");
        assert_of_this_account_alone(&access_list_of(&fresh));
        let error = create_new(&fresh).expect_err("taken");
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        // A link to nothing, whose target must not appear.
        let target = dir.path().join("target");
        let link = dir.path().join("link");
        std::os::windows::fs::symlink_file(&target, &link).expect("link");
        let error = create_new(&link).expect_err("a link");
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert!(!target.exists());
    }

    #[cfg(windows)]
    #[test]
    fn a_file_written_over_or_appended_to_is_of_this_account_alone() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("log");
        for word in [b"one", b"two"] {
            open_append(&path)
                .and_then(|mut file| file.write_all(word))
                .expect("append");
        }
        assert_eq!(fs::read(&path).expect("read"), b"onetwo");
        assert_of_this_account_alone(&access_list_of(&path));
        let over = dir.path().join("over");
        loose(&over);
        create_over(&over)
            .and_then(|mut file| file.write_all(b"3"))
            .expect("over");
        assert_eq!(fs::read(&over).expect("read"), b"3");
        assert_of_this_account_alone(&access_list_of(&over));
        let tightened = dir.path().join("tightened");
        loose(&tightened);
        tighten(&tightened).expect("tighten");
        assert_of_this_account_alone(&access_list_of(&tightened));
    }

    #[cfg(windows)]
    #[test]
    fn a_new_folder_and_what_is_made_in_it_are_of_this_account_alone() {
        let dir = tempfile::tempdir().expect("tempdir");
        let inner = dir.path().join("a/b");
        create_folder(&inner).expect("create");
        assert_of_this_account_alone(&access_list_of(&inner));
        assert_of_this_account_alone(&access_list_of(&dir.path().join("a")));
        // Made without this crate, it takes what the folder gives: the same one entry.
        let file = inner.join("file");
        fs::write(&file, b"x").expect("file");
        let list = access_list_of(&file);
        assert_eq!(list.matches('(').count(), 1, "{list}");
        sync_folder(&inner).expect("sync");
    }

    #[cfg(windows)]
    #[test]
    fn a_folder_that_exists_keeps_its_access_list() {
        let dir = tempfile::tempdir().expect("tempdir");
        let folder = dir.path().join("open");
        fs::create_dir(&folder).expect("folder");
        let before = access_list_of(&folder);
        create_folder(&folder).expect("create");
        assert_eq!(access_list_of(&folder), before);
    }

    /// Holds `path` as a program that lets nobody rename over it does.
    #[cfg(windows)]
    fn held(path: &Path) -> fs::File {
        use std::os::windows::fs::OpenOptionsExt;
        // 1 is `FILE_SHARE_READ`: others may read, but neither write nor delete.
        fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(path)
            .expect("hold")
    }

    #[cfg(windows)]
    #[test]
    fn a_rename_refused_for_a_moment_is_tried_again() {
        let dir = tempfile::tempdir().expect("tempdir");
        replace(dir.path(), "a", b"old").expect("first");
        let other = held(&dir.path().join("a"));
        let release = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            drop(other);
        });
        replace(dir.path(), "a", b"new").expect("once let go");
        assert_eq!(fs::read(dir.path().join("a")).expect("read"), b"new");
        release.join().expect("release");
    }

    #[cfg(windows)]
    #[test]
    fn a_rename_refused_for_longer_is_told() {
        let dir = tempfile::tempdir().expect("tempdir");
        replace(dir.path(), "a", b"old").expect("first");
        let _other = held(&dir.path().join("a"));
        let start = Instant::now();
        let error = replace(dir.path(), "a", b"new").expect_err("held");
        assert!(error.to_string().starts_with("rename: "), "{error}");
        assert!(start.elapsed() >= Duration::from_secs(1));
        assert_eq!(fs::read(dir.path().join("a")).expect("read"), b"old");
    }
}

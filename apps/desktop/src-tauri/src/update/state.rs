//! The copy of Kyra's state made before an update, so that going back to the earlier version finds it as it was.

use super::{update_dir_in, UpdateError, PENDING, UPDATE};
use crate::{lost, worktree_memory};
use std::fs::{self, DirBuilder, File};
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// The folder a state file is in: the app's config folder, or Kyra's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dir {
    Config,
    Home,
}

impl Dir {
    /// Where its files are kept, inside the copy.
    fn kept(self) -> &'static str {
        match self {
            Self::Config => "config",
            Self::Home => "home",
        }
    }
}

/// What a version of Kyra may rewrite in a way the earlier one does not read.
pub const STATE_FILES: &[(Dir, &str)] = &[
    (Dir::Config, "preferences.json"),
    (Dir::Config, worktree_memory::FILE),
    (Dir::Config, lost::FILE),
    (Dir::Home, "sessions.json"),
    (Dir::Home, "reviewed.json"),
];

/// The copy, inside the folder of the update.
pub(super) const STATE: &str = "state";
/// The copy while it is made: `state` is whole or is not there.
const MAKING: &str = "state.part";
/// The extension of `state` while the copy that replaces it takes its place.
const OLD: &str = "old";
/// The extension of a copy that is being removed.
const GONE: &str = "gone";
/// A file being put back, beside the one it replaces.
const STAGED: &str = ".update-tmp";

fn failed(what: &str, path: &Path, error: io::Error) -> UpdateError {
    UpdateError::State(format!("{what} {}: {error}", path.display()))
}

fn private_folder(path: &Path) -> Result<(), UpdateError> {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .map_err(|error| failed("cannot make", path, error))
}

/// Copies the state files, with their modes, from `config` and from Kyra's folder `home` into the folder of
/// the update. A file that is not there is skipped. A failure leaves no copy half made. While an update is
/// pending the copy is the one of before it, and is not replaced.
pub fn keep_state(config: &Path, home: &Path) -> Result<(), UpdateError> {
    let update = update_dir_in(home)?;
    let pending = update.join(PENDING);
    if pending
        .try_exists()
        .map_err(|error| failed("cannot look for", &pending, error))?
    {
        return Err(UpdateError::State(
            "an earlier update is still pending".into(),
        ));
    }
    let state = update.join(STATE);
    bring_back(&state)?;
    // A copy that was replaced and is still there would be taken for this keeping's, were it cut.
    drop_copy(&state.with_extension(OLD))?;
    let making = update.join(MAKING);
    // What an earlier attempt left would be published with this copy.
    match fs::remove_dir_all(&making) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => {
            return Err(failed("cannot remove", &making, error))
        }
        _ => {}
    }
    let kept = copy_state(config, home, &making, durable).and_then(|()| replace(&state, &making));
    if kept.is_err() {
        discard_copy(&state, &making);
    }
    kept
}

/// Removes the copy a keeping that failed was making. Not while the copy of before is still moved aside: the
/// new one beside it is what says that it has to go back.
fn discard_copy(state: &Path, making: &Path) {
    if matches!(interrupted(state), Ok(false)) {
        let _ = fs::remove_dir_all(making);
    }
}

/// Puts the copy just made where `state` is. The one of before is moved aside first, so that `state` is never
/// a copy partly removed, and goes back when the new one cannot take its place.
fn replace(state: &Path, made: &Path) -> Result<(), UpdateError> {
    let old = state.with_extension(OLD);
    match fs::rename(state, &old) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => {
            return Err(failed("cannot move away", state, error))
        }
        _ => {}
    }
    if let Err(error) = fs::rename(made, state) {
        // When this fails too, `bring_back` does it at the next use of the copy.
        let _ = fs::rename(&old, state);
        return Err(failed("cannot keep", state, error));
    }
    if let Some(folder) = state.parent() {
        // The copy is in its place whether this succeeds or not.
        let _ = durable(folder);
    }
    // The new copy is in its place: the one of before only takes room.
    if let Err(error) = drop_copy(&old) {
        eprintln!("kyra: {error}");
    }
    Ok(())
}

fn there(path: &Path) -> Result<bool, UpdateError> {
    path.try_exists()
        .map_err(|error| failed("cannot look for", path, error))
}

/// Whether a `replace` was ended between its two renames: the copy of before is moved aside and the new one is
/// still where it was made. Without the new one, what is moved aside is a copy that was replaced and not removed.
fn interrupted(state: &Path) -> Result<bool, UpdateError> {
    Ok(!there(state)?
        && there(&state.with_extension(OLD))?
        && there(&state.with_file_name(MAKING))?)
}

/// The copy of before that an interrupted `replace` left moved aside goes back.
fn bring_back(state: &Path) -> Result<(), UpdateError> {
    if !interrupted(state)? {
        return Ok(());
    }
    let old = state.with_extension(OLD);
    fs::rename(&old, state).map_err(|error| failed("cannot bring back", &old, error))
}

/// Removes what is at `old`, a copy that was replaced, and what earlier removals left. It is renamed first, so
/// that a removal that fails half way leaves nothing under its name; an error when it cannot even be renamed.
fn drop_copy(old: &Path) -> Result<(), UpdateError> {
    let gone = old.with_extension(GONE);
    let remove = |path: &Path| {
        if let Err(error) = fs::remove_dir_all(path) {
            eprintln!("kyra: {}", failed("cannot remove", path, error));
        }
    };
    let prefix = gone.file_name().unwrap_or_default().as_encoded_bytes();
    let left: Vec<PathBuf> = old
        .parent()
        .and_then(|folder| fs::read_dir(folder).ok())
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_name().as_encoded_bytes().starts_with(prefix))
        .map(|entry| entry.path())
        .collect();
    left.iter().for_each(|path| remove(path));
    if !there(old)? {
        return Ok(());
    }
    // A name of its own: an earlier removal that failed still holds `gone`.
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    let aside = gone.with_extension(format!("{GONE}-{nanos}"));
    fs::rename(old, &aside).map_err(|error| failed("cannot move away", old, error))?;
    remove(&aside);
    Ok(())
}

/// Whether `error` is that of a volume that does not support syncing a folder, in any of the words volumes
/// say it with. An error of the disk itself is not one.
pub(super) fn refuses_folder_sync(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::Unsupported
        || matches!(
            error.raw_os_error(),
            Some(libc::EINVAL | libc::ENOTTY | libc::ENOTSUP)
        )
}

/// Waits until what is at `path`, a file or the list of a folder, is on the disk.
fn durable(path: &Path) -> io::Result<()> {
    File::open(path)?.sync_all()
}

fn copy_state(
    config: &Path,
    home: &Path,
    into: &Path,
    sync: impl Fn(&Path) -> io::Result<()>,
) -> Result<(), UpdateError> {
    for dir in [Dir::Config, Dir::Home] {
        private_folder(&into.join(dir.kept()))?;
    }
    for (dir, name) in STATE_FILES {
        let from = match dir {
            Dir::Config => config,
            Dir::Home => home,
        }
        .join(name);
        let to = into.join(dir.kept()).join(name);
        match fs::copy(&from, &to) {
            Ok(_) => sync(&to).map_err(|error| failed("cannot keep", &to, error))?,
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                return Err(failed("cannot copy", &from, error))
            }
            Err(_) => {}
        }
    }
    // Before the copy is published: after a power cut it is whole, or `state` is not it. A volume that refuses
    // to sync a folder does not refuse the copy, which was made. Any other failure to sync one does.
    for folder in [
        into.join(Dir::Config.kept()),
        into.join(Dir::Home.kept()),
        into.to_owned(),
    ] {
        match sync(&folder) {
            Err(error) if !refuses_folder_sync(&error) => {
                return Err(failed("cannot keep", &folder, error))
            }
            _ => {}
        }
    }
    Ok(())
}

/// One state file of the copy, ready to take its place.
struct Back {
    target: PathBuf,
    /// Its copy beside `target`; `None` when there was no such file.
    staged: Option<PathBuf>,
}

/// Puts the state files back as `keep_state` found them: their bytes and modes, and none that was not there.
/// Every file is first copied beside its place, so a copy that cannot be read changes nothing. A failure after
/// that leaves some files put back and others not; the copy of the update is kept, so this can be run again.
pub fn put_state_back(config: &Path, home: &Path) -> Result<(), UpdateError> {
    let state = home.join(UPDATE).join(STATE);
    bring_back(&state)?;
    // Without a whole copy, every file would look like one that was not there.
    if ![Dir::Config, Dir::Home]
        .iter()
        .all(|dir| state.join(dir.kept()).is_dir())
    {
        return Err(UpdateError::State(format!(
            "no copy of the state was kept in {}",
            state.display()
        )));
    }
    let mut back = Vec::new();
    let put = stage(config, home, &state, &mut back).and_then(|()| back.iter().try_for_each(place));
    if put.is_err() {
        for staged in back.iter().filter_map(|file| file.staged.as_ref()) {
            let _ = fs::remove_file(staged);
        }
    }
    put
}

fn stage(
    config: &Path,
    home: &Path,
    state: &Path,
    back: &mut Vec<Back>,
) -> Result<(), UpdateError> {
    for (dir, name) in STATE_FILES {
        let folder = match dir {
            Dir::Config => config,
            Dir::Home => home,
        };
        let kept = state.join(dir.kept()).join(name);
        let target = folder.join(name);
        let was_there = kept
            .try_exists()
            .map_err(|error| failed("cannot look for", &kept, error))?;
        let staged = was_there.then(|| folder.join(format!("{name}{STAGED}")));
        back.push(Back {
            target,
            staged: staged.clone(),
        });
        if let Some(staged) = staged {
            private_folder(folder)?;
            let _ = fs::remove_file(&staged);
            fs::copy(&kept, &staged).map_err(|error| failed("cannot copy back", &kept, error))?;
        }
    }
    Ok(())
}

fn place(file: &Back) -> Result<(), UpdateError> {
    let placed = match &file.staged {
        Some(staged) => fs::rename(staged, &file.target),
        None => match fs::remove_file(&file.target) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            removed => removed,
        },
    };
    placed.map_err(|error| failed("cannot put back", &file.target, error))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A later copy of a replaced file is kept as `<name>.<n>`, beside the first copies of the others.
    #[test]
    fn no_state_file_has_a_name_that_a_later_copy_of_another_takes() {
        for (_, name) in STATE_FILES {
            let last = name.rsplit('.').next().expect("an extension");
            assert!(!last.bytes().all(|byte| byte.is_ascii_digit()), "{name}");
        }
    }

    #[test]
    fn a_copy_that_cannot_take_its_place_leaves_the_earlier_one_there() {
        let scratch = tempfile::tempdir().expect("scratch");
        let state = scratch.path().join(STATE);
        fs::create_dir(&state).expect("a copy");
        fs::write(state.join("kept"), "as before").expect("its file");

        replace(&state, &scratch.path().join(MAKING)).expect_err("there is no new copy");

        assert_eq!(fs::read(state.join("kept")).expect("there"), b"as before");
    }

    #[test]
    fn a_keeping_that_fails_with_the_earlier_copy_still_aside_leaves_what_brings_it_back() {
        let scratch = tempfile::tempdir().expect("scratch");
        let state = scratch.path().join(STATE);
        let making = scratch.path().join(MAKING);
        // As when neither the new copy nor the one of before could be renamed to `state`.
        for folder in [&state.with_extension(OLD), &making] {
            fs::create_dir(folder).expect("a copy");
        }

        discard_copy(&state, &making);

        assert!(making.is_dir());
        bring_back(&state).expect("brought back");
        assert!(state.is_dir());
        discard_copy(&state, &making);
        assert!(!making.exists());
    }

    /// A config folder with one state file, and where a copy of it goes.
    fn one_state_file() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let scratch = tempfile::tempdir().expect("scratch");
        let config = scratch.path().join("config");
        fs::create_dir(&config).expect("config");
        fs::write(config.join("preferences.json"), "{}").expect("a state file");
        let into = scratch.path().join(MAKING);
        (scratch, config, into)
    }

    #[test]
    fn a_volume_that_refuses_to_sync_a_folder_does_not_refuse_the_copy() {
        let (scratch, config, into) = one_state_file();

        let kept = copy_state(&config, scratch.path(), &into, |path| {
            if path.is_dir() {
                return Err(io::ErrorKind::Unsupported.into());
            }
            Ok(())
        });

        kept.expect("kept");
        assert_eq!(
            fs::read(into.join("config/preferences.json")).expect("there"),
            b"{}"
        );
    }

    #[test]
    fn a_volume_that_refuses_to_sync_a_folder_in_its_other_words_does_not_refuse_the_copy() {
        for refusal in [libc::EINVAL, libc::ENOTTY, libc::ENOTSUP] {
            let (scratch, config, into) = one_state_file();

            let kept = copy_state(&config, scratch.path(), &into, |path| {
                if path.is_dir() {
                    return Err(io::Error::from_raw_os_error(refusal));
                }
                Ok(())
            });

            kept.unwrap_or_else(|error| panic!("{refusal}: {error}"));
        }
    }

    #[test]
    fn a_folder_that_fails_to_sync_is_an_error_of_the_keeping() {
        let (scratch, config, into) = one_state_file();

        let error = copy_state(&config, scratch.path(), &into, |path| {
            if path.is_dir() {
                return Err(io::Error::from_raw_os_error(libc::EIO));
            }
            Ok(())
        })
        .expect_err("its entries may not be on the disk");

        assert!(
            matches!(&error, UpdateError::State(why) if why.starts_with("cannot keep")),
            "{error}"
        );
    }

    #[test]
    fn a_copied_file_that_cannot_be_synced_is_an_error() {
        let (scratch, config, into) = one_state_file();

        let error = copy_state(&config, scratch.path(), &into, |path| {
            if path.is_dir() {
                return Ok(());
            }
            Err(io::ErrorKind::Unsupported.into())
        })
        .expect_err("its data may not be on the disk");

        assert!(
            matches!(&error, UpdateError::State(why) if why.contains("preferences.json")),
            "{error}"
        );
    }
}

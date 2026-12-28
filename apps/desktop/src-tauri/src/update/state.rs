//! The copy of Kyra's state made before an update, so that going back to the earlier version finds it as it was.

use super::{update_dir_in, UpdateError, PENDING, UPDATE};
use crate::{lost, worktree_memory};
use std::fs::{self, DirBuilder, File};
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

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
    let making = update.join(MAKING);
    // What an earlier attempt left would be published with this copy.
    match fs::remove_dir_all(&making) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => {
            return Err(failed("cannot remove", &making, error))
        }
        _ => {}
    }
    let kept = copy_state(config, home, &making).and_then(|()| replace(&state, &making));
    if kept.is_err() {
        let _ = fs::remove_dir_all(&making);
    }
    kept
}

/// Puts the copy just made where `state` is. The one of before is moved aside first, so that `state` is never
/// a copy partly removed, and goes back when the new one cannot take its place.
fn replace(state: &Path, made: &Path) -> Result<(), UpdateError> {
    let old = state.with_extension(OLD);
    drop_copy(&old);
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
    drop_copy(&old);
    Ok(())
}

/// A `replace` that was ended between its two renames left the earlier copy moved aside: it goes back.
fn bring_back(state: &Path) -> Result<(), UpdateError> {
    let old = state.with_extension(OLD);
    let there = |path: &Path| {
        path.try_exists()
            .map_err(|error| failed("cannot look for", path, error))
    };
    if there(state)? || !there(&old)? {
        return Ok(());
    }
    fs::rename(&old, state).map_err(|error| failed("cannot bring back", &old, error))
}

/// Removes a copy moved aside. It is renamed first, so that what `bring_back` finds is always a whole copy.
fn drop_copy(old: &Path) {
    let gone = old.with_extension("gone");
    let _ = fs::remove_dir_all(&gone);
    if fs::rename(old, &gone).is_ok() {
        let _ = fs::remove_dir_all(&gone);
    }
}

/// Waits until what is at `path`, a file or the list of a folder, is on the disk.
fn durable(path: &Path) -> io::Result<()> {
    File::open(path)?.sync_all()
}

fn copy_state(config: &Path, home: &Path, into: &Path) -> Result<(), UpdateError> {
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
            Ok(_) => durable(&to).map_err(|error| failed("cannot keep", &to, error))?,
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                return Err(failed("cannot copy", &from, error))
            }
            Err(_) => {}
        }
    }
    // Before the copy is published: after a power cut it is whole, or `state` is not it.
    for folder in [
        into.join(Dir::Config.kept()),
        into.join(Dir::Home.kept()),
        into.to_owned(),
    ] {
        durable(&folder).map_err(|error| failed("cannot keep", &folder, error))?;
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

    #[test]
    fn a_copy_that_cannot_take_its_place_leaves_the_earlier_one_there() {
        let scratch = tempfile::tempdir().expect("scratch");
        let state = scratch.path().join(STATE);
        fs::create_dir(&state).expect("a copy");
        fs::write(state.join("kept"), "as before").expect("its file");

        replace(&state, &scratch.path().join(MAKING)).expect_err("there is no new copy");

        assert_eq!(fs::read(state.join("kept")).expect("there"), b"as before");
    }
}

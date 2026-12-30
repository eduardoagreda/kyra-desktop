//! A new version that is signed and waits for the restart: beside the installed app, with a record on disk, so
//! that it is put in place by this Kyra or by the next one that opens.

use super::first_open::say;
use super::sign::{seal, verify};
use super::{
    discard, install, installed_identity, is_release_version, sign, unpack, update_dir_in, Install,
    Progress, Step, UpdateError, Watcher, UPDATE,
};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// In the folder of the update, while a version waits.
const READY: &str = "ready.json";
/// The same record while the version is being put in place. Found at the start, that Kyra was ended half way.
const TRYING: &str = "ready.trying.json";

#[derive(Debug, Serialize, Deserialize)]
struct Ready {
    from: String,
    to: String,
    installed: PathBuf,
    new_app: PathBuf,
    package: PathBuf,
    /// [`seal`] of the new app as it was signed here. A record without one is still read, so that what it left is removed.
    #[serde(default)]
    seal: String,
}

/// A downloaded and checked package, to be made ready for the place of the app at `installed`.
pub struct MakeReady<'a> {
    pub package: &'a Path,
    pub installed: &'a Path,
    /// Kyra's own folder.
    pub home: &'a Path,
    /// The folder of Kyra's own signing identity.
    pub signing: &'a Path,
    pub from: &'a str,
    pub to: &'a str,
}

/// Unpacks the package beside the installed app and signs it as that one is signed, saying each step as it
/// starts. The installed app is not touched. It takes the place of a version that was ready before; a failure
/// leaves none ready, and nothing unpacked.
pub fn make_ready(update: &MakeReady<'_>, mut on: impl FnMut(Progress)) -> Result<(), UpdateError> {
    let mut step = |step| {
        on(Progress {
            step,
            done: 0,
            total: 0,
        })
    };
    if !is_release_version(update.to) {
        return Err(UpdateError::Swap(format!("{} is not a version", update.to)));
    }
    let folder = update_dir_in(update.home)?;
    if let Some(before) = take(&folder)? {
        discard(&before.new_app);
    }
    let _ = fs::remove_file(folder.join(TRYING));
    step(Step::Sign);
    let identity = installed_identity(update.installed, update.signing)?;
    let new_app = unpack(update.package, update.installed)?;
    let made = sign(&new_app, &identity, update.signing).and_then(|()| {
        step(Step::Install);
        let seal = seal(&new_app)?;
        record(
            &folder,
            &Ready {
                from: update.from.into(),
                to: update.to.into(),
                installed: update.installed.into(),
                new_app: new_app.clone(),
                package: update.package.into(),
                seal,
            },
        )
    });
    if made.is_err() {
        discard(&new_app);
    }
    made
}

/// Whether the new app is still the one signed here, whole.
fn intact(ready: &Ready) -> bool {
    verify(&ready.new_app).is_ok() && seal(&ready.new_app).is_ok_and(|now| now == ready.seal)
}

/// Whether it was made for the app at `installed`, of version `current`, and is there.
fn fits(ready: &Ready, installed: &Path, current: &str) -> bool {
    ready.from == current && ready.installed == installed && ready.new_app.is_dir()
}

/// Where the version that is ready goes.
pub struct InstallReady<'a> {
    pub installed: &'a Path,
    /// The app's config folder.
    pub config: &'a Path,
    /// Kyra's own folder.
    pub home: &'a Path,
    /// The version of the installed app.
    pub current: &'a str,
    pub old_pid: u32,
    pub watcher: &'a Watcher,
    /// Kyra is opening, with no window to tell a failure in: it is left for [`super::opened`] to tell.
    pub at_opening: bool,
}

/// [`install`]s the version that is ready, if there is one for this app: true, and Kyra must end then. One of
/// another Kyra, or whose signature no longer holds, is removed. It is tried once: a version that fails, or that
/// is undone later, is not put in place again by the next opening.
pub fn install_ready(update: &InstallReady<'_>) -> Result<bool, UpdateError> {
    if !update.home.join(UPDATE).is_dir() {
        return Ok(false);
    }
    let folder = update_dir_in(update.home)?;
    let cut = read(&folder, TRYING);
    let Some(ready) = take(&folder)? else {
        if let Some(cut) = cut.filter(|cut| cut.from == update.current && update.at_opening) {
            say(&folder, cut.to, "not-put-in-place")?;
        }
        return Ok(false);
    };
    let done = put(update, &folder, &ready);
    // Not tried again if it stays: it would only be told once more.
    let _ = fs::remove_file(folder.join(TRYING));
    done
}

fn put(update: &InstallReady<'_>, folder: &Path, ready: &Ready) -> Result<bool, UpdateError> {
    let tell = || {
        if update.at_opening {
            if let Err(error) = say(folder, ready.to.clone(), "not-put-in-place") {
                eprintln!("kyra: {error}");
            }
        }
    };
    if !fits(ready, update.installed, update.current) || !intact(ready) {
        discard(&ready.new_app);
        // Of another version than the one that made it ready, the person changed Kyra: nothing was promised.
        if ready.from == update.current {
            tell();
        }
        return Ok(false);
    }
    install(&Install {
        new_app: &ready.new_app,
        installed: update.installed,
        config: update.config,
        home: update.home,
        from: &ready.from,
        to: &ready.to,
        // The service that runs is of the app that is removed: macOS would come to refuse it the folders Kyra
        // was allowed.
        restart_service: true,
        old_pid: update.old_pid,
        watcher: update.watcher,
    })
    .inspect_err(|_| tell())?;
    // Only disk space: the next download empties the folder too.
    let _ = fs::remove_file(&ready.package);
    Ok(true)
}

fn read(folder: &Path, name: &str) -> Option<Ready> {
    serde_json::from_slice(&fs::read(folder.join(name)).ok()?).ok()
}

/// The record, which is ready no more once it is answered: it stays as the one being tried until the caller is
/// through with it. What an earlier try left half way is removed. A record that cannot be moved would be tried at
/// every opening.
fn take(folder: &Path) -> Result<Option<Ready>, UpdateError> {
    let refused = |error| {
        UpdateError::Swap(format!(
            "cannot take the record of the ready version: {error}"
        ))
    };
    if let Some(cut) = read(folder, TRYING) {
        discard(&cut.new_app);
    }
    match fs::remove_file(folder.join(TRYING)) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(refused(error)),
        _ => {}
    }
    let ready = read(folder, READY);
    match fs::rename(folder.join(READY), folder.join(TRYING)) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(refused(error)),
        _ => Ok(ready),
    }
}

/// Written whole or not at all.
fn record(folder: &Path, ready: &Ready) -> Result<(), UpdateError> {
    let part = folder.join("ready.json.part");
    serde_json::to_vec(ready)
        .map_err(io::Error::from)
        .and_then(|bytes| fs::write(&part, bytes))
        .and_then(|()| fs::rename(&part, folder.join(READY)))
        .map_err(|error| UpdateError::Swap(format!("cannot record the ready version: {error}")))
}

//! The end of installing and the first opening after it: the swap with a watcher behind it, and settling what
//! it left.
//!
//! The watcher (`watch.sh`) holds the lock of the folder of the update for as long as an update is under way.
//! So a second install is refused while one does, and what says an update is pending means something only
//! while that lock is held, or until the next opening looks at it.

use super::state::STATE;
use super::{
    discard, installed_identity, is_release_version, keep_state, put_state_back, sign, swap,
    unpack, update_dir_in, Dir, Progress, Step, UpdateError, PENDING, STATE_FILES, UPDATE,
};
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{SystemTime, UNIX_EPOCH};

const SCRIPT: &str = include_str!("watch.sh");
/// Held by whoever installs, then by the watcher.
const LOCK: &str = "lock";
/// The pending update while the app is not swapped yet. The watcher names it `pending.json` when Kyra ended
/// before doing so.
const NEXT: &str = "pending.next.json";
/// Written by the new version once it drew.
const OPENED: &str = "opened";
/// Written by the watcher for the earlier version to say.
const UNDONE: &str = "undone.json";
/// There while the watcher takes the new version out.
const UNDOING: &str = "undoing";
/// There once the state is put back: from then on the copy may be half removed, and is not put back again.
const RESTORED: &str = "restored";
/// There while a state that could not be put back waits for another try; it says why.
const RESTORE_FAILED: &str = "restore-failed";
/// What the watcher says, and what goes wrong with no one to tell, one run after another.
const LOG: &str = "watch.log";
/// What an update may have left beside its report.
const MARKS: &[&str] = &[
    PENDING,
    NEXT,
    OPENED,
    UNDOING,
    RESTORED,
    RESTORE_FAILED,
    "service.pid",
];

/// An update that is not settled: the earlier app and its state are still kept.
#[derive(Debug, Serialize, Deserialize)]
pub struct Pending {
    pub from: String,
    pub to: String,
    pub installed: PathBuf,
    /// Whether the new version restarts the session service at its first opening.
    pub restart_service: bool,
    /// Where the new app was unpacked. It is gone from there once it was swapped in.
    #[serde(default)]
    pub new_app: Option<PathBuf>,
}

/// What watches the first opening of a new version.
pub struct Watcher {
    /// The program that opens an app, given its path.
    pub open: PathBuf,
    /// How long a new version has to say it opened.
    pub seconds: u32,
}

impl Default for Watcher {
    fn default() -> Self {
        Self {
            open: "/usr/bin/open".into(),
            seconds: 60,
        }
    }
}

/// A new version, unpacked and signed, to be put where the installed one is.
pub struct Install<'a> {
    /// The app `unpack` answered, signed. A signing that failed must never be given here.
    pub new_app: &'a Path,
    pub installed: &'a Path,
    /// The app's config folder.
    pub config: &'a Path,
    /// Kyra's own folder.
    pub home: &'a Path,
    pub from: &'a str,
    pub to: &'a str,
    pub restart_service: bool,
    /// The Kyra that ends before the new one is opened: this process.
    pub old_pid: u32,
    pub watcher: &'a Watcher,
}

/// Keeps Kyra's state, starts the watcher and swaps the app. After it succeeds Kyra must end: the watcher
/// opens the new version then. A failure leaves the installed app and its state, and removes the new app. A
/// copy of the state that could not be put back is moved aside first, and stays.
///
/// The watcher starts before the swap, so that a Kyra killed between its two renames is put back.
pub fn install(update: &Install<'_>) -> Result<(), UpdateError> {
    let installed = put_in_place(update);
    if installed.is_err() {
        discard(update.new_app);
    }
    installed
}

fn put_in_place(update: &Install<'_>) -> Result<(), UpdateError> {
    // The watcher writes them into a file.
    for version in [update.from, update.to] {
        if !is_release_version(version) {
            return Err(UpdateError::Swap(format!("{version} is not a version")));
        }
    }
    let folder = update_dir_in(update.home)?;
    let lock = lock(&folder)?.ok_or(UpdateError::Busy)?;
    let held = lock.try_clone().map_err(|error| cannot_start(&error))?;
    keep_unrestored(&folder)?;
    clear(&folder, MARKS)?;
    clear(&folder, &[UNDONE])?;
    keep_state(update.config, update.home)?;
    let started = prepare(update, &folder).and_then(|()| {
        let run = Run {
            installed: update.installed,
            old_pid: update.old_pid,
            config: update.config,
            new_app: update.new_app,
            to: update.to,
        };
        start(&folder, &run, update.watcher, lock).map_err(|error| cannot_start(&error))
    });
    let watcher = match started {
        Ok(watcher) => watcher,
        Err(error) => {
            abandon(&folder);
            return Err(error);
        }
    };
    if let Err(error) = swap(update.new_app, update.installed, &folder) {
        stop(watcher, &held, || abandon(&folder));
        return Err(error);
    }
    // When this fails the watcher does it.
    let _ = fs::rename(folder.join(NEXT), folder.join(PENDING));
    Ok(())
}

/// A downloaded and checked package, to be installed in the place of the app at `installed`.
pub struct Apply<'a> {
    pub package: &'a Path,
    pub installed: &'a Path,
    /// The app's config folder.
    pub config: &'a Path,
    /// Kyra's own folder.
    pub home: &'a Path,
    /// The folder of Kyra's own signing identity.
    pub signing: &'a Path,
    pub from: &'a str,
    pub to: &'a str,
    pub restart_service: bool,
    pub old_pid: u32,
    pub watcher: &'a Watcher,
}

/// Unpacks the package beside the installed app, signs it as that one is signed and [`install`]s it, saying
/// each step as it starts. A failure leaves the installed app and its state, and nothing unpacked.
pub fn apply(update: &Apply<'_>, mut on: impl FnMut(Progress)) -> Result<(), UpdateError> {
    let mut step = |step| {
        on(Progress {
            step,
            done: 0,
            total: 0,
        })
    };
    step(Step::Sign);
    let identity = installed_identity(update.installed, update.signing)?;
    let new_app = unpack(update.package, update.installed)?;
    if let Err(error) = sign(&new_app, &identity, update.signing) {
        discard(&new_app);
        return Err(error);
    }
    step(Step::Install);
    install(&Install {
        new_app: &new_app,
        installed: update.installed,
        config: update.config,
        home: update.home,
        from: update.from,
        to: update.to,
        restart_service: update.restart_service,
        old_pid: update.old_pid,
        watcher: update.watcher,
    })?;
    // Only disk space: the next download empties the folder too.
    let _ = fs::remove_file(update.package);
    Ok(())
}

/// Ends the watcher of an install that failed, and frees the lock it was given: what it was running when it
/// was killed holds it too, for as long as that lasts. `lock` is another handle of the watcher's, and
/// `clean` runs while it is still held.
fn stop(mut watcher: Child, lock: &File, clean: impl FnOnce()) {
    let _ = watcher.kill();
    let _ = watcher.wait();
    clean();
    let _ = lock.unlock();
}

/// Removes what a failed install made in the folder of the update.
fn abandon(folder: &Path) {
    let _ = clear(folder, MARKS);
    let _ = fs::remove_dir_all(folder.join(STATE));
}

fn clear(folder: &Path, names: &[&str]) -> Result<(), UpdateError> {
    for name in names {
        match fs::remove_file(folder.join(name)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                return Err(UpdateError::Swap(format!(
                    "cannot remove {name} of an earlier update: {error}"
                )))
            }
            _ => {}
        }
    }
    Ok(())
}

/// The lock of the folder of the update; `None` while another holds it.
fn lock(folder: &Path) -> Result<Option<File>, UpdateError> {
    let failed =
        |error: io::Error| UpdateError::Swap(format!("cannot lock the update folder: {error}"));
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(folder.join(LOCK))
        .map_err(failed)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(error)) => Err(failed(error)),
    }
}

/// A path in the folder of the update that nothing has: `prefix`, then the time.
fn unused(folder: &Path, prefix: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    folder.join(format!("{prefix}{nanos}"))
}

/// Moves a copy of the state that could not be put back out of the way of the next one.
fn keep_unrestored(folder: &Path) -> Result<(), UpdateError> {
    if !folder.join(RESTORE_FAILED).exists() {
        return Ok(());
    }
    match fs::rename(folder.join(STATE), unused(folder, "state.unrestored-")) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(UpdateError::State(format!(
            "cannot keep the copy that was not put back: {error}"
        ))),
        _ => Ok(()),
    }
}

/// Copies the state files as they are now into a folder of their own, before a late putting back replaces what
/// was written since. Nothing is copied when the kept copy is not whole: then nothing would be replaced.
fn keep_replaced(config: &Path, home: &Path, folder: &Path) -> Result<(), UpdateError> {
    let kept = folder.join(STATE);
    if !kept.join("config").is_dir() || !kept.join("home").is_dir() {
        return Ok(());
    }
    let into = unused(folder, "replaced-");
    for (dir, name) in STATE_FILES {
        let (from, to) = match dir {
            Dir::Config => (config, into.join("config")),
            Dir::Home => (home, into.join("home")),
        };
        let copied = fs::create_dir_all(&to)
            .and_then(|()| fs::copy(from.join(name), to.join(name)).map(drop));
        match copied {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                return Err(UpdateError::State(format!(
                    "cannot keep {name} as it is now: {error}"
                )))
            }
            _ => {}
        }
    }
    Ok(())
}

fn open_log(folder: &Path) -> io::Result<File> {
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(folder.join(LOG))
}

/// Tells what goes wrong with no one to answer it to: nobody reads what a bundled app prints.
fn note(folder: &Path, what: &str) {
    eprintln!("kyra: {what}");
    let _ = open_log(folder).and_then(|mut log| writeln!(log, "kyra: {what}"));
}

fn cannot_start(error: &io::Error) -> UpdateError {
    UpdateError::Swap(format!("cannot start what watches the update: {error}"))
}

/// Writes what the watcher reads: itself, the state files and the pending update.
fn prepare(update: &Install<'_>, folder: &Path) -> Result<(), UpdateError> {
    let pending = Pending {
        from: update.from.into(),
        to: update.to.into(),
        installed: update.installed.into(),
        restart_service: update.restart_service,
        new_app: Some(update.new_app.into()),
    };
    write_script(folder)
        .and_then(|()| fs::write(folder.join(NEXT), serde_json::to_vec(&pending)?))
        .map_err(|error| cannot_start(&error))
}

/// The script and the list of the state files, as they are under `state`.
fn write_script(folder: &Path) -> io::Result<()> {
    let list: String = STATE_FILES
        .iter()
        .map(|(dir, name)| match dir {
            Dir::Config => format!("config/{name}\n"),
            Dir::Home => format!("home/{name}\n"),
        })
        .collect();
    fs::write(folder.join("watch.list"), list)?;
    fs::write(folder.join("watch.sh"), SCRIPT)
}

/// What the watcher is told.
struct Run<'a> {
    installed: &'a Path,
    old_pid: u32,
    config: &'a Path,
    new_app: &'a Path,
    to: &'a str,
}

/// Starts the watcher to remove what was kept: there is nothing to wait for, and the swap is done.
fn settle(folder: &Path, pending: &Pending, watcher: &Watcher, lock: File) -> io::Result<()> {
    let run = Run {
        installed: &pending.installed,
        old_pid: 0,
        config: Path::new(""),
        new_app: Path::new(""),
        to: "",
    };
    let mut child = start(folder, &run, watcher, lock)?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// Starts the watcher in a process group of its own, so that it outlives Kyra, with the lock as its input: it
/// holds it until it ends.
fn start(folder: &Path, run: &Run<'_>, watcher: &Watcher, lock: File) -> io::Result<Child> {
    let log = open_log(folder)?;
    Command::new("/bin/sh")
        .arg(folder.join("watch.sh"))
        .arg(run.installed)
        .arg(folder)
        .arg(run.old_pid.to_string())
        .arg(run.config)
        .arg(run.new_app)
        .arg(run.to)
        .env("KYRA_WATCH_OPEN", &watcher.open)
        .env("KYRA_WATCH_SECONDS", watcher.seconds.to_string())
        .stdin(lock)
        .stdout(log.try_clone()?)
        .stderr(log)
        .process_group(0)
        .spawn()
}

/// An update that was put back: which version, and `did-not-open`, `not-put-in-place` or `state-not-restored`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Undone {
    pub version: String,
    pub reason: String,
}

#[derive(Debug, Default)]
pub struct Opened {
    pub undone: Option<Undone>,
    pub restart_service: bool,
}

/// What the first drawing of a window finds of an update, `current` being the version that runs, `config` the
/// app's config folder and `home` Kyra's.
///
/// The new version says it opened; the watcher then removes what was kept, and is started again for that when
/// it is gone; when that cannot be done it is logged, the answer is still given and the next opening tries. While
/// the watcher is taking it out, it says nothing and restarts nothing. The earlier version is told that the
/// update was undone, once; see [`recover`] for an update nothing watches.
pub fn opened(
    config: &Path,
    home: &Path,
    current: &str,
    watcher: &Watcher,
) -> Result<Opened, UpdateError> {
    let mut found = Opened::default();
    if !home.join(UPDATE).is_dir() {
        return Ok(found);
    }
    recover(config, home, current)?;
    let folder = update_dir_in(home)?;
    let report = folder.join(UNDONE);
    if let Ok(bytes) = fs::read(&report) {
        clear(&folder, &[UNDONE])?;
        found.undone = serde_json::from_slice(&bytes).ok();
        return Ok(found);
    }
    let Some(pending) = read_pending(&folder) else {
        return Ok(found);
    };
    let taken_out = [UNDOING, RESTORE_FAILED]
        .iter()
        .any(|mark| folder.join(mark).exists());
    if pending.to != current || taken_out {
        return Ok(found);
    }
    let said = folder.join(OPENED);
    let first = !said.exists();
    fs::write(&said, "")
        .map_err(|error| UpdateError::Swap(format!("cannot say that Kyra opened: {error}")))?;
    found.restart_service = first && pending.restart_service;
    // A failure here must not take the answer with it: the restart is asked for at this opening alone.
    let settled = lock(&folder).and_then(|lock| match lock {
        Some(lock) => write_script(&folder)
            .and_then(|()| settle(&folder, &pending, watcher, lock))
            .map_err(|error| cannot_start(&error)),
        None => Ok(()),
    });
    if let Err(error) = settled {
        note(&folder, &error.to_string());
    }
    Ok(found)
}

/// Ends an update that nothing watches and whose version is not the one that runs, leaving its report for
/// [`opened`]. It is called before a window reads the preferences, so that the ones put back are what it reads.
///
/// A new version that was swapped in may have run, and rewritten the state: the copy is put back, or kept
/// when it cannot be. Then the update stays pending, with the cause, and every call tries again; it is said
/// once. It is removed unrestored only when the swap was never made, or when the new version had opened well and
/// an earlier one was installed over it.
pub fn recover(config: &Path, home: &Path, current: &str) -> Result<(), UpdateError> {
    if !home.join(UPDATE).is_dir() {
        return Ok(());
    }
    let folder = update_dir_in(home)?;
    let Some(pending) = read_pending(&folder) else {
        return Ok(());
    };
    if pending.to == current {
        return Ok(());
    }
    let Some(lock) = lock(&folder)? else {
        return Ok(());
    };
    let ended = end_unwatched(config, home, &folder, pending);
    // Released by name: a process that another thread is starting has the handle too, until it runs its program,
    // and dropping ours would leave the folder locked for that long.
    let _ = lock.unlock();
    ended
}

/// The part of [`recover`] that runs under the lock.
fn end_unwatched(
    config: &Path,
    home: &Path,
    folder: &Path,
    pending: Pending,
) -> Result<(), UpdateError> {
    let undoing = folder.join(UNDOING).exists();
    if !undoing && folder.join(OPENED).exists() {
        abandon(folder);
        return Ok(());
    }
    // `pending.json` is the name it has once the app was swapped. A cut can leave the other name on a swap
    // that was made: then the new app is no longer where it was unpacked.
    let swapped = undoing
        || folder.join(PENDING).exists()
        || pending
            .new_app
            .as_ref()
            .is_some_and(|new_app| matches!(new_app.try_exists(), Ok(false)));
    if !swapped {
        let _ = fs::remove_dir_all(folder.join(STATE));
        say(folder, pending.to, "not-put-in-place")?;
        return clear(folder, MARKS);
    }
    let tried = folder.join(RESTORE_FAILED).exists();
    if !folder.join(RESTORED).exists() {
        let late = if tried {
            keep_replaced(config, home, folder)
        } else {
            Ok(())
        };
        if let Err(error) = late.and_then(|()| put_state_back(config, home)) {
            if !tried {
                say(folder, pending.to, "state-not-restored")?;
            }
            let cause = error.to_string();
            note(folder, &cause);
            return fs::write(folder.join(RESTORE_FAILED), cause).map_err(|error| {
                UpdateError::State(format!("cannot note why it was not put back: {error}"))
            });
        }
    }
    fs::write(folder.join(RESTORED), "").map_err(|error| {
        UpdateError::State(format!("cannot note that it was put back: {error}"))
    })?;
    let _ = fs::remove_dir_all(folder.join(STATE));
    say(folder, pending.to, "did-not-open")?;
    clear(folder, MARKS)
}

/// Leaves the report that [`opened`] tells.
fn say(folder: &Path, version: String, reason: &str) -> Result<(), UpdateError> {
    let report = Undone {
        version,
        reason: reason.into(),
    };
    serde_json::to_vec(&report)
        .map_err(io::Error::from)
        .and_then(|bytes| fs::write(folder.join(UNDONE), bytes))
        .map_err(|error| {
            UpdateError::Swap(format!("cannot say that the update was undone: {error}"))
        })
}

/// The pending update; one cut right after the swap is still under the name of one not swapped yet.
fn read_pending(folder: &Path) -> Option<Pending> {
    [PENDING, NEXT]
        .iter()
        .find_map(|name| serde_json::from_slice(&fs::read(folder.join(name)).ok()?).ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::process::Stdio;

    #[test]
    fn a_stopped_watcher_frees_the_lock_though_what_it_ran_lives_on() {
        let folder = tempfile::tempdir().expect("a folder");
        let held = lock(folder.path()).expect("lock").expect("free");
        let mut watcher = Command::new("/bin/sh")
            .args(["-c", "exec 3<&0; sleep 3 & echo started; wait"])
            .stdin(held.try_clone().expect("another handle"))
            .stdout(Stdio::piped())
            .spawn()
            .expect("sh");
        let mut said = String::new();
        BufReader::new(watcher.stdout.take().expect("its output"))
            .read_line(&mut said)
            .expect("read");

        stop(watcher, &held, || {});
        drop(held);

        assert!(lock(folder.path()).expect("lock").is_some());
    }
}

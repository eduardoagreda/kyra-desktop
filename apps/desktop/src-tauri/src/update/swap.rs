//! Putting a new version where the installed app is, and the earlier one back. The new version is unpacked
//! beside the installed app, on the same volume, so that each move of an app is one rename: it is whole in one
//! place or in the other.

use super::own_identity::command;
use super::{UpdateError, PENDING};
use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs::{self, DirBuilder, File};
use std::io::{self, Seek};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const TAR: &str = "/usr/bin/tar";
const PS: &str = "/bin/ps";
/// The one entry at the top of a package.
const APP: &str = "Kyra.app";
/// How the folder a package is unpacked into begins.
const UNPACKING: &str = ".kyra-unpack-";
/// How what is being removed from beside the installed app is named until it is gone.
const REMOVING: &str = ".kyra-discard-";

/// The app bundle the program at `exe` is in.
pub fn app_of(exe: &Path) -> Result<PathBuf, UpdateError> {
    let programs = exe.parent();
    let contents = programs.and_then(Path::parent);
    let app = contents.and_then(Path::parent);
    let named = |folder: Option<&Path>, name: &str| {
        folder.and_then(Path::file_name) == Some(OsStr::new(name))
    };
    match app {
        Some(app)
            if named(programs, "MacOS")
                && named(contents, "Contents")
                && app.extension() == Some(OsStr::new("app")) =>
        {
            Ok(app.to_owned())
        }
        _ => Err(UpdateError::Swap(format!(
            "Kyra is not running from an app bundle: {}",
            exe.display()
        ))),
    }
}

/// The app this program is in: what an update replaces.
pub fn installed_app() -> Result<PathBuf, UpdateError> {
    let exe = std::env::current_exe()
        .and_then(|exe| exe.canonicalize())
        .map_err(|error| UpdateError::Swap(format!("cannot locate Kyra: {error}")))?;
    app_of(&exe)
}

/// Why `what` could not be done in `folder`: the folder cannot be written, or `otherwise`.
fn refused(
    folder: &Path,
    what: &str,
    error: io::Error,
    otherwise: fn(String) -> UpdateError,
) -> UpdateError {
    match error.kind() {
        io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => {
            UpdateError::NoPermission(folder.to_owned())
        }
        _ => otherwise(format!("{what}: {error}")),
    }
}

/// A path in `parent` that nothing has: `prefix`, then this process and the time.
fn unused(parent: &Path, prefix: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    parent.join(format!("{prefix}{}-{nanos}", std::process::id()))
}

/// A new folder of this process in `parent`, the person's alone.
fn scratch(parent: &Path) -> io::Result<PathBuf> {
    let folder = unused(parent, UNPACKING);
    DirBuilder::new().mode(0o700).create(&folder)?;
    Ok(folder)
}

/// Removes what is at `folder` and what it holds, folders that cannot be written included.
fn remove_tree(folder: &Path) -> io::Result<()> {
    if fs::symlink_metadata(folder)?.is_file() {
        return fs::remove_file(folder);
    }
    if fs::remove_dir_all(folder).is_ok() {
        return Ok(());
    }
    open_folders(folder);
    fs::remove_dir_all(folder)
}

fn open_folders(folder: &Path) {
    let Ok(meta) = fs::symlink_metadata(folder) else {
        return;
    };
    if !meta.is_dir() {
        return;
    }
    let mut permissions = meta.permissions();
    permissions.set_mode(permissions.mode() | 0o700);
    let _ = fs::set_permissions(folder, permissions);
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        open_folders(&entry.path());
    }
}

/// Removes what is at `path`, if anything is there. It is renamed first, so that a removal that fails half way
/// leaves nothing under its name; what already has a name of something being removed keeps it.
fn throw_away(path: &Path) -> io::Result<()> {
    if fs::symlink_metadata(path).is_err() {
        return Ok(());
    }
    if path
        .file_name()
        .is_some_and(|name| name.as_encoded_bytes().starts_with(REMOVING.as_bytes()))
    {
        return remove_tree(path);
    }
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let aside = unused(parent, REMOVING);
    fs::rename(path, &aside)?;
    remove_tree(&aside)
}

/// [`throw_away`] of what is only in the way: what stays is told, and taken by a later swap.
fn clear_away(path: &Path) {
    if let Err(error) = throw_away(path) {
        eprintln!("kyra: cannot remove {}: {error}", path.display());
    }
}

/// Whether there is no process `pid`.
fn is_gone(pid: libc::pid_t) -> bool {
    // Signal 0 sends nothing: it only asks.
    pid > 0
        && unsafe { libc::kill(pid, 0) } != 0
        && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
}

/// Whether the process `pid` may be removing what is named after it: a Kyra or its watcher, told by its command
/// line. One whose command line cannot be asked for is taken for one.
fn may_be_removing(pid: libc::pid_t) -> bool {
    let mut ps = command(PS);
    // With a UTF-8 locale, as `watch.sh` asks: without one a letter with an accent is written as an escape.
    ps.env("LC_ALL", "en_US.UTF-8")
        .args(["-ww", "-o", "command=", "-p", &pid.to_string()]);
    let Ok(listed) = ps.output() else {
        return true;
    };
    let line = String::from_utf8_lossy(&listed.stdout);
    listed.status.code().is_none() || line.contains("kyra-desktop") || line.contains("/watch.sh ")
}

/// Whether what is being removed under `name` is left over: unless another process that is still running, and is
/// a Kyra or a watcher, has its number in it. A number that was given to another program holds nothing.
fn is_left_over(name: &str) -> bool {
    !owner(name, REMOVING).is_some_and(|pid| {
        pid.unsigned_abs() != std::process::id() && !is_gone(pid) && may_be_removing(pid)
    })
}

/// The process in the name of an entry that begins with `prefix`, then its number and a time.
fn owner(name: &str, prefix: &str) -> Option<libc::pid_t> {
    name.strip_prefix(prefix)?.split_once('-')?.0.parse().ok()
}

/// What is at `path`, however its place is spelled.
fn identity(path: &Path) -> Option<(u64, u64)> {
    let meta = fs::symlink_metadata(path).ok()?;
    Some((meta.dev(), meta.ino()))
}

/// Removes what updates that were cut left in `parent`, the folder of `installed`: an app that was going back,
/// what was being removed and no running Kyra or watcher is removing, and the unpacking folder of a Kyra that is
/// no more. The folder `new_app` is in stays.
fn sweep(parent: &Path, installed: &Path, new_app: &Path) {
    clear_away(&beside(installed, ".undone"));
    let new_app = new_app.canonicalize();
    let held: Vec<_> = new_app
        .iter()
        .flat_map(|app| app.ancestors())
        .filter_map(identity)
        .collect();
    // Listed whole before anything is renamed: a listing may show a new name again.
    let entries: Vec<_> = fs::read_dir(parent)
        .into_iter()
        .flatten()
        .flatten()
        .collect();
    for entry in entries {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let left = owner(name, UNPACKING).is_some_and(is_gone)
            || (name.starts_with(REMOVING) && is_left_over(name));
        let path = entry.path();
        if left && !identity(&path).is_some_and(|is| held.contains(&is)) {
            clear_away(&path);
        }
    }
}

/// What `tar` printed of `package`, when it went well. The package is read from its start.
fn tar(args: &[&OsStr], package: &mut File) -> Result<String, UpdateError> {
    let failed = |error| UpdateError::Unpack(format!("tar: {error}"));
    package.rewind().map_err(failed)?;
    let output = command(TAR)
        .args(args)
        .stdin(package.try_clone().map_err(failed)?)
        .output()
        .map_err(failed)?;
    if !output.status.success() {
        let said = String::from_utf8_lossy(&output.stderr);
        return Err(UpdateError::Unpack(format!(
            "tar failed ({}): {}",
            output.status,
            said.trim()
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// The folders and name of `path` inside a package, without regard to case, as the disk takes them; `None`
/// when it is absolute or goes up.
fn parts(path: &str) -> Option<Vec<String>> {
    if path.starts_with('/') {
        return None;
    }
    path.split('/')
        .filter(|part| !part.is_empty() && *part != ".")
        .map(|part| (part != "..").then(|| part.to_lowercase()))
        .collect()
}

fn inside_the_app(parts: &[String]) -> bool {
    parts
        .first()
        .is_some_and(|top| top.eq_ignore_ascii_case(APP))
}

/// Whether one of the folders `parts` is in is a link.
fn through_a_link(parts: &[String], links: &HashSet<Vec<String>>) -> bool {
    (1..parts.len()).any(|end| links.contains(&parts[..end]))
}

/// Whether the symbolic link at `link`, pointing at `target`, ends inside the app. It goes up only from real
/// folders: from where another link leads, "up" is not what the name says.
fn link_stays(link: &[String], target: &str, links: &HashSet<Vec<String>>) -> bool {
    if target.starts_with('/') || link.len() < 2 {
        return false;
    }
    let mut at = link[..link.len() - 1].to_vec();
    let mut crossed = false;
    for part in target.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if crossed || at.pop().is_none() {
                    return false;
                }
            }
            part => {
                at.push(part.to_lowercase());
                crossed |= links.contains(&at);
            }
        }
    }
    inside_the_app(&at)
}

/// Refuses a package before anything of it is extracted: `names` is what `tar -tzf` listed and `long` what
/// `tar -tvzf` did, the same entries in the same order.
fn check_listing(names: &str, long: &str) -> Result<(), UpdateError> {
    let refuse = |why: &str, name: &str| Err(UpdateError::Unpack(format!("{why}: {name}")));
    let (names, long): (Vec<_>, Vec<_>) = (names.lines().collect(), long.lines().collect());
    if names.len() != long.len() || names.is_empty() {
        return refuse("there is no app in the package", APP);
    }
    let links: HashSet<Vec<String>> = names
        .iter()
        .zip(&long)
        .filter(|(_, line)| line.starts_with('l'))
        .filter_map(|(name, _)| parts(name))
        .collect();
    for (name, line) in names.iter().zip(&long) {
        // `tar` lists a letter outside ASCII as an escape, and the disk folds its case in ways this does not:
        // where a link of such a name, or to such a name, leads cannot be told from the listing.
        if line.starts_with(['l', 'h']) && (!line.is_ascii() || line.contains('\\')) {
            return refuse(
                "a link leaves the app, or its name is not plain ASCII",
                name,
            );
        }
        let Some(at) = parts(name) else {
            return refuse("an entry leaves the folder", name);
        };
        if name.split('/').next() != Some(APP) {
            return refuse("an entry is not in Kyra.app", name);
        }
        if through_a_link(&at, &links) {
            return refuse("an entry is written through a link", name);
        }
        let target = |arrow: &str| {
            line.split_once(&format!(" {name}{arrow}"))
                .map(|(_, to)| to)
        };
        let fine = match line.chars().next() {
            Some('-' | 'd') => true,
            Some('l') => target(" -> ").is_some_and(|to| link_stays(&at, to, &links)),
            // A hard link names another entry, from the top of the package.
            Some('h') => target(" link to ").and_then(parts).is_some_and(|to| {
                inside_the_app(&to) && !links.contains(&to) && !through_a_link(&to, &links)
            }),
            _ => false,
        };
        if !fine {
            return refuse("a link leaves the app, or an entry is not a file", name);
        }
    }
    Ok(())
}

fn extract(package: &mut File, into: &Path) -> Result<PathBuf, UpdateError> {
    tar(
        &[
            "-xzf".as_ref(),
            "-".as_ref(),
            "-C".as_ref(),
            into.as_os_str(),
        ],
        package,
    )?;
    let app = into.join(APP);
    if fs::symlink_metadata(&app).is_ok_and(|meta| meta.is_dir()) {
        Ok(app)
    } else {
        Err(UpdateError::Unpack("there is no app in the package".into()))
    }
}

/// Unpacks `package` into a new folder beside `installed` and answers the app in it. A package with an entry
/// that is not in `Kyra.app`, or a link that leaves it, is refused. A failure leaves no folder.
pub fn unpack(package: &Path, installed: &Path) -> Result<PathBuf, UpdateError> {
    unpack_checked(package, installed, || {})
}

/// [`unpack`], calling `checked` between what checks the package and what extracts it.
fn unpack_checked(
    package: &Path,
    installed: &Path,
    checked: impl FnOnce(),
) -> Result<PathBuf, UpdateError> {
    // Opened once: what is extracted is what was checked, whatever takes the package's name meanwhile.
    let mut package = File::open(package)
        .map_err(|error| UpdateError::Unpack(format!("cannot open the package: {error}")))?;
    let names = tar(&["-tzf".as_ref(), "-".as_ref()], &mut package)?;
    // The owner and the group as numbers: their names are the archive's to choose, and `tar` prints them before
    // the name of the entry, where `check_listing` looks for it.
    let long = tar(
        &["--numeric-owner".as_ref(), "-tvzf".as_ref(), "-".as_ref()],
        &mut package,
    )?;
    check_listing(&names, &long)?;
    checked();
    let parent = folder_of(installed)?;
    let folder = scratch(parent)
        .map_err(|error| refused(parent, "cannot make a folder", error, UpdateError::Unpack))?;
    let app = extract(&mut package, &folder);
    if app.is_err() {
        let _ = remove_tree(&folder);
    }
    app
}

/// Removes the folder `unpack` made for `new_app`, which is of no use after a later step failed.
pub fn discard(new_app: &Path) {
    if let Some(folder) = unpacking_folder(new_app) {
        let _ = remove_tree(folder);
    }
}

fn unpacking_folder(new_app: &Path) -> Option<&Path> {
    new_app.parent().filter(|folder| {
        folder
            .file_name()
            .and_then(OsStr::to_str)
            .is_some_and(|name| name.starts_with(UNPACKING))
    })
}

fn folder_of(installed: &Path) -> Result<&Path, UpdateError> {
    installed
        .parent()
        .ok_or_else(|| UpdateError::Swap(format!("{} is in no folder", installed.display())))
}

/// `installed` with `suffix` after its whole name.
fn beside(installed: &Path, suffix: &str) -> PathBuf {
    let mut path = installed.as_os_str().to_owned();
    path.push(suffix);
    path.into()
}

fn previous_of(installed: &Path) -> PathBuf {
    beside(installed, ".previous")
}

fn is_folder(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir())
}

fn rename(folder: &Path, from: &Path, to: &Path) -> Result<(), UpdateError> {
    fs::rename(from, to).map_err(|error| {
        let what = format!("cannot move {} to {}", from.display(), to.display());
        refused(folder, &what, error, UpdateError::Swap)
    })
}

/// The second rename of a swap, `from` to `to`. When it fails, `first` is undone.
fn second_rename(from: &Path, to: &Path, first: (&Path, &Path)) -> Result<(), UpdateError> {
    let Err(error) = fs::rename(from, to) else {
        return Ok(());
    };
    let (was, is) = first;
    let back = match fs::rename(is, was) {
        Ok(()) => String::new(),
        Err(again) => format!("; the app is left at {}: {again}", is.display()),
    };
    Err(UpdateError::Swap(format!(
        "cannot move {} to {}: {error}{back}",
        from.display(),
        to.display()
    )))
}

/// Puts `new_app` where `installed` is and keeps the installed one as `<installed>.previous`, which is
/// answered. `update` is the folder of the update: while it says one is pending, the earlier app of that one is
/// not removed. A failure leaves the installed app in its place.
///
/// `new_app` must be signed: a signing that failed leaves a bundle half signed, which must never be given
/// here.
pub fn swap(new_app: &Path, installed: &Path, update: &Path) -> Result<PathBuf, UpdateError> {
    let parent = folder_of(installed)?;
    let previous = previous_of(installed);
    for app in [new_app, installed] {
        if !is_folder(app) {
            return Err(UpdateError::Swap(format!(
                "there is no app at {}",
                app.display()
            )));
        }
    }
    let probe = scratch(parent)
        .map_err(|error| refused(parent, "cannot write", error, UpdateError::Swap))?;
    let _ = fs::remove_dir(probe);
    let settled = matches!(update.join(PENDING).try_exists(), Ok(false));
    if settled {
        sweep(parent, installed, new_app);
    }
    if fs::symlink_metadata(&previous).is_ok() {
        if !settled {
            return Err(UpdateError::Swap(
                "an earlier update is still pending".into(),
            ));
        }
        throw_away(&previous).map_err(|error| {
            UpdateError::Swap(format!("cannot remove {}: {error}", previous.display()))
        })?;
    }
    rename(parent, installed, &previous)?;
    second_rename(new_app, installed, (installed, &previous))?;
    // Empty now.
    if let Some(folder) = unpacking_folder(new_app) {
        let _ = fs::remove_dir(folder);
    }
    Ok(previous)
}

/// Puts `<installed>.previous` back where `installed` is, and removes what was there. It also ends a swap that
/// was cut between its two renames, with nothing installed. A failure leaves the installed app in its place.
pub fn swap_back(installed: &Path) -> Result<(), UpdateError> {
    let parent = folder_of(installed)?;
    let previous = previous_of(installed);
    if !is_folder(&previous) {
        return Err(UpdateError::Swap(format!(
            "there is no earlier version at {}",
            previous.display()
        )));
    }
    if fs::symlink_metadata(installed).is_err() {
        return rename(parent, &previous, installed);
    }
    let undone = beside(installed, ".undone");
    // Left by a going back that was cut: out of the way, so that what of it cannot be removed does not stop
    // this one. The move below says so when it stays where it is.
    clear_away(&undone);
    rename(parent, installed, &undone)?;
    second_rename(&previous, installed, (installed, &undone))?;
    clear_away(&undone);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A package in `folder` of an app whose one file says `says`.
    fn package(folder: &Path, says: &str) -> PathBuf {
        let source = folder.join(says);
        fs::create_dir_all(source.join(APP)).expect("folders");
        fs::write(source.join(APP).join("says"), says).expect("a file");
        let package = folder.join(format!("{says}.tar.gz"));
        tar_of(&source, &package);
        package
    }

    fn tar_of(source: &Path, package: &Path) {
        let done = command(TAR)
            .arg("-czf")
            .arg(package)
            .arg("-C")
            .arg(source)
            .arg(APP)
            .status()
            .expect("tar");
        assert!(done.success());
    }

    #[test]
    fn what_is_extracted_is_what_was_checked_whatever_takes_the_packages_name() {
        let scratch = tempfile::tempdir().expect("scratch");
        let checked = package(scratch.path(), "checked");
        let other = package(scratch.path(), "other");
        let installed = scratch.path().join(APP);

        let new = unpack_checked(&checked, &installed, || {
            fs::rename(&other, &checked).expect("replaced");
        })
        .expect("unpacked");

        assert_eq!(fs::read(new.join("says")).expect("there"), b"checked");
    }
}

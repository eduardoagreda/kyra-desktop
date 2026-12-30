//! A release's package: downloaded, and checked against the project's key before anything else touches it.

use super::first_open::note;
use super::state::refuses_folder_sync;
use super::{agent, fetch, is_release_version, offer, Manifest, UpdateError, TIMEOUT};
use base64::{engine::general_purpose::STANDARD, Engine};
use minisign_verify::{PublicKey, Signature};
use serde::Serialize;
use std::fs::{self, DirBuilder, File};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Where the releases' files are downloaded from: `<RELEASES>/v<version>/<file>`.
pub const RELEASES: &str = "https://github.com/eduardoagreda/kyra-desktop/releases/download";

/// The project's public key, as `tauri signer generate` writes its `.pub` file. This is the one place where the
/// real key is embedded. A build without one downloads nothing.
pub const PROJECT_KEY: Option<&str> = Some(include_str!("../../update.pub"));

/// Far beyond any real package: a longer one is damage or abuse.
pub const MAX_PACKAGE_BYTES: u64 = 200 * 1024 * 1024;
/// The whole request: a connection that stalls, or that is this slow, ends here.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// In the folder of the update: the one package that is here.
const DOWNLOADS: &str = "download";
/// The name of a package that is not verified yet. No package is called this: see [`is_bare_name`].
const PARTIAL: &str = "~partial";

/// The steps of installing an update, in their order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Step {
    Download,
    Check,
    Sign,
    Install,
}

/// How far an update is; `done` and `total` are bytes of the download, and a `total` of 0 is one not known.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Progress {
    pub step: Step,
    pub done: u64,
    pub total: u64,
}

/// Where a package comes from, what checks it and where it is put.
pub struct Source<'a> {
    pub releases: &'a str,
    /// The public key, in the form of [`PROJECT_KEY`].
    pub key: Option<&'a str>,
    /// The version that runs: only a newer one is downloaded.
    pub current: &'a str,
    /// The folder of the update; the package goes into `download` inside it.
    pub folder: &'a Path,
    pub max_bytes: u64,
}

/// A package that is here and checked.
#[derive(Debug, Clone, PartialEq)]
pub struct Package {
    pub version: String,
    pub path: PathBuf,
    /// The version of the session service it carries, as `update.json` says it: nothing signed covers it.
    pub service: u32,
    /// The signature the package verified against, as `update.json` carries it.
    pub signature: String,
}

impl Package {
    /// Checks again what is on disk, for whoever is about to use it by its path.
    pub fn verify(&self, key: Option<&str>) -> Result<(), UpdateError> {
        let key = public_key(key.ok_or(UpdateError::NoKey)?)?;
        let name = self.path.file_name().and_then(|name| name.to_str());
        let name = name.ok_or_else(|| not_verified("the package has no name"))?;
        check(
            &self.path,
            &key,
            &decoded(&self.signature)?,
            name,
            &self.version,
        )
    }
}

/// Downloads the package `manifest` names and checks it; answers where it is. One that is already here, from an
/// update that was not completed, is checked and not downloaded again. The package has another name
/// until what reached the disk has verified, and a failure removes it. What an earlier download left stays until
/// the new package has its name.
pub fn download(
    manifest: &Manifest,
    from: &Source<'_>,
    on: impl FnMut(Progress),
) -> Result<PathBuf, UpdateError> {
    download_with(manifest, from, |path| File::create(path), on)
}

/// [`download`], writing the package with what `create` answers for its path.
pub fn download_with<W: Write>(
    manifest: &Manifest,
    from: &Source<'_>,
    create: impl FnOnce(&Path) -> io::Result<W>,
    mut on: impl FnMut(Progress),
) -> Result<PathBuf, UpdateError> {
    let key = public_key(from.key.ok_or(UpdateError::NoKey)?)?;
    // The manifest is not signed: nothing of it is taken for granted.
    if !is_bare_name(&manifest.package) {
        return Err(not_verified("the package's name is not a bare file name"));
    }
    if offer(manifest, from.current, false).is_none() {
        return Err(not_verified("the release is not newer than this Kyra"));
    }
    let signature = decoded(&manifest.signature)?;
    // Another key's signature, or a legacy one, is refused before anything is asked for.
    key.verify_stream(&signature)
        .map_err(|error| not_verified(&format!("the signature cannot be checked: {error}")))?;

    let folder = downloads(from.folder)?;
    let path = folder.join(&manifest.package);
    if let Some(size) = size_of_a_file(&path).filter(|size| *size <= from.max_bytes) {
        if check(
            &path,
            &key,
            &signature,
            &manifest.package,
            &manifest.version,
        )
        .is_ok()
        {
            for step in [Step::Download, Step::Check] {
                on(Progress {
                    step,
                    done: size,
                    total: size,
                });
            }
            remove_all_but(from.folder, &folder, &path);
            return Ok(path);
        }
    }
    let url = format!(
        "{}/v{}/{}",
        from.releases, manifest.version, manifest.package
    );
    let response = agent(&url, DOWNLOAD_TIMEOUT)
        .get(&url)
        .call()
        .map_err(|error| UpdateError::Network(error.to_string()))?;
    let total = response.body().content_length().unwrap_or(0);
    let too_long = || UpdateError::Network(format!("the package is over {} bytes", from.max_bytes));
    if total > from.max_bytes {
        return Err(too_long());
    }
    let partial = folder.join(PARTIAL);
    let unwritten = |error| refused(&folder, "cannot write the package", error);
    let fetch_into = || {
        let mut file = create(&partial).map_err(unwritten)?;
        let mut body = response.into_body().into_reader();
        let mut piece = vec![0; 64 * 1024];
        let mut done = 0;
        loop {
            let read = body
                .read(&mut piece)
                .map_err(|error| UpdateError::Network(error.to_string()))?;
            if read == 0 {
                break;
            }
            done += read as u64;
            if done > from.max_bytes {
                return Err(too_long());
            }
            file.write_all(&piece[..read]).map_err(unwritten)?;
            on(Progress {
                step: Step::Download,
                done,
                total,
            });
        }
        file.flush().map_err(unwritten)?;
        drop(file);
        check_length(done, total)?;
        File::open(&partial)
            .and_then(|file| file.sync_all())
            .map_err(unwritten)?;
        on(Progress {
            step: Step::Check,
            done,
            total,
        });
        check(
            &partial,
            &key,
            &signature,
            &manifest.package,
            &manifest.version,
        )?;
        // A folder is no package, and nothing can be renamed over one.
        if path.is_dir() {
            fs::remove_dir_all(&path).map_err(unwritten)?;
        }
        // Under its name before anything earlier goes: no failure leaves the folder with no package.
        fs::rename(&partial, &path).map_err(unwritten)?;
        let synced = File::open(&folder).and_then(|folder| folder.sync_all());
        tell_unsynced(from.folder, synced);
        remove_all_but(from.folder, &folder, &path);
        Ok(())
    };
    match fetch_into() {
        Ok(()) => Ok(path),
        Err(error) => {
            let _ = fs::remove_file(&partial);
            Err(error)
        }
    }
}

/// The size of the file at `path`; none for what is not a file of its own, as a folder or a link.
fn size_of_a_file(path: &Path) -> Option<u64> {
    let meta = fs::symlink_metadata(path).ok()?;
    meta.is_file().then_some(meta.len())
}

/// The package is in its place whether its folder was synced or not. A volume that does not support it is
/// expected; anything else is noted.
fn tell_unsynced(update: &Path, synced: io::Result<()>) {
    match synced {
        Err(error) if !refuses_folder_sync(&error) => note(
            update,
            &format!("cannot sync the folder of the download: {error}"),
        ),
        _ => {}
    }
}

/// A server that says a length and sends another one did not send the package.
fn check_length(done: u64, total: u64) -> Result<(), UpdateError> {
    if total != 0 && done != total {
        return Err(UpdateError::Network("the download was cut short".into()));
    }
    Ok(())
}

/// Whether the file at `path` is the package `name` of the release of `version`, signed with `key`.
fn check(
    path: &Path,
    key: &PublicKey,
    signature: &Signature,
    name: &str,
    version: &str,
) -> Result<(), UpdateError> {
    let unread = |error| refused(path, "cannot read the package", error);
    let mut verifier = key
        .verify_stream(signature)
        .map_err(|error| not_verified(&format!("the signature cannot be checked: {error}")))?;
    let mut file = File::open(path).map_err(unread)?;
    let mut piece = vec![0; 64 * 1024];
    loop {
        let read = file.read(&mut piece).map_err(unread)?;
        if read == 0 {
            break;
        }
        verifier.update(&piece[..read]);
    }
    verifier
        .finalize()
        .map_err(|_| not_verified("the signature is not of these bytes"))?;
    // The version and the file's name are inside what was signed: another release's package, or another one of
    // the same release, is not this one.
    for bound in [format!("version:{version}"), format!("file:{name}")] {
        if !signature.trusted_comment().split('\t').any(|f| f == bound) {
            return Err(not_verified(&format!("what was signed is not {bound}")));
        }
    }
    Ok(())
}

/// The interface has one sentence for all of these: the log says which it was.
fn not_verified(why: &str) -> UpdateError {
    eprintln!("kyra: the package is not verified: {why}");
    UpdateError::NotVerified
}

/// Downloads the package of the release of `version`, as that release's own `update.json` describes it.
pub fn download_version(
    version: &str,
    from: &Source<'_>,
    on: impl FnMut(Progress),
) -> Result<Package, UpdateError> {
    if from.key.is_none() {
        return Err(UpdateError::NoKey);
    }
    if !is_release_version(version) {
        return Err(not_verified("what was asked for is not a version"));
    }
    let url = format!("{}/v{version}/update.json", from.releases);
    let manifest =
        fetch(&url, TIMEOUT).map_err(|error| UpdateError::Network(format!("{error:#}")))?;
    if manifest.version != version {
        return Err(not_verified("the release describes another version"));
    }
    let path = download(&manifest, from, on)?;
    Ok(Package {
        version: manifest.version,
        path,
        service: manifest.service,
        signature: manifest.signature,
    })
}

/// The text a base64 field holds, as `tauri signer` writes its keys and signatures.
fn text_of(base64: &str) -> Result<String, UpdateError> {
    STANDARD
        .decode(base64.trim())
        .ok()
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .ok_or_else(|| not_verified("a key or a signature is not base64 text"))
}

fn public_key(base64: &str) -> Result<PublicKey, UpdateError> {
    PublicKey::decode(&text_of(base64)?).map_err(|_| not_verified("the key is not a public key"))
}

fn decoded(signature: &str) -> Result<Signature, UpdateError> {
    Signature::decode(&text_of(signature)?)
        .map_err(|_| not_verified("the signature is not a signature"))
}

/// A file name that is only that: no folder, no way up and nothing an address reads as more than a name.
fn is_bare_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && !name.contains("..")
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-+".contains(&byte))
}

/// Why `what` could not be done in `folder`.
fn refused(folder: &Path, what: &str, error: io::Error) -> UpdateError {
    match error.kind() {
        io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => {
            UpdateError::NoPermission(folder.to_owned())
        }
        _ => UpdateError::Swap(format!("{what}: {error}")),
    }
}

/// The folder of the downloads inside `update`, with nothing unverified in it.
fn downloads(update: &Path) -> Result<PathBuf, UpdateError> {
    let folder = update.join(DOWNLOADS);
    let failed = |error| refused(&folder, "cannot make the folder of the download", error);
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&folder)
        .map_err(failed)?;
    match fs::remove_file(folder.join(PARTIAL)) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(failed(error)),
        _ => Ok(folder),
    }
}

/// Removes every entry of `folder` but `kept`: one package is here at a time. What cannot be removed stays,
/// and is noted in the log of the folder `update`.
fn remove_all_but(update: &Path, folder: &Path, kept: &Path) {
    let told = |path: &Path, error: io::Error| {
        note(
            update,
            &format!("cannot remove {}: {error}", path.display()),
        );
    };
    // Not by name: the disk may have kept the name of an earlier file that differs only in case.
    let identity = |meta: fs::Metadata| (meta.dev(), meta.ino());
    let kept = match fs::symlink_metadata(kept) {
        Ok(meta) => identity(meta),
        Err(error) => return told(folder, error),
    };
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries.collect::<Vec<_>>(),
        Err(error) => return told(folder, error),
    };
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                told(folder, error);
                continue;
            }
        };
        let path = entry.path();
        let removed = entry.metadata().and_then(|meta| {
            if meta.is_dir() {
                fs::remove_dir_all(&path)
            } else if identity(meta) == kept {
                Ok(())
            } else {
                fs::remove_file(&path)
            }
        });
        if let Err(error) = removed {
            told(&path, error);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_that_fails_to_sync_is_noted_and_one_that_cannot_be_synced_is_not() {
        let update = tempfile::tempdir().expect("a folder");
        let log = || fs::read_to_string(update.path().join("watch.log")).unwrap_or_default();

        tell_unsynced(update.path(), Err(io::ErrorKind::Unsupported.into()));
        tell_unsynced(update.path(), Ok(()));
        assert_eq!(log(), "");

        tell_unsynced(update.path(), Err(io::Error::from_raw_os_error(libc::EIO)));
        assert!(
            log().contains("cannot sync the folder of the download"),
            "{}",
            log()
        );
    }

    #[test]
    fn a_body_that_is_not_as_long_as_it_said_was_cut_short() {
        for (done, total) in [(99, 100), (101, 100), (0, 1)] {
            let cut = check_length(done, total);
            assert!(
                matches!(cut, Err(UpdateError::Network(_))),
                "{done} of {total}: {cut:?}"
            );
        }
        // A length that was not said says nothing.
        assert!(check_length(100, 100).is_ok());
        assert!(check_length(99, 0).is_ok());
    }
}

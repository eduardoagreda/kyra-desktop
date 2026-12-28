//! A release's package: downloaded, and checked against the project's key before anything else touches it.

use super::{agent, fetch, is_release_version, offer, Manifest, UpdateError, TIMEOUT};
use base64::{engine::general_purpose::STANDARD, Engine};
use minisign_verify::{PublicKey, Signature};
use serde::Serialize;
use std::fs::{self, DirBuilder, File};
use std::io::{self, Read, Write};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Where the releases' files are downloaded from: `<RELEASES>/v<version>/<file>`.
pub const RELEASES: &str = "https://github.com/eduardoagreda/kyra-desktop/releases/download";

/// The project's public key, as `tauri signer generate` writes its `.pub` file. This is the one place where the
/// real key is embedded: `Some(include_str!("../../update.pub"))`. Without it nothing is downloaded.
pub const PROJECT_KEY: Option<&str> = None;

/// Far beyond any real package: a longer one is damage or abuse.
pub const MAX_PACKAGE_BYTES: u64 = 200 * 1024 * 1024;
/// What a package may take to arrive: a connection that stalls ends here.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// In the folder of the update: the one package that is here.
const DOWNLOADS: &str = "download";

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
    /// The version of the session service it carries.
    pub service: u32,
}

/// Downloads the package `manifest` names and checks it; answers where it is. A failure leaves no file.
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
    if !is_bare_name(&manifest.package) || offer(manifest, from.current, 0).is_none() {
        return Err(UpdateError::NotVerified);
    }
    let signature = text_of(&manifest.signature)
        .and_then(|text| Signature::decode(&text).map_err(|_| UpdateError::NotVerified))?;
    let mut verifier = key
        .verify_stream(&signature)
        .map_err(|_| UpdateError::NotVerified)?;

    let folder = emptied(from.folder)?;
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
    let path = folder.join(&manifest.package);
    let unwritten = |error| refused(&folder, "cannot write the package", error);
    let fetch_into = || {
        let mut file = create(&path).map_err(unwritten)?;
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
            verifier.update(&piece[..read]);
            on(Progress {
                step: Step::Download,
                done,
                total,
            });
        }
        file.flush().map_err(unwritten)?;
        if total != 0 && done != total {
            return Err(UpdateError::Network("the download was cut short".into()));
        }
        on(Progress {
            step: Step::Check,
            done,
            total,
        });
        verifier.finalize().map_err(|_| UpdateError::NotVerified)?;
        // The version is inside what was signed: another release's package is not this one.
        let bound = format!("version:{}", manifest.version);
        if !signature.trusted_comment().split('\t').any(|f| f == bound) {
            return Err(UpdateError::NotVerified);
        }
        Ok(())
    };
    match fetch_into() {
        Ok(()) => Ok(path),
        Err(error) => {
            let _ = fs::remove_file(&path);
            Err(error)
        }
    }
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
        return Err(UpdateError::NotVerified);
    }
    let url = format!("{}/v{version}/update.json", from.releases);
    let manifest =
        fetch(&url, TIMEOUT).map_err(|error| UpdateError::Network(format!("{error:#}")))?;
    if manifest.version != version {
        return Err(UpdateError::NotVerified);
    }
    let path = download(&manifest, from, on)?;
    Ok(Package {
        version: manifest.version,
        path,
        service: manifest.service,
    })
}

/// The text a base64 field holds, as `tauri signer` writes its keys and signatures.
fn text_of(base64: &str) -> Result<String, UpdateError> {
    STANDARD
        .decode(base64.trim())
        .ok()
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .ok_or(UpdateError::NotVerified)
}

fn public_key(base64: &str) -> Result<PublicKey, UpdateError> {
    PublicKey::decode(&text_of(base64)?).map_err(|_| UpdateError::NotVerified)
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

/// The folder of the downloads inside `update`, with nothing of an earlier one in it.
fn emptied(update: &Path) -> Result<PathBuf, UpdateError> {
    let folder = update.join(DOWNLOADS);
    let failed = |error| refused(&folder, "cannot empty the folder of the download", error);
    match fs::remove_dir_all(&folder) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(failed(error)),
        _ => {}
    }
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&folder)
        .map_err(failed)?;
    Ok(folder)
}

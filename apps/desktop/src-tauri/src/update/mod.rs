//! Kyra's own updates. Asking for the latest release, and for the pre-releases when the person wants them, is all the
//! app asks of the network.

// Installing is Unix's: on Windows a new version is only told, see `windows.rs`.
#[cfg(unix)]
pub mod download;
mod error;
#[cfg(unix)]
mod first_open;
pub mod manifest;
#[cfg(unix)]
pub mod own_identity;
#[cfg(unix)]
mod ready;
#[cfg(unix)]
pub mod sign;
#[cfg(unix)]
pub mod state;
#[cfg(unix)]
pub mod swap;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;

#[cfg(unix)]
pub use download::{
    download, download_version, download_with, Package, Progress, Source, Step, MAX_PACKAGE_BYTES,
    PROJECT_KEY, RELEASES,
};
pub use error::UpdateError;
#[cfg(unix)]
pub use first_open::{install, opened, recover, Install, Opened, Pending, Undone, Watcher};
pub use manifest::{is_release_version, offer, parse, Manifest, Note, Offer};
#[cfg(unix)]
pub use own_identity::{own_identity, signing_dir, OwnIdentity};
#[cfg(unix)]
pub use ready::{install_ready, make_ready, InstallReady, MakeReady};
#[cfg(unix)]
pub use sign::{installed_identity, next_identity, sign, Identity};
#[cfg(unix)]
pub use state::{keep_state, put_state_back, Dir, STATE_FILES};
#[cfg(unix)]
pub use swap::{app_of, discard, installed_app, swap, swap_back, unpack};

#[cfg(unix)]
use crate::daemon::kyra_home;
use anyhow::{ensure, Context, Result};
#[cfg(unix)]
use std::fs::{self, DirBuilder};
use std::io::Read;
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::Path;
#[cfg(unix)]
use std::path::PathBuf;
use std::time::Duration;

pub const MANIFEST_URL: &str =
    "https://github.com/eduardoagreda/kyra-desktop/releases/latest/download/update.json";

/// GitHub's list of releases, the newest first: the latest release is never a pre-release.
pub const PRERELEASES_URL: &str =
    "https://api.github.com/repos/eduardoagreda/kyra-desktop/releases?per_page=100";

/// The one address that may be asked without TLS: a server of the tests, on this machine.
const LOCAL_TEST_SERVER: &str = "http://127.0.0.1:";
const USER_AGENT: &str = "kyra-desktop";
pub const TIMEOUT: Duration = Duration::from_secs(10);
const MIB: u64 = 1024 * 1024;
/// scripts/update-manifest.sh reads this line: its value stays written in numbers.
const MAX_BODY: u64 = 1024 * 1024;
/// A hundred releases with their texts and files.
const MAX_LIST: u64 = 4 * MIB;

/// Where an update keeps what it needs while it lasts: the person's alone, made when it is missing.
#[cfg(unix)]
pub fn update_dir() -> Result<PathBuf, UpdateError> {
    let home = kyra_home().map_err(|error| UpdateError::Swap(format!("{error:#}")))?;
    update_dir_in(&home)
}

/// `update_dir` of the Kyra folder `home`.
#[cfg(unix)]
pub fn update_dir_in(home: &Path) -> Result<PathBuf, UpdateError> {
    let folder = home.join(UPDATE);
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&folder)
        .and_then(|()| fs::set_permissions(&folder, fs::Permissions::from_mode(0o700)))
        .map_err(|error| UpdateError::Swap(format!("cannot make {}: {error}", folder.display())))?;
    Ok(folder)
}

#[cfg(unix)]
const UPDATE: &str = "update";
/// Where dpkg lists the files of each installed package.
const DPKG_INFO: &str = "/var/lib/dpkg/info";
/// In `update_dir`, while an update is not settled: what it replaced is still needed.
#[cfg(unix)]
const PENDING: &str = "pending.json";

/// What the release at `url` offers this build. With the check off (`enabled`) and no `force` nothing is
/// asked. A failure always says why: who asked decides whether the person hears it.
pub fn check(
    url: &str,
    enabled: bool,
    force: bool,
    current: &str,
) -> Result<Option<Offer>, String> {
    check_within(TIMEOUT, url, enabled, force, current)
}

/// `check`, giving up on the release after `timeout`.
pub fn check_within(
    timeout: Duration,
    url: &str,
    enabled: bool,
    force: bool,
    current: &str,
) -> Result<Option<Offer>, String> {
    if !enabled && !force {
        return Ok(None);
    }
    let manifest = fetch(url, timeout).map_err(|error| format!("{error:#}"))?;
    Ok(offer(&manifest, current, by_hand()))
}

/// The newest pre-release of the list at `url`, or `stable`, what the latest release offers, when it is as new or
/// Kyra can install it. A list that cannot be read is a failure only with no `stable` to offer.
pub fn or_prerelease(
    url: &str,
    stable: Option<Offer>,
    current: &str,
) -> Result<Option<Offer>, String> {
    if stable.as_ref().is_some_and(|offer| offer.can_install) {
        return Ok(stable);
    }
    let newest = get(url, TIMEOUT, MAX_LIST).and_then(|body| manifest::newest_prerelease(&body));
    match newest {
        Ok(Some(newest)) => Ok(manifest::offer_prerelease(
            newest,
            stable,
            current,
            by_hand(),
        )),
        Ok(None) => Ok(stable),
        Err(error) if stable.is_some() => {
            eprintln!("kyra: the pre-releases could not be read: {error:#}");
            Ok(stable)
        }
        Err(error) => Err(format!("{error:#}")),
    }
}

/// Whether the person gets a new version from the page of the release: a Kyra installed from its `.deb`, or one on
/// Windows, where Kyra cannot install one yet.
fn by_hand() -> bool {
    cfg!(windows)
        || cfg!(target_os = "linux")
            && std::env::current_exe()
                .is_ok_and(|program| manifest::from_deb(Path::new(DPKG_INFO), &program))
}

/// What asks for `url`, giving up on the whole request after `timeout`. Connecting is given up after
/// [`TIMEOUT`] at the latest, so that a long download does not wait that long for a server that is not there.
fn agent(url: &str, timeout: Duration) -> ureq::Agent {
    let local = url.starts_with(LOCAL_TEST_SERVER);
    let mut config = ureq::Agent::config_builder()
        .https_only(!local)
        .timeout_connect(Some(TIMEOUT))
        .timeout_global(Some(timeout))
        .user_agent(USER_AGENT);
    if local {
        config = config.proxy(None);
    }
    config.build().into()
}

fn fetch(url: &str, timeout: Duration) -> Result<Manifest> {
    parse(&get(url, timeout, MAX_BODY)?)
}

/// One GET of `max` bytes at most; a redirect is followed only to https. A proxy of the environment is used, except to the server of
/// the tests, which is on this machine.
fn get(url: &str, timeout: Duration, max: u64) -> Result<Vec<u8>> {
    let response = agent(url, timeout)
        .get(url)
        .call()
        .context("the latest release could not be asked for")?;
    let mut body = Vec::new();
    response
        .into_body()
        .into_reader()
        .take(max + 1)
        .read_to_end(&mut body)
        .context("the answer of the latest release was cut short")?;
    ensure!(
        body.len() as u64 <= max,
        "the answer of the latest release is over {} MiB",
        max / MIB
    );
    Ok(body)
}

/// Whether this build can install an update, or only say that there is one.
pub const CAN_INSTALL: bool = cfg!(all(target_os = "macos", target_arch = "aarch64"));

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connecting_has_the_short_limit_however_long_the_request_may_take() {
        let long = Duration::from_secs(600);
        let timeouts = agent(MANIFEST_URL, long).config().timeouts();
        assert_eq!(timeouts.connect, Some(TIMEOUT));
        assert_eq!(timeouts.global, Some(long));
    }
}

//! Kyra's own updates. Asking for the latest release is the only request the app makes to the network.

pub mod download;
mod error;
mod first_open;
pub mod manifest;
pub mod own_identity;
pub mod sign;
pub mod state;
pub mod swap;

pub use download::{
    download, download_version, download_with, Package, Progress, Source, Step, MAX_PACKAGE_BYTES,
    PROJECT_KEY, RELEASES,
};
pub use error::UpdateError;
pub use first_open::{
    apply, install, opened, recover, Apply, Install, Opened, Pending, Undone, Watcher,
};
pub use manifest::{is_release_version, offer, parse, Manifest, Note, Offer};
pub use own_identity::{own_identity, signing_dir, OwnIdentity};
pub use sign::{installed_identity, next_identity, sign, Identity};
pub use state::{keep_state, put_state_back, Dir, STATE_FILES};
pub use swap::{app_of, discard, installed_app, swap, swap_back, unpack};

use crate::daemon::kyra_home;
use anyhow::{ensure, Context, Result};
use std::fs::{self, DirBuilder};
use std::io::Read;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const MANIFEST_URL: &str =
    "https://github.com/eduardoagreda/kyra-desktop/releases/latest/download/update.json";

/// The one address that may be asked without TLS: a server of the tests, on this machine.
const LOCAL_TEST_SERVER: &str = "http://127.0.0.1:";
const USER_AGENT: &str = "kyra-desktop";
pub const TIMEOUT: Duration = Duration::from_secs(10);
const MAX_BODY: u64 = 1024 * 1024;

/// Where an update keeps what it needs while it lasts: the person's alone, made when it is missing.
pub fn update_dir() -> Result<PathBuf, UpdateError> {
    let home = kyra_home().map_err(|error| UpdateError::Swap(format!("{error:#}")))?;
    update_dir_in(&home)
}

/// `update_dir` of the Kyra folder `home`.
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

const UPDATE: &str = "update";
/// In `update_dir`, while an update is not settled: what it replaced is still needed.
const PENDING: &str = "pending.json";

/// What the release at `url` offers this build. With the check off (`enabled`) and no `force` nothing is
/// asked. A failure always says why: who asked decides whether the person hears it. `running_service` is
/// called only once there is a release to compare it with.
pub fn check(
    url: &str,
    enabled: bool,
    force: bool,
    current: &str,
    running_service: impl FnOnce() -> u32,
) -> Result<Option<Offer>, String> {
    check_within(TIMEOUT, url, enabled, force, current, running_service)
}

/// `check`, giving up on the release after `timeout`.
pub fn check_within(
    timeout: Duration,
    url: &str,
    enabled: bool,
    force: bool,
    current: &str,
    running_service: impl FnOnce() -> u32,
) -> Result<Option<Offer>, String> {
    if !enabled && !force {
        return Ok(None);
    }
    let manifest = fetch(url, timeout).map_err(|error| format!("{error:#}"))?;
    Ok(offer(&manifest, current, running_service()))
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

/// One GET; a redirect is followed only to https. A proxy of the environment is used, except to the server of
/// the tests, which is on this machine.
fn fetch(url: &str, timeout: Duration) -> Result<Manifest> {
    let response = agent(url, timeout)
        .get(url)
        .call()
        .context("the latest release could not be asked for")?;
    let mut body = Vec::new();
    response
        .into_body()
        .into_reader()
        .take(MAX_BODY + 1)
        .read_to_end(&mut body)
        .context("the answer of the latest release was cut short")?;
    ensure!(
        body.len() as u64 <= MAX_BODY,
        "the answer of the latest release is over 1 MiB"
    );
    parse(&body)
}

/// Whether this build can install an update, or only say that there is one.
pub const CAN_INSTALL: bool = cfg!(all(target_os = "macos", target_arch = "aarch64"));

/// Whether a release with session service `service` restarts the one that says `running`. A service that
/// cannot be reached is told as 0, which no release carries, so it is restarted.
pub fn restarts_service(service: u32, running: u32) -> bool {
    service != running
}

#[cfg(test)]
mod tests {
    #[test]
    fn installing_restarts_the_service_only_for_another_version_of_it() {
        assert!(!super::restarts_service(3, 3));
        assert!(super::restarts_service(3, 2));
        assert!(super::restarts_service(2, 3));
        // One that cannot be reached is told as 0.
        assert!(super::restarts_service(3, 0));
    }

    use super::*;

    #[test]
    fn connecting_has_the_short_limit_however_long_the_request_may_take() {
        let long = Duration::from_secs(600);
        let timeouts = agent(MANIFEST_URL, long).config().timeouts();
        assert_eq!(timeouts.connect, Some(TIMEOUT));
        assert_eq!(timeouts.global, Some(long));
    }
}

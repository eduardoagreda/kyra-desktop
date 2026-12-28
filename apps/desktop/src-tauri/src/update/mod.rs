//! Kyra's own updates. Asking for the latest release is the only request the app makes to the network.

pub mod manifest;

pub use manifest::{offer, parse, Manifest, Note, Offer};

use anyhow::{ensure, Context, Result};
use std::io::Read;
use std::time::Duration;

pub const MANIFEST_URL: &str =
    "https://github.com/eduardoagreda/kyra-desktop/releases/latest/download/update.json";

/// The one address that may be asked without TLS: a server of the tests, on this machine.
const LOCAL_TEST_SERVER: &str = "http://127.0.0.1:";
const USER_AGENT: &str = "kyra-desktop";
const TIMEOUT: Duration = Duration::from_secs(10);
const MAX_BODY: u64 = 1024 * 1024;

/// What the release at `url` offers this build. With the check off (`enabled`) and no `force` nothing is
/// asked. A failure is silent unless `force` says the person asked. `running_service` is called only once
/// there is a release to compare it with.
pub fn check(
    url: &str,
    enabled: bool,
    force: bool,
    current: &str,
    running_service: impl FnOnce() -> u32,
) -> Result<Option<Offer>, String> {
    if !enabled && !force {
        return Ok(None);
    }
    match fetch(url) {
        Ok(manifest) => Ok(offer(&manifest, current, running_service())),
        Err(error) if force => Err(format!("{error:#}")),
        Err(_) => Ok(None),
    }
}

/// One GET; a redirect is followed only to https. A proxy of the environment is used, except to the server of
/// the tests, which is on this machine.
fn fetch(url: &str) -> Result<Manifest> {
    let local = url.starts_with(LOCAL_TEST_SERVER);
    let mut config = ureq::Agent::config_builder()
        .https_only(!local)
        .timeout_global(Some(TIMEOUT))
        .user_agent(USER_AGENT);
    if local {
        config = config.proxy(None);
    }
    let agent: ureq::Agent = config.build().into();
    let response = agent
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

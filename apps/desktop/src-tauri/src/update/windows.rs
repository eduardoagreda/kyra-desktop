//! What the commands of an update ask for, on Windows, where Kyra does not install one yet: a new version is told
//! and the page of its release is opened, as for a `.deb`. Every step of installing is refused.

use super::UpdateError;
use std::path::{Path, PathBuf};

pub const RELEASES: &str = "https://github.com/eduardoagreda/kyra-desktop/releases/download";
/// No package is checked here, so no key is carried.
pub const PROJECT_KEY: Option<&str> = None;
pub const MAX_PACKAGE_BYTES: u64 = 0;

#[derive(Debug, Clone, Copy, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Step {
    Download,
    Check,
    Sign,
    Install,
}

#[derive(Debug, Clone, Copy, serde::Serialize)]
pub struct Progress {
    pub step: Step,
    pub done: u64,
    pub total: u64,
}

pub struct Source<'a> {
    pub releases: &'a str,
    pub key: Option<&'a str>,
    pub current: &'a str,
    pub folder: &'a Path,
    pub max_bytes: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Package {
    pub version: String,
    pub path: PathBuf,
    pub service: u32,
    pub signature: String,
}

impl Package {
    pub fn verify(&self, _key: Option<&str>) -> Result<(), UpdateError> {
        Err(refused())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Undone {
    pub version: String,
    pub reason: String,
}

#[derive(Debug, Default)]
pub struct Opened {
    pub undone: Option<Undone>,
    pub restart_service: bool,
}

#[derive(Debug, Default)]
pub struct Watcher {}

pub struct MakeReady<'a> {
    pub package: &'a Path,
    pub installed: &'a Path,
    pub home: &'a Path,
    pub signing: &'a Path,
    pub from: &'a str,
    pub to: &'a str,
}

pub struct InstallReady<'a> {
    pub installed: &'a Path,
    pub config: &'a Path,
    pub home: &'a Path,
    pub current: &'a str,
    pub old_pid: u32,
    pub watcher: &'a Watcher,
    pub at_opening: bool,
}

/// The download of `offer` is its page, never a package.
pub fn download_version(
    _version: &str,
    _from: &Source<'_>,
    _on: impl FnMut(Progress),
) -> Result<Package, UpdateError> {
    Err(refused())
}

pub fn make_ready(_update: &MakeReady<'_>, _on: impl FnMut(Progress)) -> Result<(), UpdateError> {
    Err(refused())
}

pub fn install_ready(_update: &InstallReady<'_>) -> Result<bool, UpdateError> {
    Err(refused())
}

/// Nothing was installed, so nothing is left unfinished.
pub fn recover(_config: &Path, _home: &Path, _current: &str) -> Result<(), UpdateError> {
    Ok(())
}

pub fn opened(
    _config: &Path,
    _home: &Path,
    _current: &str,
    _watcher: &Watcher,
) -> Result<Opened, UpdateError> {
    Ok(Opened::default())
}

pub fn installed_app() -> Result<PathBuf, UpdateError> {
    Err(refused())
}

pub fn update_dir() -> Result<PathBuf, UpdateError> {
    Err(refused())
}

pub fn signing_dir() -> Result<PathBuf, UpdateError> {
    Err(refused())
}

pub fn next_identity(_app: &Path, _own: &Path) -> Result<&'static str, UpdateError> {
    Err(refused())
}

fn refused() -> UpdateError {
    UpdateError::Swap("Kyra cannot install an update on Windows yet".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update::{offer, parse, Offer, CAN_INSTALL};

    #[test]
    fn a_new_version_is_told_with_the_page_of_its_release_and_not_installed() {
        let manifest = parse(
            br#"{"version":"9.0.0","notes":[],"package":"Kyra.tar.gz","signature":"s","service":1}"#,
        )
        .expect("a manifest");
        let offer: Offer = offer(&manifest, "1.0.0", super::super::by_hand()).expect("newer");
        assert!(!CAN_INSTALL && !offer.can_install);
        let page = offer.download.expect("a page");
        assert!(page.ends_with("/releases/tag/v9.0.0"), "{page}");
        assert!(matches!(installed_app(), Err(UpdateError::Swap(_))));
        assert!(matches!(update_dir(), Err(UpdateError::Swap(_))));
    }
}

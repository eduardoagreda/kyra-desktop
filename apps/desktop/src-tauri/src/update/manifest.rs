//! `update.json`, what a release says about itself (see `scripts/update-manifest.sh`), and what of it is
//! offered. None of it is signed, so it is read as untrusted text.

use anyhow::{ensure, Context, Result};
use semver::Version;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;

/// Far beyond any real release: a longer field, or more notes, is damage or abuse.
const MAX_VERSION: usize = 64;
const MAX_PACKAGE: usize = 255;
const MAX_SIGNATURE: usize = 4096;
const MAX_NOTES: usize = 1000;
const MAX_NOTE: usize = 64 * 1024;

/// Whether this build can install an update, or only say that there is one.
pub const CAN_INSTALL: bool = cfg!(all(target_os = "macos", target_arch = "aarch64"));

/// Whether a release with session service `service` restarts the one that says `running`.
pub fn restarts_service(service: u32, running: u32) -> bool {
    service != running
}

#[derive(Deserialize, Debug, Clone, PartialEq)]
pub struct Manifest {
    pub version: String,
    /// The version of the session service the release carries.
    pub service: u32,
    pub package: String,
    pub signature: String,
    pub notes: Vec<Note>,
}

/// What one version brought, in each language of the interface.
#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
pub struct Note {
    pub version: String,
    pub en: String,
    pub es: String,
}

/// A newer version, as the interface shows it.
#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Offer {
    pub version: String,
    pub current: String,
    /// Of every version after `current` up to `version`, newest first.
    pub notes: Vec<Note>,
    pub restarts_service: bool,
    /// Whether this build can install it, or only say that it exists.
    pub can_install: bool,
}

/// Whether `text` is a version a release may carry.
pub fn is_release_version(text: &str) -> bool {
    version(text).is_ok()
}

fn version(text: &str) -> Result<Version> {
    ensure!(text.len() <= MAX_VERSION, "a version is too long");
    Version::parse(text).context("a version is not semver")
}

pub fn parse(body: &[u8]) -> Result<Manifest> {
    let manifest: Manifest = serde_json::from_slice(body).context("not an update manifest")?;
    version(&manifest.version)?;
    ensure!(
        manifest.package.len() <= MAX_PACKAGE,
        "the package's name is too long"
    );
    ensure!(
        manifest.signature.len() <= MAX_SIGNATURE,
        "the signature is too long"
    );
    ensure!(
        manifest.notes.len() <= MAX_NOTES,
        "there are too many notes"
    );
    for note in &manifest.notes {
        version(&note.version)?;
        ensure!(
            note.en.len() <= MAX_NOTE && note.es.len() <= MAX_NOTE,
            "a note is too long"
        );
    }
    Ok(manifest)
}

/// What `manifest` offers a Kyra of version `current` whose session service says `running_service`; none
/// unless its version is newer.
pub fn offer(manifest: &Manifest, current: &str, running_service: u32) -> Option<Offer> {
    let installed = version(current).ok()?;
    let latest = version(&manifest.version).ok()?;
    let newer = |a: &Version, b: &Version| a.cmp_precedence(b) == Ordering::Greater;
    if !newer(&latest, &installed) {
        return None;
    }
    let mut notes: Vec<(Version, &Note)> = manifest
        .notes
        .iter()
        .filter_map(|note| Some((version(&note.version).ok()?, note)))
        .filter(|(of, _)| newer(of, &installed) && !newer(of, &latest))
        .collect();
    // A version written twice is damage: the sort keeps the order of equals, so its first note stays.
    notes.sort_by(|(a, _), (b, _)| b.cmp_precedence(a));
    notes.dedup_by(|(later, _), (first, _)| later.cmp_precedence(first) == Ordering::Equal);
    Some(Offer {
        version: manifest.version.clone(),
        current: current.to_owned(),
        notes: notes.into_iter().map(|(_, note)| note.clone()).collect(),
        restarts_service: restarts_service(manifest.service, running_service),
        can_install: CAN_INSTALL,
    })
}

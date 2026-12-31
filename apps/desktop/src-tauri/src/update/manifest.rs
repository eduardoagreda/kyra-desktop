//! `update.json`, what a release says about itself (see `scripts/update-manifest.sh`), and what of it is
//! offered. None of it is signed, so it is read as untrusted text.

use anyhow::{ensure, Context, Result};
use semver::Version;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::fs;
use std::path::Path;

use super::CAN_INSTALL;

/// Far beyond any real release: a longer field, or more notes, is damage or abuse.
const MAX_VERSION: usize = 64;
const MAX_PACKAGE: usize = 255;
const MAX_SIGNATURE: usize = 4096;
const MAX_NOTES: usize = 1000;
const MAX_NOTE: usize = 64 * 1024;

/// The name of the `.deb` package, which dpkg names its list of files after.
const DEB: &str = "kyra";
/// The page of a release is `<RELEASE_PAGES>/v<version>`.
const RELEASE_PAGES: &str = "https://github.com/eduardoagreda/kyra-desktop/releases/tag";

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
    /// Whether this build can install it, or only say that it exists.
    pub can_install: bool,
    /// The page to download it from, for a Kyra of a `.deb` or on Windows, which install nothing themselves.
    pub download: Option<String>,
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

/// The page of the release of `version`, which was checked to be semver: all it may hold that an address
/// reads another way is `+`.
fn release_page(version: &str) -> String {
    format!("{RELEASE_PAGES}/v{}", version.replace('+', "%2B"))
}

/// Whether `program`, the one that runs, is a file of Kyra's `.deb`: dpkg, whose lists of installed files are in
/// `info`, names it in `kyra.list`, or `kyra:<arch>.list`.
pub(super) fn from_deb(info: &Path, program: &Path) -> bool {
    let Ok(entries) = fs::read_dir(info) else {
        return false;
    };
    // Linux answers this for a program whose file was replaced while it ran, as an upgrade does.
    let program = program
        .to_str()
        .and_then(|path| path.strip_suffix(" (deleted)"))
        .map_or(program, Path::new);
    entries.flatten().any(|entry| {
        let name = entry.file_name();
        name.to_str()
            .and_then(|name| name.strip_suffix(".list"))
            .is_some_and(|name| name.split_once(':').map_or(name, |(of, _)| of) == DEB)
            && fs::read_to_string(entry.path())
                .is_ok_and(|files| files.lines().any(|file| Path::new(file) == program))
    })
}

fn download_page(version: &str, from_deb: bool, can_install: bool) -> Option<String> {
    (from_deb && !can_install).then(|| release_page(version))
}

/// What `manifest` offers a Kyra of version `current`; none unless its version is newer. `from_deb` says
/// whether this Kyra was installed from its `.deb`.
pub fn offer(manifest: &Manifest, current: &str, from_deb: bool) -> Option<Offer> {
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
        can_install: CAN_INSTALL,
        download: download_page(&manifest.version, from_deb, CAN_INSTALL),
    })
}

/// A release, as GitHub lists it.
#[derive(Deserialize)]
struct Listed {
    tag_name: String,
    prerelease: bool,
    #[serde(default)]
    draft: bool,
    body: Option<String>,
}

/// The newest pre-release of GitHub's list of releases, with its text, which has one language.
pub(super) fn newest_prerelease(body: &[u8]) -> Result<Option<Note>> {
    let list: Vec<Listed> = serde_json::from_slice(body).context("not a list of releases")?;
    let newest = list
        .into_iter()
        .filter(|release| release.prerelease && !release.draft)
        .filter_map(|release| {
            let number = version(release.tag_name.strip_prefix('v')?).ok()?;
            (!number.pre.is_empty()).then_some((number, release.body))
        })
        .max_by(|(a, _), (b, _)| a.cmp_precedence(b));
    Ok(newest.map(|(number, text)| {
        let text = text
            .filter(|text| text.len() <= MAX_NOTE)
            .unwrap_or_default();
        Note {
            version: number.to_string(),
            en: text.clone(),
            es: text,
        }
    }))
}

/// `prerelease` when it is newer than `current` and than what `stable` offers, else `stable`. Kyra installs no
/// pre-release: they carry no signed package.
pub(super) fn offer_prerelease(
    prerelease: Note,
    stable: Option<Offer>,
    current: &str,
    from_deb: bool,
) -> Option<Offer> {
    let over = stable.as_ref().map_or(current, |offer| &offer.version);
    let (Ok(number), Ok(over)) = (version(&prerelease.version), version(over)) else {
        return stable;
    };
    if number.cmp_precedence(&over) != Ordering::Greater {
        return stable;
    }
    let version = prerelease.version.clone();
    let mut notes = vec![prerelease];
    notes.extend(stable.into_iter().flat_map(|offer| offer.notes));
    Some(Offer {
        download: download_page(&version, from_deb, false),
        version,
        current: current.to_owned(),
        notes,
        can_install: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "https://github.com/eduardoagreda/kyra-desktop/releases/tag/v0.7.0";

    #[test]
    fn the_page_of_a_release_is_made_from_its_version() {
        assert_eq!(release_page("0.7.0"), PAGE);
        // A `+` can be read as a space in an address.
        assert!(release_page("0.7.0+2").ends_with("/v0.7.0%2B2"));
    }

    #[cfg(unix)]
    #[test]
    fn a_kyra_came_from_a_deb_when_dpkg_lists_the_program_that_runs() {
        const FILES: &str = "/.\n/usr\n/usr/bin\n/usr/bin/kyra-desktop\n/usr/bin/kyra-sessiond\n";
        let asked = |list: &str, program: &str| {
            let info = tempfile::tempdir().expect("folder");
            std::fs::write(info.path().join(list), FILES).expect("written");
            from_deb(info.path(), Path::new(program))
        };
        let installed = "/usr/bin/kyra-desktop";
        assert!(asked("kyra.list", installed));
        assert!(asked("kyra:arm64.list", installed));
        // Upgraded while it was open: the program that runs is no longer the one on disk.
        assert!(asked("kyra.list", "/usr/bin/kyra-desktop (deleted)"));
        assert!(!asked(
            "kyra.list",
            "/home/a/kyra/target/release/kyra-desktop"
        ));
        assert!(!asked("kyra-tools.list", installed));
        assert!(!asked("kyra.md5sums", installed));
        let info = tempfile::tempdir().expect("folder");
        assert!(!from_deb(&info.path().join("none"), Path::new(installed)));
    }

    #[test]
    fn only_a_deb_that_cannot_install_is_offered_the_page() {
        assert_eq!(download_page("0.7.0", true, false).as_deref(), Some(PAGE));
        assert_eq!(download_page("0.7.0", false, false), None);
        assert_eq!(download_page("0.7.0", true, true), None);
        assert_eq!(download_page("0.7.0", false, true), None);
    }

    #[test]
    fn an_offer_carries_the_page_of_its_version_when_it_came_from_a_deb() {
        let manifest = Manifest {
            version: "0.7.0".into(),
            service: 1,
            package: "package".into(),
            signature: String::new(),
            notes: vec![],
        };
        let offered = |deb| offer(&manifest, "0.6.0", deb).expect("an offer").download;
        assert_eq!(offered(true).as_deref(), (!CAN_INSTALL).then_some(PAGE));
        assert_eq!(offered(false), None);
    }
}

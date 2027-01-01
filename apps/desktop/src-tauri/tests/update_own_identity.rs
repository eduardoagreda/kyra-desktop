//! Kyra's own signing identity, made in a scratch folder: no keychain of the person's is changed.
#![cfg(unix)]
#![cfg(target_os = "macos")]

use kyra_desktop_lib::update::{own_identity, UpdateError};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

/// The keychains macOS searches and the default one, as `security` says them.
fn keychains() -> Vec<u8> {
    ["list-keychains", "default-keychain"]
        .iter()
        .flat_map(|what| {
            let output = Command::new("/usr/bin/security")
                .arg(what)
                .output()
                .expect("security");
            assert!(output.status.success());
            output.stdout
        })
        .collect()
}

/// What the folder holds, but for the lock files `security` leaves beside a keychain.
fn files(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .expect("the folder")
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .into_string()
                .expect("name")
        })
        .filter(|name| !name.starts_with(".fl"))
        .collect();
    names.sort();
    names
}

fn mode(path: &Path) -> u32 {
    fs::metadata(path).expect("metadata").permissions().mode() & 0o777
}

const MADE: [&str; 3] = ["certificate.pem", "password", "signing.keychain-db"];

#[test]
fn it_is_made_once_with_its_password_for_the_person_alone_and_outside_the_search_list() {
    let before = keychains();
    let scratch = tempfile::tempdir().expect("scratch");
    let dir = scratch.path().join("signing");

    let first = own_identity(&dir).expect("made");

    assert!(first.made_now);
    assert_eq!(first.keychain, dir.join("signing.keychain-db"));
    assert_eq!(first.sha1.len(), 40);
    assert!(first.sha1.chars().all(|c| c.is_ascii_hexdigit()));
    assert_eq!(files(&dir), MADE);
    assert_eq!(mode(&dir), 0o700);
    assert_eq!(mode(&dir.join("password")), 0o600);
    let password = fs::read_to_string(dir.join("password")).expect("password");
    assert_eq!(password.len(), 64);
    assert!(password.chars().all(|c| c.is_ascii_hexdigit()));

    let certificate = Command::new("/usr/bin/openssl")
        .args(["x509", "-noout", "-subject", "-text", "-in"])
        .arg(dir.join("certificate.pem"))
        .output()
        .expect("openssl");
    let text = String::from_utf8_lossy(&certificate.stdout);
    for expected in [
        "CN=Kyra Local Signing",
        "Public-Key: (2048 bit)",
        "Digital Signature",
        "Code Signing",
    ] {
        assert!(text.contains(expected), "{expected} in {text}");
    }
    // Twenty years, give or take the leap days.
    let lasts = Command::new("/usr/bin/openssl")
        .args(["x509", "-noout", "-checkend", "629000000", "-in"])
        .arg(dir.join("certificate.pem"))
        .status()
        .expect("openssl");
    assert!(lasts.success());

    let again = own_identity(&dir).expect("read");
    assert!(!again.made_now);
    assert_eq!(again.sha1, first.sha1);
    assert_eq!(
        fs::read_to_string(dir.join("password")).expect("password"),
        password
    );
    assert_eq!(keychains(), before);
}

#[test]
fn a_missing_piece_makes_a_new_one() {
    let before = keychains();
    let scratch = tempfile::tempdir().expect("scratch");
    let dir = scratch.path().join("signing");
    let mut last = own_identity(&dir).expect("made").sha1;

    for piece in MADE {
        fs::remove_file(dir.join(piece)).expect("remove");
        let remade = own_identity(&dir).unwrap_or_else(|error| panic!("without {piece}: {error}"));
        assert!(remade.made_now, "without {piece}");
        assert_ne!(remade.sha1, last, "without {piece}");
        assert_eq!(files(&dir), MADE, "without {piece}");
        last = remade.sha1;
    }
    assert_eq!(keychains(), before);
}

/// A certificate that was valid for one day of 2020. Its key was thrown away.
const EXPIRED: &str = "-----BEGIN CERTIFICATE-----
MIIBbjCCARSgAwIBAgIUNFddoHMPSlzPR1dgFbwSmlqnbckwCgYIKoZIzj0EAwIw
HTEbMBkGA1UEAwwSS3lyYSBMb2NhbCBTaWduaW5nMB4XDTIwMDEwMTAwMDAwMFoX
DTIwMDEwMjAwMDAwMFowHTEbMBkGA1UEAwwSS3lyYSBMb2NhbCBTaWduaW5nMFkw
EwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEP03tJmHM9nxTci6OvUtBKqX/OaIJwin0
pmNeut8p9I3vmuVFmx6P5QxWJTUDbidrCKSmcb7aALB8n6peG1V/n6MyMDAwHQYD
VR0OBBYEFC+/FXUGcgwdH9HxPQmWWNdV9EpUMA8GA1UdEwEB/wQFMAMBAf8wCgYI
KoZIzj0EAwIDSAAwRQIhAP/QV7W99LzllW3zf1kWgbdYVW0ov3xvmcqeS5PLxZZq
AiBZXkmdO39ltUjLrc5eZoPn/2Yf2yqKLLEQkGLjSJtiYg==
-----END CERTIFICATE-----
";

#[test]
fn an_expired_certificate_makes_a_new_one() {
    let scratch = tempfile::tempdir().expect("scratch");
    let dir = scratch.path().join("signing");
    let first = own_identity(&dir).expect("made");
    fs::write(dir.join("certificate.pem"), EXPIRED).expect("expired");

    let remade = own_identity(&dir).expect("remade");

    assert!(remade.made_now);
    assert_ne!(remade.sha1, first.sha1);
    assert_ne!(
        fs::read_to_string(dir.join("certificate.pem")).expect("certificate"),
        EXPIRED
    );
}

#[test]
fn a_failure_leaves_no_key_behind_and_does_not_say_the_password() {
    let before = keychains();
    let scratch = tempfile::tempdir().expect("scratch");
    let dir = scratch.path().join("signing");
    // The certificate is the last to be put in place: a folder there fails after the key was made.
    fs::create_dir_all(dir.join("certificate.pem/in-the-way")).expect("in the way");

    let error = own_identity(&dir).expect_err("it cannot be finished");

    assert!(matches!(error, UpdateError::Sign(_)), "{error:?}");
    assert_eq!(files(&dir), MADE);
    let password = fs::read_to_string(dir.join("password")).expect("password");
    assert!(!error.to_string().contains(&password));
    assert!(!format!("{error:?}").contains(&password));
    assert_eq!(keychains(), before);
}

#[test]
fn a_key_left_by_an_interrupted_make_is_removed() {
    let scratch = tempfile::tempdir().expect("scratch");
    let dir = scratch.path().join("signing");
    let made = own_identity(&dir).expect("made");
    fs::create_dir(dir.join("making")).expect("making");
    fs::write(dir.join("making/key.pem"), "left").expect("key");

    let read = own_identity(&dir).expect("read");

    assert!(!dir.join("making").exists());
    assert_eq!(read.sha1, made.sha1);
    assert!(!read.made_now);
}

#[test]
fn a_keychain_its_password_does_not_open_is_made_again() {
    let before = keychains();
    let scratch = tempfile::tempdir().expect("scratch");
    let dir = scratch.path().join("signing");
    let first = own_identity(&dir).expect("made");
    fs::write(dir.join("password"), "not the password").expect("password");

    let remade = own_identity(&dir).expect("remade");

    assert!(remade.made_now);
    assert_ne!(remade.sha1, first.sha1);
    assert_eq!(files(&dir), MADE);
    assert_ne!(
        fs::read_to_string(dir.join("password")).expect("password"),
        "not the password"
    );
    assert!(!own_identity(&dir).expect("read").made_now);
    assert_eq!(keychains(), before);
}

#[test]
fn a_certificate_whose_key_the_keychain_does_not_hold_is_made_again() {
    let scratch = tempfile::tempdir().expect("scratch");
    let dir = scratch.path().join("signing");
    let other = scratch.path().join("other");
    let first = own_identity(&dir).expect("made");
    let placed = own_identity(&other).expect("other");
    fs::copy(other.join("certificate.pem"), dir.join("certificate.pem")).expect("placed");

    let remade = own_identity(&dir).expect("remade");

    assert!(remade.made_now);
    assert_ne!(remade.sha1, first.sha1);
    assert_ne!(remade.sha1, placed.sha1);
    assert_eq!(files(&dir), MADE);
}

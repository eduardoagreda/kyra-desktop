//! A release's package, downloaded and checked. Every server here is a local one, and every key is made by the
//! test that uses it and lives only in memory.
#![cfg(unix)]

use base64::{engine::general_purpose::STANDARD, Engine};
use kyra_desktop_lib::update::{
    download, download_version, download_with, Manifest, Package, Progress, Source, Step,
    UpdateError, MAX_PACKAGE_BYTES, PROJECT_KEY,
};
use minisign::{KeyAlgorithm, KeyPair};
use serde_json::json;
use std::fs;
use std::io::{self, Cursor, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{channel, Receiver};
use std::thread;

const NAME: &str = "Kyra-1.1.0-macos-aarch64.app.tar.gz";

struct Key(KeyPair);

impl Key {
    fn new() -> Self {
        Self(KeyPair::generate_unencrypted_keypair(KeyAlgorithm::Ed25519).expect("a key pair"))
    }

    /// As the `.pub` file of `tauri signer generate` holds it: minisign's text, in base64.
    fn public(&self) -> String {
        STANDARD.encode(self.0.pk.to_box().expect("a box").into_string())
    }

    /// As `tauri signer sign --app-version` writes a `.sig`.
    fn sign(&self, data: &[u8], version: &str) -> String {
        self.sign_as(NAME, data, version)
    }

    fn sign_as(&self, name: &str, data: &[u8], version: &str) -> String {
        let comment = format!("timestamp:1\tfile:{name}\tversion:{version}");
        let signature = minisign::sign(
            Some(&self.0.pk),
            &self.0.sk,
            Cursor::new(data),
            Some(&comment),
            None,
        )
        .expect("signed");
        STANDARD.encode(signature.into_string())
    }
}

/// What a package holds: not compressible, and long enough to come in pieces.
fn content() -> Vec<u8> {
    (0..300_000u32).map(|i| (i * 31 % 251) as u8).collect()
}

fn manifest(version: &str, package: &str, signature: &str) -> Manifest {
    Manifest {
        version: version.into(),
        service: 7,
        package: package.into(),
        signature: signature.into(),
        notes: Vec::new(),
    }
}

/// Answers one connection per response, in order, and hands over each request's first line.
fn serve(responses: Vec<Vec<u8>>) -> (String, Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let url = format!("http://{}/releases", listener.local_addr().expect("addr"));
    let (heads, requests) = channel();
    thread::spawn(move || {
        for response in responses {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut head = Vec::new();
            let mut chunk = [0; 1024];
            while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                match stream.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => head.extend_from_slice(&chunk[..n]),
                }
            }
            let line = String::from_utf8_lossy(&head);
            let _ = heads.send(line.lines().next().unwrap_or_default().to_owned());
            // The client may hang up early, as it does on a package over its cap.
            let _ = stream.write_all(&response);
        }
    });
    (url, requests)
}

fn reply(length: usize, body: &[u8]) -> Vec<u8> {
    let mut response =
        format!("HTTP/1.1 200 OK\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n")
            .into_bytes();
    response.extend_from_slice(body);
    response
}

fn whole(body: &[u8]) -> Vec<u8> {
    reply(body.len(), body)
}

struct Folder(tempfile::TempDir);

impl Folder {
    fn new() -> Self {
        Self(tempfile::tempdir().expect("a folder"))
    }

    fn path(&self) -> &Path {
        self.0.path()
    }

    /// Every file there is under the folder of the update.
    fn files(&self) -> Vec<PathBuf> {
        fn walk(folder: &Path, found: &mut Vec<PathBuf>) {
            for entry in fs::read_dir(folder).expect("read") {
                let path = entry.expect("entry").path();
                if path.is_dir() {
                    walk(&path, found);
                } else {
                    found.push(path);
                }
            }
        }
        let mut found = Vec::new();
        walk(self.path(), &mut found);
        found
    }

    fn source<'a>(&'a self, releases: &'a str, key: &'a str) -> Source<'a> {
        Source {
            releases,
            key: Some(key),
            current: "1.0.0",
            folder: self.path(),
            max_bytes: MAX_PACKAGE_BYTES,
        }
    }
}

fn fail(result: Result<PathBuf, UpdateError>) -> UpdateError {
    result.expect_err("it was accepted")
}

#[test]
fn a_good_package_verifies_and_is_kept_with_what_it_reported() {
    let key = Key::new();
    let public = key.public();
    let data = content();
    let folder = Folder::new();
    let (url, requests) = serve(vec![whole(&data)]);
    let mut seen: Vec<Progress> = Vec::new();

    let path = download(
        &manifest("1.1.0", NAME, &key.sign(&data, "1.1.0")),
        &folder.source(&url, &public),
        |progress| seen.push(progress),
    )
    .expect("downloaded");

    assert_eq!(fs::read(&path).expect("the package"), data);
    assert_eq!(path.file_name().expect("a name"), NAME);
    assert_eq!(folder.files(), [path]);
    assert_eq!(
        requests.recv().expect("a request"),
        format!("GET /releases/v1.1.0/{NAME} HTTP/1.1")
    );
    let total = data.len() as u64;
    let downloads: Vec<_> = seen.iter().filter(|p| p.step == Step::Download).collect();
    assert!(downloads.windows(2).all(|two| two[0].done < two[1].done));
    assert_eq!(
        downloads.last().map(|p| (p.done, p.total)),
        Some((total, total))
    );
    assert_eq!(seen.last().map(|p| p.step), Some(Step::Check));
}

#[test]
fn a_package_that_does_not_verify_is_deleted() {
    let key = Key::new();
    let public = key.public();
    let data = content();
    let mut changed = data.clone();
    changed[1000] ^= 1;
    let good = key.sign(&data, "1.1.0");
    for (served, signature) in [
        // One byte changed.
        (changed, good.clone()),
        // Signed with another key.
        (data.clone(), Key::new().sign(&data, "1.1.0")),
        // The package of another version under this version's manifest.
        (data.clone(), key.sign(&data, "0.9.0")),
    ] {
        let folder = Folder::new();
        let (url, _requests) = serve(vec![whole(&served)]);
        let error = fail(download(
            &manifest("1.1.0", NAME, &signature),
            &folder.source(&url, &public),
            |_| {},
        ));
        assert!(matches!(error, UpdateError::NotVerified), "{error}");
        assert_eq!(folder.files(), Vec::<PathBuf>::new());
    }
}

/// Fails when anything connects: the listener is dropped only after the call.
fn asks_nothing(key: &Key, manifest: &Manifest, current: &str) -> UpdateError {
    // Answers 404 to whatever asks, so a request made by mistake fails at once.
    let (url, requests) = serve(vec![reply(0, b""), reply(0, b"")]);
    let key = key.public();
    let folder = Folder::new();
    let source = Source {
        current,
        ..folder.source(&url, &key)
    };
    let error = fail(download(manifest, &source, |_| {}));
    assert!(requests.try_recv().is_err(), "a request was made");
    assert_eq!(folder.files(), Vec::<PathBuf>::new());
    error
}

#[test]
fn a_package_that_is_not_a_bare_file_name_is_not_asked_for() {
    let key = Key::new();
    let signature = key.sign(b"x", "1.1.0");
    for name in ["../x", "a/b", "..", "", "x?y=1", "%2e%2e"] {
        let error = asks_nothing(&key, &manifest("1.1.0", name, &signature), "1.0.0");
        assert!(matches!(error, UpdateError::NotVerified), "{name}: {error}");
    }
}

#[test]
fn a_package_older_than_the_running_version_is_refused() {
    let key = Key::new();
    let signature = key.sign(b"x", "1.1.0");
    for current in ["1.1.0", "1.2.0"] {
        let error = asks_nothing(&key, &manifest("1.1.0", NAME, &signature), current);
        assert!(matches!(error, UpdateError::NotVerified), "{error}");
    }
}

#[test]
fn a_connection_cut_half_way_leaves_no_file() {
    let key = Key::new();
    let public = key.public();
    let data = content();
    let folder = Folder::new();
    let (url, _requests) = serve(vec![reply(data.len(), &data[..data.len() / 2])]);

    let error = fail(download(
        &manifest("1.1.0", NAME, &key.sign(&data, "1.1.0")),
        &folder.source(&url, &public),
        |_| {},
    ));

    assert!(matches!(error, UpdateError::Network(_)), "{error}");
    assert_eq!(folder.files(), Vec::<PathBuf>::new());
}

#[test]
fn a_package_over_the_cap_is_a_network_error_whether_or_not_it_says_its_length() {
    let key = Key::new();
    let public = key.public();
    let data = content();
    let unsized_reply = [
        b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n".as_slice(),
        &data,
    ]
    .concat();
    for response in [whole(&data), unsized_reply] {
        let folder = Folder::new();
        let (url, _requests) = serve(vec![response]);
        let source = Source {
            max_bytes: 1000,
            ..folder.source(&url, &public)
        };
        let error = fail(download(
            &manifest("1.1.0", NAME, &key.sign(&data, "1.1.0")),
            &source,
            |_| {},
        ));
        assert!(matches!(error, UpdateError::Network(_)), "{error}");
        assert_eq!(folder.files(), Vec::<PathBuf>::new());
    }
}

/// Writes into the file and then says the disk is full.
struct Full(fs::File, usize);

impl Write for Full {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.1 == 0 {
            return Err(io::Error::from(io::ErrorKind::StorageFull));
        }
        let some = bytes.len().min(self.1);
        self.1 -= some;
        self.0.write(&bytes[..some])
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

#[test]
fn a_full_disk_is_named_and_the_partial_file_is_removed() {
    let key = Key::new();
    let public = key.public();
    let data = content();
    let folder = Folder::new();
    let (url, _requests) = serve(vec![whole(&data)]);

    let error = fail(download_with(
        &manifest("1.1.0", NAME, &key.sign(&data, "1.1.0")),
        &folder.source(&url, &public),
        |path| Ok(Full(fs::File::create(path)?, 5000)),
        |_| {},
    ));

    assert!(
        matches!(&error, UpdateError::Swap(why) if why.contains("cannot write")),
        "{error}"
    );
    assert_eq!(folder.files(), Vec::<PathBuf>::new());
}

fn release(version: &str, signature: &str) -> Vec<u8> {
    let manifest = json!({
        "version": version,
        "service": 7,
        "package": NAME,
        "signature": signature,
        "notes": [],
    });
    whole(manifest.to_string().as_bytes())
}

#[test]
fn a_version_is_downloaded_as_its_own_release_describes_it() {
    let key = Key::new();
    let public = key.public();
    let data = content();
    let folder = Folder::new();
    let signature = key.sign(&data, "1.1.0");
    let (url, requests) = serve(vec![release("1.1.0", &signature), whole(&data)]);

    let package = download_version("1.1.0", &folder.source(&url, &public), |_| {}).expect("here");

    assert_eq!(
        package,
        Package {
            version: "1.1.0".into(),
            path: folder.files().remove(0),
            service: 7,
            signature: signature.clone(),
        }
    );
    assert_eq!(
        requests.recv().expect("a request"),
        "GET /releases/v1.1.0/update.json HTTP/1.1"
    );
}

#[test]
fn a_release_that_describes_another_version_is_refused() {
    let key = Key::new();
    let public = key.public();
    let folder = Folder::new();
    let (url, _requests) = serve(vec![release("1.2.0", &key.sign(b"x", "1.2.0"))]);
    let error =
        download_version("1.1.0", &folder.source(&url, &public), |_| {}).expect_err("accepted");
    assert!(matches!(error, UpdateError::NotVerified), "{error}");
    assert_eq!(folder.files(), Vec::<PathBuf>::new());
}

#[test]
fn a_build_with_no_key_and_a_version_that_is_none_ask_for_nothing() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    listener.set_nonblocking(true).expect("nonblocking");
    let url = format!("http://{}/releases", listener.local_addr().expect("addr"));
    let public = Key::new().public();
    let folder = Folder::new();
    let no_key = Source {
        key: None,
        ..folder.source(&url, &public)
    };
    let error = download_version("1.1.0", &no_key, |_| {}).expect_err("accepted");
    assert!(matches!(error, UpdateError::NoKey), "{error}");
    let error = download_version("1.1.0/../x", &folder.source(&url, &public), |_| {})
        .expect_err("accepted");
    assert!(matches!(error, UpdateError::NotVerified), "{error}");
    assert!(listener.accept().is_err(), "a request was made");
    assert_eq!(folder.files(), Vec::<PathBuf>::new());
}

#[test]
fn a_package_is_not_under_its_name_until_it_verified() {
    let key = Key::new();
    let public = key.public();
    let data = content();
    let folder = Folder::new();
    let (url, _requests) = serve(vec![whole(&data)]);
    let last = folder.path().join("download").join(NAME);
    let mut early = 0;

    let path = download(
        &manifest("1.1.0", NAME, &key.sign(&data, "1.1.0")),
        &folder.source(&url, &public),
        |_| early += u32::from(last.exists()),
    )
    .expect("downloaded");

    assert_eq!(early, 0, "bytes not verified yet were under the final name");
    assert_eq!(path, last);
    assert_eq!(folder.files(), [last]);
}

#[test]
fn a_download_that_fails_keeps_the_package_that_was_already_there() {
    let key = Key::new();
    let public = key.public();
    let data = content();
    let folder = Folder::new();
    let signed = manifest("1.1.0", NAME, &key.sign(&data, "1.1.0"));
    let (url, _requests) = serve(vec![whole(&data)]);
    let path = download(&signed, &folder.source(&url, &public), |_| {}).expect("downloaded");

    let (url, _requests) = serve(vec![
        b"HTTP/1.1 500 Oh\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec(),
        reply(data.len(), &data[..100]),
        whole(b"not it"),
    ]);
    // A newer one: the same one would not be asked for again.
    let newer = manifest(
        "1.2.0",
        "Kyra-1.2.0.app.tar.gz",
        &key.sign_as("Kyra-1.2.0.app.tar.gz", &data, "1.2.0"),
    );
    for expected in ["network", "network", "not verified"] {
        let error = fail(download(&newer, &folder.source(&url, &public), |_| {}));
        match expected {
            "network" => assert!(matches!(error, UpdateError::Network(_)), "{error}"),
            _ => assert!(matches!(error, UpdateError::NotVerified), "{error}"),
        }
        assert_eq!(folder.files(), std::slice::from_ref(&path));
        assert_eq!(fs::read(&path).expect("the package"), data);
    }
}

#[test]
fn a_package_replaces_what_an_earlier_or_a_killed_download_left() {
    let key = Key::new();
    let public = key.public();
    let data = content();
    let folder = Folder::new();
    let downloads = folder.path().join("download");
    fs::create_dir_all(&downloads).expect("the folder");
    fs::write(downloads.join("Kyra-1.0.5.app.tar.gz"), "earlier").expect("written");
    fs::write(downloads.join("~partial"), "killed").expect("written");
    let (url, _requests) = serve(vec![whole(&data)]);

    let path = download(
        &manifest("1.1.0", NAME, &key.sign(&data, "1.1.0")),
        &folder.source(&url, &public),
        |_| {},
    )
    .expect("downloaded");

    assert_eq!(folder.files(), [path]);
}

/// Says every byte was written, and puts other ones in the file.
struct Lying(fs::File);

impl Write for Lying {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.write_all(&vec![0; bytes.len()])?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

#[test]
fn what_is_verified_is_what_reached_the_disk() {
    let key = Key::new();
    let public = key.public();
    let data = content();
    let folder = Folder::new();
    let (url, _requests) = serve(vec![whole(&data)]);

    let error = fail(download_with(
        &manifest("1.1.0", NAME, &key.sign(&data, "1.1.0")),
        &folder.source(&url, &public),
        |path| Ok(Lying(fs::File::create(path)?)),
        |_| {},
    ));

    assert!(matches!(error, UpdateError::NotVerified), "{error}");
    assert_eq!(folder.files(), Vec::<PathBuf>::new());
}

#[test]
fn a_package_signed_under_another_file_name_is_refused() {
    let key = Key::new();
    let public = key.public();
    let data = content();
    let folder = Folder::new();
    let (url, _requests) = serve(vec![whole(&data)]);

    let error = fail(download(
        &manifest(
            "1.1.0",
            "Kyra-1.1.0-macos-x86_64.app.tar.gz",
            &key.sign(&data, "1.1.0"),
        ),
        &folder.source(&url, &public),
        |_| {},
    ));

    assert!(matches!(error, UpdateError::NotVerified), "{error}");
    assert_eq!(folder.files(), Vec::<PathBuf>::new());
}

/// Written by the release's signer, `tauri signer sign --app-version 1.1.0` (@tauri-apps/cli 2.13.1), over
/// `SIGNED_BY_TAURI`, with a key made for this and thrown away.
const TAURI_PUBLIC_KEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDVEMDE0QkFDMDEzNEI1RDgKUldUWXRUUUJyRXNCWGV2dVZKOWZSSjV3aE43RVM0b1M2Q0NZUHpMbEsyUjFRWDdHTjRkNnlQMHgK";
const TAURI_SIGNATURE: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRhdXJpIHNlY3JldCBrZXkKUlVUWXRUUUJyRXNCWFFYZ0xsQmhRL21iblAyeUpxd0dHWVhBcjFxTXVjMFlOZTM1N3VwRUdOb1RvZ2owSnMzSVlGSlBEdmxYTXpVSENQYkFCd3RyRFpmQ1JVaU5aT0hnbUFzPQp0cnVzdGVkIGNvbW1lbnQ6IHRpbWVzdGFtcDoxNzk4NDg3OTI4CWZpbGU6S3lyYS0xLjEuMC1tYWNvcy1hYXJjaDY0LmFwcC50YXIuZ3oJdmVyc2lvbjoxLjEuMAo0djZqM1dWT0ozbmYyOUM0ZEhHV3I0LytUVXBER2d6dkdVQWhCbDJkaHdSNlRDa0JlWCswTk1kalhUZ0NuTDJZSTBxdFU0cHJOeFIwQnVSR0Y2TFVEUT09Cg==";
const SIGNED_BY_TAURI: &[u8] = b"a package of a throwaway release\n";

#[test]
fn a_signature_written_by_the_release_signer_is_accepted() {
    let folder = Folder::new();
    let (url, _requests) = serve(vec![whole(SIGNED_BY_TAURI)]);

    let path = download(
        &manifest("1.1.0", NAME, TAURI_SIGNATURE),
        &folder.source(&url, TAURI_PUBLIC_KEY),
        |_| {},
    )
    .expect("accepted");

    assert_eq!(fs::read(path).expect("the package"), SIGNED_BY_TAURI);
}

/// A downloads folder holding the package of an earlier release.
fn with_an_earlier_package() -> (Folder, PathBuf) {
    let folder = Folder::new();
    let downloads = folder.path().join("download");
    fs::create_dir_all(&downloads).expect("the folder");
    let earlier = downloads.join("Kyra-1.0.5.app.tar.gz");
    fs::write(&earlier, "earlier").expect("written");
    (folder, earlier)
}

#[test]
fn a_package_that_cannot_take_its_name_leaves_the_earlier_one() {
    let key = Key::new();
    let public = key.public();
    let data = content();
    let (folder, earlier) = with_an_earlier_package();
    let (url, _requests) = serve(vec![whole(&data)]);
    // No disk takes a name this long.
    let name = "K".repeat(300);
    let signed = manifest("1.1.0", &name, &key.sign_as(&name, &data, "1.1.0"));

    let error = fail(download(&signed, &folder.source(&url, &public), |_| {}));

    assert!(matches!(error, UpdateError::Swap(_)), "{error}");
    assert_eq!(folder.files(), [earlier]);
}

#[test]
#[cfg_attr(
    not(target_os = "macos"),
    ignore = "locks a file with chflags, and an update is installed on macOS only"
)]
fn an_earlier_package_that_cannot_be_removed_does_not_lose_the_new_one() {
    let key = Key::new();
    let public = key.public();
    let data = content();
    let (folder, earlier) = with_an_earlier_package();
    let (url, _requests) = serve(vec![whole(&data)]);
    let chflags = |flag: &str| {
        Command::new("/usr/bin/chflags")
            .arg(flag)
            .arg(&earlier)
            .status()
            .is_ok_and(|status| status.success())
    };
    assert!(chflags("uchg"));

    let result = download(
        &manifest("1.1.0", NAME, &key.sign(&data, "1.1.0")),
        &folder.source(&url, &public),
        |_| {},
    );

    assert!(chflags("nouchg"));
    let path = result.expect("downloaded");
    assert_eq!(fs::read(path).expect("the package"), data);
    // A bundled app's error output is read by no one.
    let told = fs::read_to_string(folder.path().join("watch.log")).expect("the log");
    assert!(told.contains("cannot remove"), "{told}");
}

#[test]
fn folders_in_the_place_of_packages_are_removed() {
    let key = Key::new();
    let public = key.public();
    let data = content();
    let folder = Folder::new();
    let downloads = folder.path().join("download");
    for taken in ["left", NAME] {
        fs::create_dir_all(downloads.join(taken).join("inside")).expect("folders");
    }
    let (url, _requests) = serve(vec![whole(&data)]);

    let path = download(
        &manifest("1.1.0", NAME, &key.sign(&data, "1.1.0")),
        &folder.source(&url, &public),
        |_| {},
    )
    .expect("downloaded");

    assert_eq!(fs::read(&path).expect("the package"), data);
    let left: Vec<_> = fs::read_dir(downloads)
        .expect("the folder")
        .map(|entry| entry.expect("an entry").path())
        .collect();
    assert_eq!(left, [path]);
}

#[test]
fn a_new_package_is_kept_where_the_earlier_one_had_its_name_in_another_case() {
    let key = Key::new();
    let public = key.public();
    let data = content();
    let folder = Folder::new();
    let downloads = folder.path().join("download");
    fs::create_dir_all(&downloads).expect("the folder");
    fs::write(downloads.join(NAME.to_lowercase()), "earlier").expect("written");
    let (url, _requests) = serve(vec![whole(&data)]);

    let path = download(
        &manifest("1.1.0", NAME, &key.sign(&data, "1.1.0")),
        &folder.source(&url, &public),
        |_| {},
    )
    .expect("downloaded");

    assert_eq!(fs::read(path).expect("the package"), data);
    assert_eq!(folder.files().len(), 1);
}

#[test]
fn a_package_under_another_name_than_the_signed_one_does_not_verify_again() {
    let key = Key::new();
    let public = key.public();
    let data = content();
    let folder = Folder::new();
    let (url, _requests) = serve(vec![whole(&data)]);
    let signature = key.sign(&data, "1.1.0");
    let path = download(
        &manifest("1.1.0", NAME, &signature),
        &folder.source(&url, &public),
        |_| {},
    )
    .expect("downloaded");
    let mut package = Package {
        version: "1.1.0".into(),
        path: path.clone(),
        service: 7,
        signature,
    };
    package.verify(Some(&public)).expect("as it arrived");

    package.path = path.with_file_name("Kyra-other.app.tar.gz");
    fs::rename(&path, &package.path).expect("renamed");

    let error = package.verify(Some(&public)).expect_err("another name");
    assert!(matches!(error, UpdateError::NotVerified), "{error}");
}

#[test]
fn no_package_can_be_called_what_an_unverified_one_is() {
    let key = Key::new();
    let signature = key.sign_as("~partial", b"x", "1.1.0");

    let error = asks_nothing(&key, &manifest("1.1.0", "~partial", &signature), "1.0.0");

    assert!(matches!(error, UpdateError::NotVerified), "{error}");
}

#[test]
fn the_embedded_key_is_a_well_formed_minisign_public_key() {
    let parsed = |key: &str| {
        let text = String::from_utf8(STANDARD.decode(key.trim()).ok()?).ok()?;
        minisign_verify::PublicKey::decode(&text).ok()
    };
    let key = PROJECT_KEY.expect("this build carries a key").trim();

    assert!(
        parsed(key).is_some(),
        "update.pub does not hold a public key"
    );
    // What tells them apart: a damaged one does not parse.
    assert!(parsed(&key[..key.len() / 2]).is_none());
}

#[test]
fn the_build_carries_the_projects_key_and_refuses_what_another_one_signed() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    listener.set_nonblocking(true).expect("nonblocking");
    let url = format!("http://{}/releases", listener.local_addr().expect("addr"));
    let folder = Folder::new();
    let source = Source {
        key: PROJECT_KEY,
        ..folder.source(&url, "")
    };

    let signature = Key::new().sign(b"x", "1.1.0");
    let error = fail(download(
        &manifest("1.1.0", NAME, &signature),
        &source,
        |_| {},
    ));

    assert!(matches!(error, UpdateError::NotVerified), "{error}");
    assert!(listener.accept().is_err(), "a request was made");
}

/// `signature` with the bytes of its signature line changed: two of the algorithm, eight of the key's id, then
/// the signature itself.
fn patched(signature: &str, change: impl FnOnce(&mut Vec<u8>)) -> String {
    let text = String::from_utf8(STANDARD.decode(signature).expect("base64")).expect("text");
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let mut bytes = STANDARD.decode(&lines[1]).expect("base64");
    change(&mut bytes);
    lines[1] = STANDARD.encode(bytes);
    STANDARD.encode(lines.join("\n") + "\n")
}

#[test]
fn a_key_or_a_signature_that_cannot_check_the_package_asks_for_nothing() {
    let key = Key::new();
    let good = key.sign(b"x", "1.1.0");
    // A legacy signature is one over the file, not over its hash.
    let legacy = patched(&good, |bytes| bytes[1] = b'd');
    for signature in ["", "not base64 !", "bm90IGEgc2lnbmF0dXJl", legacy.as_str()] {
        let error = asks_nothing(&key, &manifest("1.1.0", NAME, signature), "1.0.0");
        assert!(
            matches!(error, UpdateError::NotVerified),
            "{signature}: {error}"
        );
    }

    let folder = Folder::new();
    for public in ["", "not base64 !", "bm90IGEga2V5"] {
        let error = fail(download(
            &manifest("1.1.0", NAME, &good),
            &folder.source("http://127.0.0.1:1", public),
            |_| {},
        ));
        assert!(
            matches!(error, UpdateError::NotVerified),
            "{public}: {error}"
        );
    }
    assert_eq!(folder.files(), Vec::<PathBuf>::new());
}

#[test]
fn a_signature_that_only_claims_the_projects_key_is_refused_and_the_package_deleted() {
    let key = Key::new();
    let public = key.public();
    let data = content();
    let ours = STANDARD.decode(key.sign(&data, "1.1.0")).expect("base64");
    let ours = String::from_utf8(ours).expect("text");
    let ours = STANDARD
        .decode(ours.lines().nth(1).expect("a line"))
        .expect("base64");
    let forged = patched(&Key::new().sign(&data, "1.1.0"), |bytes| {
        bytes[2..10].copy_from_slice(&ours[2..10]);
    });
    let folder = Folder::new();
    let (url, requests) = serve(vec![whole(&data)]);

    let error = fail(download(
        &manifest("1.1.0", NAME, &forged),
        &folder.source(&url, &public),
        |_| {},
    ));

    assert!(matches!(error, UpdateError::NotVerified), "{error}");
    assert!(requests.try_recv().is_ok(), "it was downloaded");
    assert_eq!(folder.files(), Vec::<PathBuf>::new());
}

#[test]
fn a_package_whose_length_is_not_said_is_downloaded() {
    let key = Key::new();
    let public = key.public();
    let data = content();
    let folder = Folder::new();
    let response = [
        b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n".as_slice(),
        &data,
    ]
    .concat();
    let (url, _requests) = serve(vec![response]);
    let mut totals = Vec::new();

    let path = download(
        &manifest("1.1.0", NAME, &key.sign(&data, "1.1.0")),
        &folder.source(&url, &public),
        |progress| totals.push(progress.total),
    )
    .expect("downloaded");

    assert_eq!(fs::read(path).expect("the package"), data);
    assert!(totals.iter().all(|total| *total == 0));
}

#[test]
fn an_answer_that_is_an_error_and_a_folder_not_to_be_written_are_named() {
    let key = Key::new();
    let public = key.public();
    let signed = manifest("1.1.0", NAME, &key.sign(b"x", "1.1.0"));
    let folder = Folder::new();
    let missing = b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
    let (url, _requests) = serve(vec![missing.to_vec(), whole(b"x")]);

    let error = fail(download(&signed, &folder.source(&url, &public), |_| {}));
    assert!(matches!(error, UpdateError::Network(_)), "{error}");

    let error = fail(download_with(
        &signed,
        &folder.source(&url, &public),
        |_| Err::<fs::File, _>(io::Error::from(io::ErrorKind::PermissionDenied)),
        |_| {},
    ));
    assert!(matches!(error, UpdateError::NoPermission(_)), "{error}");
    assert_eq!(folder.files(), Vec::<PathBuf>::new());
}

#[test]
fn a_package_is_verified_again_as_it_is_on_disk() {
    let key = Key::new();
    let public = key.public();
    let data = content();
    let folder = Folder::new();
    let (url, _requests) = serve(vec![
        release("1.1.0", &key.sign(&data, "1.1.0")),
        whole(&data),
    ]);
    let package = download_version("1.1.0", &folder.source(&url, &public), |_| {}).expect("here");
    package.verify(Some(&public)).expect("as it was downloaded");

    let other = Package {
        version: "1.2.0".into(),
        ..package.clone()
    };
    let changed =
        |package: &Package| matches!(package.verify(Some(&public)), Err(UpdateError::NotVerified));
    assert!(changed(&other), "another version");
    assert!(matches!(package.verify(None), Err(UpdateError::NoKey)));
    let mut bytes = data.clone();
    bytes[10] ^= 1;
    fs::write(&package.path, bytes).expect("changed");
    assert!(changed(&package), "other bytes");
}

#[test]
fn a_package_that_is_already_here_and_verifies_is_not_downloaded_again() {
    let key = Key::new();
    let public = key.public();
    let data = content();
    let folder = Folder::new();
    let signature = key.sign(&data, "1.1.0");
    // The package is served once: the second time only what describes the release is asked for.
    let (url, requests) = serve(vec![
        release("1.1.0", &signature),
        whole(&data),
        release("1.1.0", &signature),
        reply(0, b""),
    ]);
    let source = folder.source(&url, &public);
    let first = download_version("1.1.0", &source, |_| {}).expect("downloaded");
    let mut seen = Vec::new();

    let again = download_version("1.1.0", &source, |progress| seen.push(progress)).expect("here");

    assert_eq!(again, first);
    assert_eq!(fs::read(&again.path).expect("the package"), data);
    let size = data.len() as u64;
    let told = |step| Progress {
        step,
        done: size,
        total: size,
    };
    assert_eq!(seen, [told(Step::Download), told(Step::Check)]);
    assert_eq!(requests.try_iter().count(), 3);
}

#[test]
fn a_package_that_is_here_but_is_not_the_one_wanted_is_downloaded() {
    let key = Key::new();
    let public = key.public();
    let data = content();
    let mut damaged = data.clone();
    damaged[1000] ^= 1;
    let cut = data[..1000].to_vec();
    for (version, on_disk) in [
        ("1.1.0", damaged),
        ("1.1.0", cut),
        ("1.2.0", b"old".to_vec()),
    ] {
        let folder = Folder::new();
        let there = folder.path().join("download");
        fs::create_dir(&there).expect("folder");
        fs::write(there.join(NAME), on_disk).expect("written");
        let (url, requests) = serve(vec![whole(&data)]);

        let path = download(
            &manifest(version, NAME, &key.sign(&data, version)),
            &folder.source(&url, &public),
            |_| {},
        )
        .expect("downloaded");

        assert_eq!(fs::read(path).expect("the package"), data);
        assert_eq!(requests.try_iter().count(), 1);
    }
}

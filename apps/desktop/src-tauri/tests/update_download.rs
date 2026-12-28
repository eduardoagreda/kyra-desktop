//! A release's package, downloaded and checked. Every server here is a local one, and every key is made by the
//! test that uses it and lives only in memory.

use base64::{engine::general_purpose::STANDARD, Engine};
use kyra_desktop_lib::update::{
    download, download_version, download_with, Manifest, Package, Progress, Source, Step,
    UpdateError, MAX_PACKAGE_BYTES,
};
use minisign::{KeyAlgorithm, KeyPair};
use serde_json::json;
use std::fs;
use std::io::{self, Cursor, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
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
        let comment = format!("timestamp:1\tfile:{NAME}\tversion:{version}");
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
    let (url, requests) = serve(vec![
        release("1.1.0", &key.sign(&data, "1.1.0")),
        whole(&data),
    ]);

    let package = download_version("1.1.0", &folder.source(&url, &public), |_| {}).expect("here");

    assert_eq!(
        package,
        Package {
            version: "1.1.0".into(),
            path: folder.files().remove(0),
            service: 7,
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

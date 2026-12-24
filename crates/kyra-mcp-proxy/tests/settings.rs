use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use hmac::{Hmac, KeyInit, Mac};
use kyra_mcp_proxy::catalog::Catalog;
use kyra_mcp_proxy::gate::Mode;
use kyra_mcp_proxy::host::{
    secret_key, ClientIdentity, MemorySecrets, Proof, Secrets, SETTINGS_KEY,
};
use kyra_mcp_proxy::settings::*;
use rmcp::model::Tool;
use serde_json::{json, Value};
use sha2::Sha256;
use url::Url;

fn remote(name: &str, url: &str) -> Connector {
    Connector::new(
        name,
        Kind::Remote {
            url: Url::parse(url).unwrap(),
            auth: RemoteAuth::None,
        },
    )
}

fn local(name: &str, command: &str) -> Connector {
    Connector::new(
        name,
        Kind::Local {
            command: PathBuf::from(command),
            args: vec!["--x".into()],
            env: vec![EnvVar {
                name: "TOKEN".into(),
                value: EnvValue::Secret,
            }],
        },
    )
}

fn sample() -> Settings {
    let mut s = Settings::default();
    s.add(remote("docs", "https://example.com/mcp")).unwrap();
    s.add(local("gh", "/usr/bin/gh-mcp")).unwrap();
    s.get_mut("gh").unwrap().mode = Mode::ReadAndSend;
    s.get_mut("gh").unwrap().marks = BTreeSet::from(["list".to_string()]);
    s
}

#[test]
fn a_saved_file_reads_back_the_same() {
    let dir = tempfile::tempdir().unwrap();
    let secrets = MemorySecrets::new();
    let s = sample();
    save(dir.path(), &secrets, &s).unwrap();
    match load(dir.path(), &secrets).unwrap() {
        Loaded::Read(r) => assert_eq!(r, s),
        other => panic!("expected Read, got {other:?}"),
    }
}

#[test]
fn no_file_is_fresh_and_empty() {
    let dir = tempfile::tempdir().unwrap();
    match load(dir.path(), &MemorySecrets::new()).unwrap() {
        Loaded::Fresh(s) => assert_eq!(s, Settings::default()),
        other => panic!("expected Fresh, got {other:?}"),
    }
}

#[test]
fn a_file_changed_by_hand_is_set_aside() {
    let dir = tempfile::tempdir().unwrap();
    let secrets = MemorySecrets::new();
    save(dir.path(), &secrets, &sample()).unwrap();
    let path = dir.path().join("connectors.json");
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, text.replace("docs", "dogs")).unwrap();
    match load(dir.path(), &secrets).unwrap() {
        Loaded::SetAside { moved_to } => {
            assert!(!path.exists());
            assert!(moved_to.exists());
        }
        other => panic!("expected SetAside, got {other:?}"),
    }
}

#[test]
fn a_file_without_its_key_is_set_aside() {
    let dir = tempfile::tempdir().unwrap();
    save(dir.path(), &MemorySecrets::new(), &sample()).unwrap();
    let path = dir.path().join("connectors.json");
    match load(dir.path(), &MemorySecrets::new()).unwrap() {
        Loaded::SetAside { moved_to } => {
            assert!(!path.exists());
            assert!(moved_to.exists());
        }
        other => panic!("expected SetAside, got {other:?}"),
    }
}

/// Saves a real file (so the key is a valid one), then rewrites its text.
fn set_aside_after(edit: impl Fn(&str) -> String) {
    let dir = tempfile::tempdir().unwrap();
    let secrets = MemorySecrets::new();
    save(dir.path(), &secrets, &sample()).unwrap();
    let path = dir.path().join("connectors.json");
    let text = std::fs::read_to_string(&path).unwrap();
    // The untouched file reads back, so only the edit can set it aside.
    assert!(matches!(
        load(dir.path(), &secrets).unwrap(),
        Loaded::Read(_)
    ));
    std::fs::write(&path, edit(&text)).unwrap();
    match load(dir.path(), &secrets).unwrap() {
        Loaded::SetAside { moved_to } => {
            assert!(!path.exists());
            assert!(moved_to.exists());
        }
        other => panic!("expected SetAside, got {other:?}"),
    }
}

#[test]
fn a_wrong_version_is_set_aside() {
    // Changed without signing it again.
    set_aside_after(|t| t.replace("\"v\":2", "\"v\":3"));
}

#[test]
fn bad_json_is_set_aside() {
    set_aside_after(|_| "not json".to_string());
}

#[test]
fn a_wrong_or_empty_mac_is_set_aside() {
    set_aside_after(|t| {
        let (_, body) = t.split_once('\n').unwrap();
        format!("{}=\n{body}", "A".repeat(43))
    });
    set_aside_after(|t| t[t.find('\n').unwrap()..].to_string());
}

#[cfg(unix)]
#[test]
fn the_file_is_private() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    save(dir.path(), &MemorySecrets::new(), &sample()).unwrap();
    let mode = std::fs::metadata(dir.path().join("connectors.json"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn names_must_be_valid_and_unique() {
    let mut s = Settings::default();
    for bad in ["", "Docs", "a_b", &"a".repeat(33)] {
        assert!(matches!(
            s.add(remote(bad, "https://example.com")),
            Err(SettingsError::InvalidName(_))
        ));
    }
    s.add(remote("docs", "https://example.com")).unwrap();
    assert!(matches!(
        s.add(remote("docs", "https://example.org")),
        Err(SettingsError::Duplicate(_))
    ));
    assert_eq!(s.connectors.len(), 1);
    assert!(s.remove("docs").is_some());
    assert!(s.remove("docs").is_none());
}

#[test]
fn a_remote_url_must_be_https_unless_loopback() {
    let mut s = Settings::default();
    assert!(s.add(remote("a", "http://example.com/mcp")).is_err());
    assert!(s.add(remote("b", "ftp://localhost/mcp")).is_err());
    s.add(remote("c", "https://example.com/mcp")).unwrap();
    s.add(remote("d", "http://localhost:8080/mcp")).unwrap();
    s.add(remote("e", "http://127.0.0.1:8080/mcp")).unwrap();
    s.add(remote("f", "http://[::1]:8080/mcp")).unwrap();
}

#[test]
fn a_local_command_must_be_absolute() {
    let mut s = Settings::default();
    assert!(s.add(local("a", "gh-mcp")).is_err());
    s.add(local("b", "/usr/bin/gh-mcp")).unwrap();
}

#[test]
fn new_connectors_are_read_only_with_no_marks() {
    let c = remote("a", "https://example.com");
    assert_eq!(c.mode, Mode::ReadOnly);
    assert!(c.marks.is_empty());
}

#[test]
fn no_secret_value_is_ever_in_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let secrets = MemorySecrets::new();
    secrets.put(&secret_key("gh", "TOKEN"), "ghp_x").unwrap();
    save(dir.path(), &secrets, &sample()).unwrap();
    let text = std::fs::read_to_string(dir.path().join("connectors.json")).unwrap();
    assert!(!text.contains("ghp_x"));
    let key = secrets.get(SETTINGS_KEY).unwrap().unwrap();
    assert!(!text.contains(&key));
}

/// Secrets whose store always fails.
struct BrokenSecrets;

impl Secrets for BrokenSecrets {
    fn get(&self, _: &str) -> Result<Option<String>, kyra_mcp_proxy::host::SecretError> {
        Err(kyra_mcp_proxy::host::SecretError("locked".into()))
    }
    fn put(&self, _: &str, _: &str) -> Result<(), kyra_mcp_proxy::host::SecretError> {
        Err(kyra_mcp_proxy::host::SecretError("locked".into()))
    }
    fn delete(&self, _: &str) -> Result<(), kyra_mcp_proxy::host::SecretError> {
        Err(kyra_mcp_proxy::host::SecretError("locked".into()))
    }
}

#[test]
fn a_secret_store_failure_on_load_is_an_error_and_keeps_the_file() {
    let dir = tempfile::tempdir().unwrap();
    save(dir.path(), &MemorySecrets::new(), &sample()).unwrap();
    let path = dir.path().join("connectors.json");
    let before = std::fs::read(&path).unwrap();
    assert!(matches!(
        load(dir.path(), &BrokenSecrets),
        Err(SettingsError::Secret(_))
    ));
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn saving_never_replaces_a_stored_key_that_is_malformed() {
    let dir = tempfile::tempdir().unwrap();
    let secrets = MemorySecrets::new();
    secrets.put(SETTINGS_KEY, "not a key").unwrap();
    assert!(save(dir.path(), &secrets, &sample()).is_err());
    assert_eq!(
        secrets.get(SETTINGS_KEY).unwrap().as_deref(),
        Some("not a key")
    );
    assert!(!dir.path().join("connectors.json").exists());
}

#[test]
fn a_file_whose_key_is_malformed_is_set_aside() {
    let dir = tempfile::tempdir().unwrap();
    let secrets = MemorySecrets::new();
    save(dir.path(), &secrets, &sample()).unwrap();
    secrets.put(SETTINGS_KEY, "not a key").unwrap();
    assert!(matches!(
        load(dir.path(), &secrets).unwrap(),
        Loaded::SetAside { .. }
    ));
}

#[test]
fn a_failed_write_leaves_no_temporary_file() {
    let (dir, secrets) = version_1();
    // A directory where the copy belongs: the temporary file is written and
    // the rename over the directory fails.
    std::fs::create_dir(dir.path().join("connectors.json.v1")).unwrap();
    assert!(save(dir.path(), &secrets, &sample()).is_err());
    assert_eq!(
        names_in(dir.path()),
        ["connectors.json", "connectors.json.v1"]
    );
}

#[test]
fn save_refuses_settings_that_add_would_refuse() {
    let dir = tempfile::tempdir().unwrap();
    let mut bad_name = Settings::default();
    bad_name
        .connectors
        .push(remote("Bad_Name", "https://example.com"));
    let mut bad_url = Settings::default();
    bad_url.connectors.push(remote("a", "http://example.com"));
    let mut bad_command = Settings::default();
    bad_command.connectors.push(local("a", "relative-mcp"));
    let mut duplicate = Settings::default();
    duplicate
        .connectors
        .push(remote("a", "https://example.com"));
    duplicate
        .connectors
        .push(remote("a", "https://example.org"));
    for bad in [bad_name, bad_url, bad_command, duplicate] {
        assert!(save(dir.path(), &MemorySecrets::new(), &bad).is_err());
        assert!(!dir.path().join("connectors.json").exists());
    }
}

/// Written by the program as it was before version 2, signed with
/// `FIXTURE_KEY`.
const VERSION_1: &[u8] = include_bytes!("fixtures/settings-v1.json");
const FIXTURE_KEY: [u8; 32] = [7; 32];

/// What the signature of a version 2 file covers ahead of its body.
const OPENING: &[u8] = b"kyra-mcp-proxy settings\0";

fn fixture_secrets() -> MemorySecrets {
    let secrets = MemorySecrets::new();
    secrets
        .put(SETTINGS_KEY, &STANDARD.encode(FIXTURE_KEY))
        .unwrap();
    secrets
}

/// A directory holding the version 1 file.
fn version_1() -> (tempfile::TempDir, MemorySecrets) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("connectors.json"), VERSION_1).unwrap();
    (dir, fixture_secrets())
}

/// What the version 1 file holds.
fn fixture_settings() -> Settings {
    let remote = |name: &str, auth| {
        let url = Url::parse(&format!("https://{name}.example.com/mcp")).unwrap();
        Connector::new(name, Kind::Remote { url, auth })
    };
    let mut s = Settings::default();
    s.add(remote("open", RemoteAuth::None)).unwrap();
    let header = RemoteAuth::Header {
        name: "X-Api-Key".into(),
    };
    s.add(remote("keyed", header)).unwrap();
    for (name, client_id) in [("oauth", Some("client-1".to_string())), ("dynamic", None)] {
        s.add(remote(name, RemoteAuth::OAuth { client_id }))
            .unwrap();
    }
    let mut files = Connector::new(
        "files",
        Kind::Local {
            command: PathBuf::from("/usr/bin/files-mcp"),
            args: vec!["--root".into(), "/srv".into()],
            env: vec![
                EnvVar {
                    name: "REGION".into(),
                    value: EnvValue::Plain("eu".into()),
                },
                EnvVar {
                    name: "TOKEN".into(),
                    value: EnvValue::Secret,
                },
            ],
        },
    );
    files.mode = Mode::ReadAndSend;
    files.marks = BTreeSet::from(["list".to_string()]);
    s.add(files).unwrap();
    for (name, proof) in [
        ("host", Proof::Host),
        (
            "signed",
            Proof::Signed {
                requirement: "identifier \"com.example.agent\"".into(),
            },
        ),
        (
            "unsigned",
            Proof::Unsigned {
                path: "/opt/agent".into(),
                sha256: "ab12".into(),
            },
        ),
        (
            "script",
            Proof::Unverified {
                detail: "node /opt/agent.js".into(),
            },
        ),
    ] {
        s.paired.push(ClientIdentity {
            name: name.into(),
            proof,
        });
    }
    s
}

fn names_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[cfg(unix)]
fn mode_of(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

fn signed(context: &[u8], body: &[u8]) -> Vec<u8> {
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(&FIXTURE_KEY).unwrap();
    mac.update(context);
    mac.update(body);
    let mut file = STANDARD.encode(mac.finalize().into_bytes()).into_bytes();
    file.push(b'\n');
    file.extend_from_slice(body);
    file
}

/// Loads a file holding `bytes`, signed for or not.
fn load_bytes(bytes: &[u8]) -> Loaded {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("connectors.json"), bytes).unwrap();
    load(dir.path(), &fixture_secrets()).unwrap()
}

/// The body of a version 2 file holding the fixture's settings.
fn body() -> Value {
    let dir = tempfile::tempdir().unwrap();
    save(dir.path(), &fixture_secrets(), &fixture_settings()).unwrap();
    let text = std::fs::read_to_string(dir.path().join("connectors.json")).unwrap();
    serde_json::from_str(text.split_once('\n').unwrap().1).unwrap()
}

#[test]
fn a_version_1_file_is_read_and_left_untouched() {
    let (dir, secrets) = version_1();
    match load(dir.path(), &secrets).unwrap() {
        Loaded::Read(s) => assert_eq!(s, fixture_settings()),
        other => panic!("expected Read, got {other:?}"),
    }
    let path = dir.path().join("connectors.json");
    assert_eq!(std::fs::read(path).unwrap(), VERSION_1);
    assert_eq!(names_in(dir.path()), ["connectors.json"]);
}

#[test]
fn a_version_1_file_changed_by_hand_is_set_aside() {
    let text = std::str::from_utf8(VERSION_1).unwrap();
    let changed = text.replace("read-and-send", "read-only");
    assert!(matches!(
        load_bytes(changed.as_bytes()),
        Loaded::SetAside { .. }
    ));
}

#[test]
fn a_version_1_file_with_a_field_this_program_does_not_know_is_set_aside() {
    let text = std::str::from_utf8(VERSION_1).unwrap();
    for (before, after) in [
        ("{\"v\":1", "{\"extra\":1,\"v\":1"),
        ("\"mode\":", "\"waiting\":true,\"mode\":"),
    ] {
        let changed = text.replacen(before, after, 1);
        assert_ne!(changed, text);
        assert!(
            matches!(load_bytes(changed.as_bytes()), Loaded::SetAside { .. }),
            "{after}"
        );
    }
}

#[test]
fn the_first_save_converts_a_version_1_file_and_keeps_a_private_copy_of_it() {
    let (dir, secrets) = version_1();
    // An earlier copy is replaced by the file being converted.
    let copy = dir.path().join("connectors.json.v1");
    std::fs::write(&copy, "older").unwrap();
    save(dir.path(), &secrets, &fixture_settings()).unwrap();
    let path = dir.path().join("connectors.json");
    let file = std::fs::read(&path).unwrap();
    let end = file.iter().position(|&b| b == b'\n').unwrap();
    assert_eq!(file, signed(OPENING, &file[end + 1..]));
    let body: Value = serde_json::from_slice(&file[end + 1..]).unwrap();
    assert_eq!(body["v"], 2);
    assert_eq!(std::fs::read(&copy).unwrap(), VERSION_1);
    assert_eq!(
        names_in(dir.path()),
        ["connectors.json", "connectors.json.v1"]
    );
    #[cfg(unix)]
    assert_eq!((mode_of(&path), mode_of(&copy)), (0o600, 0o600));
    match load(dir.path(), &secrets).unwrap() {
        Loaded::Read(s) => assert_eq!(s, fixture_settings()),
        other => panic!("expected Read, got {other:?}"),
    }
}

#[test]
fn the_save_after_the_conversion_deletes_the_version_1_copy() {
    let (dir, secrets) = version_1();
    let mut s = fixture_settings();
    save(dir.path(), &secrets, &s).unwrap();
    s.remove("open").unwrap();
    save(dir.path(), &secrets, &s).unwrap();
    assert_eq!(names_in(dir.path()), ["connectors.json"]);
    assert!(matches!(
        load(dir.path(), &secrets).unwrap(),
        Loaded::Read(r) if r == s
    ));
}

#[test]
fn a_copy_that_cannot_be_written_leaves_version_1_until_a_later_save() {
    let (dir, secrets) = version_1();
    let copy = dir.path().join("connectors.json.v1");
    std::fs::create_dir(&copy).unwrap();
    assert!(matches!(
        save(dir.path(), &secrets, &Settings::default()),
        Err(SettingsError::Io(_))
    ));
    let path = dir.path().join("connectors.json");
    assert_eq!(std::fs::read(&path).unwrap(), VERSION_1);
    std::fs::remove_dir(&copy).unwrap();
    save(dir.path(), &secrets, &fixture_settings()).unwrap();
    assert_eq!(std::fs::read(&copy).unwrap(), VERSION_1);
    assert_ne!(std::fs::read(&path).unwrap(), VERSION_1);
}

#[test]
fn a_change_of_any_byte_of_a_version_2_file_sets_it_aside() {
    let dir = tempfile::tempdir().unwrap();
    save(dir.path(), &fixture_secrets(), &sample()).unwrap();
    let file = std::fs::read(dir.path().join("connectors.json")).unwrap();
    assert!(matches!(load_bytes(&file), Loaded::Read(_)));
    for i in 0..file.len() {
        let mut changed = file.clone();
        changed[i] ^= 1;
        assert!(
            matches!(load_bytes(&changed), Loaded::SetAside { .. }),
            "byte {i}"
        );
    }
    let mut longer = file.clone();
    longer.push(b' ');
    assert!(matches!(load_bytes(&longer), Loaded::SetAside { .. }));
}

#[test]
fn a_well_signed_file_from_a_newer_version_is_set_aside() {
    let mut newer = body();
    let same = serde_json::to_vec(&newer).unwrap();
    assert!(matches!(
        load_bytes(&signed(OPENING, &same)),
        Loaded::Read(_)
    ));
    newer["v"] = json!(99);
    let newer = serde_json::to_vec(&newer).unwrap();
    assert!(matches!(
        load_bytes(&signed(OPENING, &newer)),
        Loaded::SetAside { .. }
    ));
}

#[test]
fn a_field_this_program_does_not_know_sets_a_signed_file_aside() {
    for place in [
        "",
        "/settings",
        "/settings/connectors/0",
        "/settings/connectors/0/kind/Remote",
        "/settings/connectors/1/kind/Remote/auth/Header",
        "/settings/connectors/4/kind/Local",
        "/settings/connectors/4/kind/Local/env/0",
        "/settings/paired/0",
        "/settings/paired/1/proof/Signed",
    ] {
        let mut file = body();
        let object = file.pointer_mut(place).unwrap().as_object_mut().unwrap();
        object.insert("waiting".into(), json!(true));
        let bytes = serde_json::to_vec(&file).unwrap();
        assert!(
            matches!(
                load_bytes(&signed(OPENING, &bytes)),
                Loaded::SetAside { .. }
            ),
            "{place:?}"
        );
    }
}

#[test]
fn a_body_signed_without_the_opening_text_is_set_aside() {
    let bytes = serde_json::to_vec(&body()).unwrap();
    assert!(matches!(
        load_bytes(&signed(OPENING, &bytes)),
        Loaded::Read(_)
    ));
    assert!(matches!(
        load_bytes(&signed(b"", &bytes)),
        Loaded::SetAside { .. }
    ));
}

#[test]
fn a_settings_file_and_a_tool_list_never_pass_for_each_other() {
    let dir = tempfile::tempdir().unwrap();
    let secrets = fixture_secrets();
    save(dir.path(), &secrets, &sample()).unwrap();
    let catalog = Catalog::open(dir.path(), &secrets);
    let tool = Tool::new("a", "", Arc::new(serde_json::Map::new()));
    catalog.store("db", &[tool]).unwrap();
    let settings = dir.path().join("connectors.json");
    let list = dir.path().join("tools/db.json");
    let (of_settings, of_list) = (
        std::fs::read(&settings).unwrap(),
        std::fs::read(&list).unwrap(),
    );
    std::fs::write(&list, of_settings).unwrap();
    assert!(catalog.load("db").is_err());
    std::fs::write(&settings, of_list).unwrap();
    assert!(matches!(
        load(dir.path(), &secrets).unwrap(),
        Loaded::SetAside { .. }
    ));
}

#[test]
fn only_the_last_two_set_aside_copies_are_kept() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("connectors.json");
    let other = dir.path().join("connectors.json.v1");
    std::fs::write(&other, "not a set-aside copy").unwrap();
    let mut moved = Vec::new();
    for round in 0..12 {
        std::fs::write(&path, format!("bad {round}")).unwrap();
        match load(dir.path(), &MemorySecrets::new()).unwrap() {
            Loaded::SetAside { moved_to } => moved.push(moved_to),
            other => panic!("expected SetAside, got {other:?}"),
        }
        let kept: Vec<_> = moved.iter().rev().take(2).collect();
        for (back, to) in kept.iter().enumerate() {
            assert_eq!(
                std::fs::read_to_string(to).unwrap(),
                format!("bad {}", round - back)
            );
        }
        assert_eq!(names_in(dir.path()).len(), kept.len() + 1);
    }
    assert!(other.exists());
}

#[test]
fn a_save_over_a_newer_file_written_meanwhile_sets_it_aside_first() {
    let dir = tempfile::tempdir().unwrap();
    let secrets = fixture_secrets();
    save(dir.path(), &secrets, &sample()).unwrap();
    assert!(matches!(
        load(dir.path(), &secrets).unwrap(),
        Loaded::Read(_)
    ));
    let mut newer = body();
    newer["v"] = json!(99);
    let newer = signed(OPENING, &serde_json::to_vec(&newer).unwrap());
    let path = dir.path().join("connectors.json");
    std::fs::write(&path, &newer).unwrap();
    save(dir.path(), &secrets, &fixture_settings()).unwrap();
    let names = names_in(dir.path());
    assert_eq!(names.len(), 2, "{names:?}");
    assert!(names[1].starts_with("connectors.json.set-aside-"));
    assert_eq!(std::fs::read(dir.path().join(&names[1])).unwrap(), newer);
    assert!(matches!(
        load(dir.path(), &secrets).unwrap(),
        Loaded::Read(s) if s == fixture_settings()
    ));
}

/// Sets aside a file holding `text`.
fn set_aside_holding(dir: &Path, text: &str) -> PathBuf {
    std::fs::write(dir.join("connectors.json"), text).unwrap();
    match load(dir, &MemorySecrets::new()).unwrap() {
        Loaded::SetAside { moved_to } => moved_to,
        other => panic!("expected SetAside, got {other:?}"),
    }
}

#[test]
fn a_copy_stamped_in_the_future_never_pushes_out_the_real_previous_one() {
    let dir = tempfile::tempdir().unwrap();
    let ahead = dir.path().join("connectors.json.set-aside-9999999999");
    std::fs::write(&ahead, "stamped by a clock that ran ahead").unwrap();
    let first = set_aside_holding(dir.path(), "first");
    let second = set_aside_holding(dir.path(), "second");
    assert!(first.exists() && second.exists());
    assert!(!ahead.exists());
}

#[test]
fn with_every_copy_stamped_ahead_the_latest_stamp_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let older = dir.path().join("connectors.json.set-aside-9999999998");
    let newer = dir.path().join("connectors.json.set-aside-9999999999");
    std::fs::write(&older, "older").unwrap();
    std::fs::write(&newer, "newer").unwrap();
    let made = set_aside_holding(dir.path(), "made");
    assert!(made.exists() && newer.exists());
    assert!(!older.exists());
}

#[test]
fn only_a_file_with_a_query_secret_holds_the_field_an_older_program_does_not_know() {
    let dir = tempfile::tempdir().unwrap();
    let secrets = MemorySecrets::new();
    let file = || std::fs::read_to_string(dir.path().join("connectors.json")).unwrap();
    let mut settings = sample();
    save(dir.path(), &secrets, &settings).unwrap();
    assert!(!file().contains("query_secret"));
    settings.get_mut("docs").unwrap().query_secret = true;
    save(dir.path(), &secrets, &settings).unwrap();
    assert!(file().contains(r#""query_secret":true"#));
    assert!(matches!(
        load(dir.path(), &secrets).unwrap(),
        Loaded::Read(r) if r == settings
    ));
}

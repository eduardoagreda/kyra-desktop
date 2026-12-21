use std::collections::BTreeSet;
use std::path::PathBuf;

use kyra_mcp_proxy::gate::Mode;
use kyra_mcp_proxy::host::{secret_key, MemorySecrets, Secrets, SETTINGS_KEY};
use kyra_mcp_proxy::settings::*;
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
    // The signature stays valid; only the version differs.
    set_aside_after(|t| t.replace("\"v\":1", "\"v\":2"));
}

#[test]
fn bad_json_is_set_aside() {
    set_aside_after(|_| "not json".to_string());
}

#[test]
fn a_wrong_or_empty_mac_is_set_aside() {
    set_aside_after(|t| {
        let i = t.find("\"mac\":\"").unwrap() + 7;
        let j = i + t[i..].find('"').unwrap();
        format!("{}{}{}", &t[..i], "A".repeat(43) + "=", &t[j..])
    });
    set_aside_after(|t| {
        let i = t.find("\"mac\":\"").unwrap() + 7;
        let j = i + t[i..].find('"').unwrap();
        format!("{}{}", &t[..i], &t[j..])
    });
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
fn a_second_set_aside_never_overwrites_the_first() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("connectors.json");
    let mut moved = Vec::new();
    for round in 0..3 {
        std::fs::write(&path, format!("bad {round}")).unwrap();
        match load(dir.path(), &MemorySecrets::new()).unwrap() {
            Loaded::SetAside { moved_to } => moved.push(moved_to),
            other => panic!("expected SetAside, got {other:?}"),
        }
    }
    for (round, to) in moved.iter().enumerate() {
        assert_eq!(std::fs::read_to_string(to).unwrap(), format!("bad {round}"));
    }
    let mut unique = moved.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), 3);
}

#[cfg(unix)]
#[test]
fn saving_never_writes_through_a_symlink_at_a_guessable_temporary_name() {
    let dir = tempfile::tempdir().unwrap();
    let victim = dir.path().join("victim");
    std::fs::write(&victim, b"keep").unwrap();
    std::os::unix::fs::symlink(
        &victim,
        dir.path()
            .join(format!("connectors.json.tmp-{}", std::process::id())),
    )
    .unwrap();
    save(dir.path(), &MemorySecrets::new(), &sample()).unwrap();
    assert_eq!(std::fs::read(&victim).unwrap(), b"keep");
}

#[test]
fn a_failed_write_leaves_no_temporary_file() {
    let dir = tempfile::tempdir().unwrap();
    // A directory where the file belongs makes the final rename fail.
    std::fs::create_dir(dir.path().join("connectors.json")).unwrap();
    assert!(save(dir.path(), &MemorySecrets::new(), &sample()).is_err());
    let names: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, ["connectors.json"]);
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

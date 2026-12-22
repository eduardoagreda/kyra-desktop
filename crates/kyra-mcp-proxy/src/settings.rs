//! The connectors a person set up, in one file signed with a key that lives
//! with the secrets. A file that does not verify is never used.

use std::collections::BTreeSet;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use url::{Host, Url};

use crate::gate::{is_connector_name, Mode};
use crate::host::{ClientIdentity, SecretError, Secrets, SETTINGS_KEY};

const FILE_NAME: &str = "connectors.json";
const VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RemoteAuth {
    None,
    /// The header's value is kept under `secret_key(connector, "header")`.
    Header {
        name: String,
    },
    /// `client_id: None` registers dynamically.
    OAuth {
        client_id: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum EnvValue {
    Plain(String),
    /// The value is kept under `secret_key(connector, name)`.
    Secret,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvVar {
    pub name: String,
    pub value: EnvValue,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Remote {
        url: Url,
        auth: RemoteAuth,
    },
    Local {
        command: PathBuf,
        args: Vec<String>,
        env: Vec<EnvVar>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Connector {
    pub name: String,
    pub kind: Kind,
    pub mode: Mode,
    pub marks: BTreeSet<String>,
}

impl Connector {
    /// A new connector: read-only, nothing marked.
    pub fn new(name: impl Into<String>, kind: Kind) -> Self {
        Self {
            name: name.into(),
            kind,
            mode: Mode::ReadOnly,
            marks: BTreeSet::new(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    pub connectors: Vec<Connector>,
    pub paired: Vec<ClientIdentity>,
}

#[derive(Debug)]
pub enum Loaded {
    Fresh(Settings),
    Read(Settings),
    SetAside { moved_to: PathBuf },
}

#[derive(Debug)]
pub enum SettingsError {
    InvalidName(String),
    Duplicate(String),
    InvalidUrl(String),
    InvalidCommand(String),
    Secret(SecretError),
    /// The stored signing key is present but is not a valid key.
    BadKey,
    Io(std::io::Error),
    Encode(String),
}

impl std::fmt::Display for SettingsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidName(n) => write!(
                f,
                "\"{n}\" is not a valid connector name: use 1-32 lowercase letters, digits and -"
            ),
            Self::Duplicate(n) => write!(f, "a connector named \"{n}\" already exists"),
            Self::InvalidUrl(m) => f.write_str(m),
            Self::InvalidCommand(m) => f.write_str(m),
            Self::Secret(e) => write!(f, "the secret store failed: {e}"),
            Self::BadKey => f.write_str("the stored key that signs the settings is not valid"),
            Self::Io(e) => write!(f, "the settings file could not be written: {e}"),
            Self::Encode(m) => write!(f, "the settings could not be encoded: {m}"),
        }
    }
}

impl std::error::Error for SettingsError {}

impl From<SecretError> for SettingsError {
    fn from(e: SecretError) -> Self {
        Self::Secret(e)
    }
}

impl From<std::io::Error> for SettingsError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

pub(crate) fn is_loopback(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
        Some(Host::Ipv4(a)) => IpAddr::V4(a).is_loopback(),
        Some(Host::Ipv6(a)) => IpAddr::V6(a).is_loopback(),
        None => false,
    }
}

/// The rules every connector must meet, whether it is added by the person
/// or read from the file.
fn validate(c: &Connector) -> Result<(), SettingsError> {
    if !is_connector_name(&c.name) {
        return Err(SettingsError::InvalidName(c.name.clone()));
    }
    match &c.kind {
        Kind::Remote { url, .. } => {
            let ok = url.scheme() == "https" || (url.scheme() == "http" && is_loopback(url));
            if !ok {
                return Err(SettingsError::InvalidUrl(
                    "a remote connector needs an https address (http only for this computer)"
                        .into(),
                ));
            }
        }
        Kind::Local { command, .. } => {
            if !command.is_absolute() {
                return Err(SettingsError::InvalidCommand(
                    "a local connector's command must be an absolute path".into(),
                ));
            }
        }
    }
    Ok(())
}

impl Settings {
    /// Every connector valid and no name used twice.
    fn validate(&self) -> Result<(), SettingsError> {
        let mut seen = BTreeSet::new();
        for c in &self.connectors {
            validate(c)?;
            if !seen.insert(c.name.as_str()) {
                return Err(SettingsError::Duplicate(c.name.clone()));
            }
        }
        Ok(())
    }

    pub fn add(&mut self, c: Connector) -> Result<(), SettingsError> {
        validate(&c)?;
        if self.get(&c.name).is_some() {
            return Err(SettingsError::Duplicate(c.name));
        }
        self.connectors.push(c);
        Ok(())
    }

    pub fn remove(&mut self, name: &str) -> Option<Connector> {
        let i = self.connectors.iter().position(|c| c.name == name)?;
        Some(self.connectors.remove(i))
    }

    pub fn get(&self, name: &str) -> Option<&Connector> {
        self.connectors.iter().find(|c| c.name == name)
    }

    pub fn get_mut(&mut self, name: &str) -> Option<&mut Connector> {
        self.connectors.iter_mut().find(|c| c.name == name)
    }
}

#[derive(Serialize)]
struct FileOut<'a> {
    v: u32,
    settings: &'a Settings,
    mac: String,
}

#[derive(Deserialize)]
struct FileIn {
    v: u32,
    settings: Settings,
    mac: String,
}

fn mac_of(key: &[u8], settings: &Settings) -> Result<Hmac<Sha256>, SettingsError> {
    let bytes = serde_json::to_vec(settings).map_err(|e| SettingsError::Encode(e.to_string()))?;
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(key)
        .map_err(|e| SettingsError::Encode(e.to_string()))?;
    mac.update(&bytes);
    Ok(mac)
}

enum Key {
    Missing,
    Malformed,
    Valid(Vec<u8>),
}

fn read_key(secrets: &dyn Secrets) -> Result<Key, SettingsError> {
    Ok(match secrets.get(SETTINGS_KEY)? {
        None => Key::Missing,
        Some(k) => match STANDARD.decode(k) {
            Ok(k) if k.len() == 32 => Key::Valid(k),
            _ => Key::Malformed,
        },
    })
}

/// The key that signs what is kept on disk, made if there is none. `None`
/// when the store fails or holds something else under the key's name.
pub(crate) fn signing_key(secrets: &dyn Secrets) -> Option<Vec<u8>> {
    match read_key(secrets).ok()? {
        Key::Valid(k) => Some(k),
        Key::Malformed => None,
        Key::Missing => {
            let mut k = [0u8; 32];
            rand::fill(&mut k);
            secrets.put(SETTINGS_KEY, &STANDARD.encode(k)).ok()?;
            Some(k.to_vec())
        }
    }
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Moves the file to a name no earlier set-aside copy has.
fn set_aside(path: &Path) -> Result<Loaded, SettingsError> {
    let stamp = now_secs();
    let mut n = 0u32;
    let moved_to = loop {
        let name = if n == 0 {
            format!("{FILE_NAME}.set-aside-{stamp}")
        } else {
            format!("{FILE_NAME}.set-aside-{stamp}-{n}")
        };
        let candidate = path.with_file_name(name);
        if std::fs::symlink_metadata(&candidate).is_err() {
            break candidate;
        }
        n += 1;
    };
    std::fs::rename(path, &moved_to)?;
    Ok(Loaded::SetAside { moved_to })
}

pub fn load(dir: &Path, secrets: &dyn Secrets) -> Result<Loaded, SettingsError> {
    let path = dir.join(FILE_NAME);
    let bytes = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Loaded::Fresh(Settings::default()))
        }
        Err(e) => return Err(e.into()),
    };
    // A store that fails says nothing about the file: report it, move nothing.
    let key = match read_key(secrets)? {
        Key::Valid(k) => k,
        Key::Missing | Key::Malformed => return set_aside(&path),
    };
    let Ok(file) = serde_json::from_slice::<FileIn>(&bytes) else {
        return set_aside(&path);
    };
    if file.v != VERSION {
        return set_aside(&path);
    }
    let Ok(claimed) = STANDARD.decode(&file.mac) else {
        return set_aside(&path);
    };
    // Settings serialize the same way every time, so re-encoding what was
    // read gives the bytes that were signed.
    if mac_of(&key, &file.settings)?
        .verify_slice(&claimed)
        .is_err()
    {
        return set_aside(&path);
    }
    if file.settings.validate().is_err() {
        return set_aside(&path);
    }
    Ok(Loaded::Read(file.settings))
}

pub fn save(dir: &Path, secrets: &dyn Secrets, settings: &Settings) -> Result<(), SettingsError> {
    settings.validate()?;
    let key = match read_key(secrets)? {
        Key::Valid(k) => k,
        Key::Malformed => return Err(SettingsError::BadKey),
        Key::Missing => {
            let mut k = [0u8; 32];
            rand::fill(&mut k);
            secrets.put(SETTINGS_KEY, &STANDARD.encode(k))?;
            k.to_vec()
        }
    };
    let mac = STANDARD.encode(mac_of(&key, settings)?.finalize().into_bytes());
    let out = serde_json::to_vec(&FileOut {
        v: VERSION,
        settings,
        mac,
    })
    .map_err(|e| SettingsError::Encode(e.to_string()))?;

    Ok(crate::atomic::write_private(&dir.join(FILE_NAME), &out)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn saving_never_writes_through_a_symlink_at_the_temporary_name() {
        let dir = tempfile::tempdir().unwrap();
        let victim = dir.path().join("victim");
        std::fs::write(&victim, b"keep").unwrap();
        // Planted at the exact name the save tries first.
        let planted = dir.path().join(format!("{FILE_NAME}.tmp-planted"));
        std::os::unix::fs::symlink(&victim, &planted).unwrap();
        crate::atomic::test_hook::force(&["planted", "fresh"]);
        let secrets = crate::host::MemorySecrets::new();
        save(dir.path(), &secrets, &Settings::default()).unwrap();
        assert_eq!(std::fs::read(&victim).unwrap(), b"keep");
        assert!(std::fs::symlink_metadata(&planted)
            .unwrap()
            .file_type()
            .is_symlink());
        assert!(matches!(
            load(dir.path(), &secrets).unwrap(),
            Loaded::Read(_)
        ));
    }

    /// A file with a valid signature over `settings`, whatever they hold.
    fn signed_file(dir: &Path, secrets: &dyn Secrets, settings: &Settings) {
        let mut key = [0u8; 32];
        rand::fill(&mut key);
        secrets.put(SETTINGS_KEY, &STANDARD.encode(key)).unwrap();
        let mac = STANDARD.encode(mac_of(&key, settings).unwrap().finalize().into_bytes());
        let out = serde_json::to_vec(&FileOut {
            v: VERSION,
            settings,
            mac,
        })
        .unwrap();
        std::fs::write(dir.join(FILE_NAME), out).unwrap();
    }

    fn remote(name: &str, url: &str) -> Connector {
        Connector::new(
            name,
            Kind::Remote {
                url: Url::parse(url).unwrap(),
                auth: RemoteAuth::None,
            },
        )
    }

    #[test]
    fn a_signed_file_with_a_connector_add_would_refuse_is_set_aside() {
        let cases = [
            remote("Bad_Name", "https://example.com"),
            remote("a", "http://example.com"),
            Connector::new(
                "a",
                Kind::Local {
                    command: PathBuf::from("relative"),
                    args: vec![],
                    env: vec![],
                },
            ),
        ];
        for bad in cases {
            let dir = tempfile::tempdir().unwrap();
            let secrets = crate::host::MemorySecrets::new();
            let mut settings = Settings::default();
            settings.connectors.push(bad);
            signed_file(dir.path(), &secrets, &settings);
            assert!(matches!(
                load(dir.path(), &secrets).unwrap(),
                Loaded::SetAside { .. }
            ));
        }
    }

    #[test]
    fn a_signed_file_with_a_repeated_name_is_set_aside() {
        let dir = tempfile::tempdir().unwrap();
        let secrets = crate::host::MemorySecrets::new();
        let mut settings = Settings::default();
        settings.connectors.push(remote("a", "https://example.com"));
        settings.connectors.push(remote("a", "https://example.org"));
        signed_file(dir.path(), &secrets, &settings);
        assert!(matches!(
            load(dir.path(), &secrets).unwrap(),
            Loaded::SetAside { .. }
        ));
    }

    #[test]
    fn a_signed_valid_file_reads() {
        let dir = tempfile::tempdir().unwrap();
        let secrets = crate::host::MemorySecrets::new();
        let mut settings = Settings::default();
        settings.connectors.push(remote("a", "https://example.com"));
        signed_file(dir.path(), &secrets, &settings);
        assert!(matches!(
            load(dir.path(), &secrets).unwrap(),
            Loaded::Read(_)
        ));
    }
}

//! The connectors a person set up, in one file signed with a key that lives
//! with the secrets. A file that does not verify is never used.
//!
//! The file is the signature on its first line and, after it, the JSON whose
//! exact bytes it covers, so a later field or version never changes what an
//! older file's signature means. Version 1 is still read; see `v1`.

use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::Sha256;
use url::{Host, Url};

use crate::gate::{is_connector_name, Mode};
use crate::host::{ClientIdentity, SecretError, Secrets, SETTINGS_KEY};

mod v1;

const FILE_NAME: &str = "connectors.json";
/// The file as it was before it was converted, kept until the next save.
const V1_COPY: &str = "connectors.json.v1";
const VERSION: u32 = 2;
/// Signed ahead of the file's JSON, so nothing else the key signs can pass
/// for the settings. It stays the same in every later version.
const CONTEXT: &[u8] = b"kyra-mcp-proxy settings\0";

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

/// Its `Debug` output hides what an address may hold: a user name, a
/// password and the query.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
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

impl std::fmt::Debug for Kind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Remote { url, auth } => {
                let mut shown = url.clone();
                // Both fail only for an address that can hold neither.
                let _ = shown.set_username("");
                let _ = shown.set_password(None);
                if shown.query().is_some() {
                    shown.set_query(Some("..."));
                }
                f.debug_struct("Remote")
                    .field("url", &shown.as_str())
                    .field("auth", auth)
                    .finish()
            }
            Self::Local { command, args, env } => f
                .debug_struct("Local")
                .field("command", command)
                .field("args", args)
                .field("env", env)
                .finish(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Connector {
    pub name: String,
    pub kind: Kind,
    pub mode: Mode,
    pub marks: BTreeSet<String>,
    /// A remote connector whose address had a query string: the query is
    /// kept under `secret_key(connector, "query")`, not in the address.
    /// Written only when set, so a file without one is as before.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub query_secret: bool,
    /// Taken in with [`Proxy::add_waiting`](crate::proxy::Proxy::add_waiting)
    /// and not yet confirmed: nothing of it runs. Written only when set.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unconfirmed: bool,
    /// The tools accepted as read only, each name with the
    /// [`fingerprint`](crate::gate::fingerprint) that was accepted. `None`:
    /// nothing was recorded yet, as in a file from before. Written only when
    /// set, so a file without one is as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accepted: Option<BTreeMap<String, String>>,
    /// It had no usable list when the record was first taken: nothing of a
    /// later one is accepted, and the next one the proxy stores has its
    /// declared read-only tools asked about. Written only when set.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pending: bool,
}

impl Connector {
    /// A new connector: read-only, nothing marked.
    pub fn new(name: impl Into<String>, kind: Kind) -> Self {
        Self {
            name: name.into(),
            kind,
            mode: Mode::ReadOnly,
            marks: BTreeSet::new(),
            query_secret: false,
            unconfirmed: false,
            accepted: None,
            pending: false,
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
    /// The file could not be used: it did not verify, or a newer program
    /// wrote it.
    SetAside {
        moved_to: PathBuf,
    },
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

/// Variables that put other code into a program.
const INJECTING: [&str; 3] = ["DYLD_INSERT_LIBRARIES", "LD_PRELOAD", "LD_AUDIT"];

/// Besides every `DYLD_*` and `LD_*`, what a shell or an interpreter reads to
/// decide what it loads.
const LOADING: [&str; 16] = [
    "PATH",
    "NODE_OPTIONS",
    "NODE_PATH",
    "PYTHONPATH",
    "PYTHONHOME",
    "PYTHONSTARTUP",
    "RUBYOPT",
    "RUBYLIB",
    "PERL5OPT",
    "PERL5LIB",
    "CLASSPATH",
    "JAVA_TOOL_OPTIONS",
    "JDK_JAVA_OPTIONS",
    "_JAVA_OPTIONS",
    "BASH_ENV",
    "ENV",
];

/// The variable `name` sets: what comes before a `=`, which the program
/// would read as the start of the value.
fn variable_of(name: &str) -> &str {
    name.split_once('=').map_or(name, |(variable, _)| variable)
}

/// Whether setting `variable` changes what code a program loads, for a host
/// to point out before the person agrees to run it.
pub fn changes_what_is_loaded(variable: &str) -> bool {
    let variable = variable_of(variable);
    variable.starts_with("DYLD_") || variable.starts_with("LD_") || LOADING.contains(&variable)
}

/// Why `c` is not to be added, or used if it already was, naming the rule and
/// never what broke it.
///
/// Not part of [`validate`]: a file holding such a connector is still read,
/// with everything else in it.
pub(crate) fn refused(c: &Connector) -> Option<Refusal> {
    match &c.kind {
        Kind::Remote { url, .. } => {
            (!url.username().is_empty() || url.password().is_some()).then(|| {
                Refusal::Url(
                    "the address must not hold a user name or password: use a header".into(),
                )
            })
        }
        Kind::Local { env, .. } => env
            .iter()
            .map(|v| variable_of(&v.name))
            .find(|name| INJECTING.contains(name))
            .map(|name| {
                Refusal::Variable(format!(
                    "the variable {name} is not allowed: it puts other code into the program"
                ))
            }),
    }
}

/// A rule a connector breaks, and why.
pub(crate) enum Refusal {
    Url(String),
    Variable(String),
}

impl Refusal {
    pub(crate) fn why(self) -> String {
        match self {
            Self::Url(why) | Self::Variable(why) => why,
        }
    }
}

impl From<Refusal> for SettingsError {
    fn from(refusal: Refusal) -> Self {
        match refusal {
            Refusal::Url(why) => Self::InvalidUrl(why),
            Refusal::Variable(why) => Self::InvalidCommand(why),
        }
    }
}

/// The query of `url`, if it holds anything.
pub(crate) fn query_of(url: &Url) -> Option<&str> {
    url.query().filter(|q| !q.is_empty())
}

/// Whether a remote connector's address holds a query.
fn holds_query(c: &Connector) -> bool {
    matches!(&c.kind, Kind::Remote { url, .. } if query_of(url).is_some())
}

/// Takes the query out of a remote connector's address and marks the
/// connector: the caller keeps the query with its secrets.
pub(crate) fn take_query(c: &mut Connector) -> Option<String> {
    let Kind::Remote { url, .. } = &mut c.kind else {
        return None;
    };
    let query = query_of(url)?.to_string();
    url.set_query(None);
    c.query_secret = true;
    Some(query)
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
}

fn keyed(key: &[u8]) -> Result<Hmac<Sha256>, SettingsError> {
    <Hmac<Sha256> as KeyInit>::new_from_slice(key).map_err(|e| SettingsError::Encode(e.to_string()))
}

/// The signature of the JSON of a file.
fn mac_of(key: &[u8], json: &[u8]) -> Result<Hmac<Sha256>, SettingsError> {
    let mut mac = keyed(key)?;
    mac.update(CONTEXT);
    mac.update(json);
    Ok(mac)
}

/// The JSON of `bytes`, if its first line is the signature of the rest.
fn verified<'a>(key: &[u8], bytes: &'a [u8]) -> Option<&'a [u8]> {
    let end = bytes.iter().position(|&b| b == b'\n')?;
    let (line, json) = (&bytes[..end], &bytes[end + 1..]);
    let claimed = STANDARD.decode(line).ok()?;
    mac_of(key, json).ok()?.verify_slice(&claimed).ok()?;
    Some(json)
}

/// Whether every field of `read` is one of `known`, however deep.
fn holds_only(read: &Value, known: &Value) -> bool {
    match (read, known) {
        (Value::Object(read), Value::Object(known)) => read
            .iter()
            .all(|(name, v)| known.get(name).is_some_and(|k| holds_only(v, k))),
        (Value::Array(read), Value::Array(known)) => {
            read.len() == known.len() && read.iter().zip(known).all(|(r, k)| holds_only(r, k))
        }
        _ => true,
    }
}

/// The settings of a verified file of this version with no field unknown to
/// it.
fn version_2(json: &[u8]) -> Option<Settings> {
    #[derive(Deserialize)]
    struct File {
        settings: Settings,
    }
    let file: File = serde_json::from_slice(json).ok()?;
    let known = serde_json::to_value(FileOut {
        v: VERSION,
        settings: &file.settings,
    });
    holds_only(&serde_json::from_slice(json).ok()?, &known.ok()?).then_some(file.settings)
}

/// The settings `bytes` hold, whatever version this program knows they are
/// in; `None` for a file that is not used.
fn current(key: &[u8], bytes: &[u8]) -> Option<Settings> {
    #[derive(Deserialize)]
    struct Head {
        v: u32,
    }
    let Some(json) = verified(key, bytes) else {
        return v1::read(key, bytes);
    };
    match serde_json::from_slice::<Head>(json).ok()?.v {
        VERSION => version_2(json),
        _ => None,
    }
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

/// The set-aside copies beside the file, oldest first, each with the time
/// and number in its name.
fn set_aside_copies(path: &Path) -> Vec<(u64, u32, PathBuf)> {
    let prefix = format!("{FILE_NAME}.set-aside-");
    let dir = path.parent().unwrap_or(path);
    let mut copies: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let name = entry.file_name().into_string().ok()?;
            let rest = name.strip_prefix(&prefix)?;
            let (stamp, n) = rest.split_once('-').unwrap_or((rest, "0"));
            Some((stamp.parse().ok()?, n.parse().ok()?, entry.path()))
        })
        .collect();
    copies.sort();
    copies
}

/// Moves the file to a name after every earlier set-aside copy of this
/// moment. Two copies are kept: the one just made and, of the others, the
/// latest stamped no later than now, so a clock that once ran ahead cannot
/// push out the real previous one; when all are stamped ahead, the latest.
fn set_aside(path: &Path) -> Result<Loaded, SettingsError> {
    let earlier = set_aside_copies(path);
    let stamp = now_secs();
    // Past the highest number, not the first free one: a deleted copy's name
    // taken again would make the new copy look like the oldest.
    let mut n = earlier
        .iter()
        .filter(|(s, ..)| *s == stamp)
        .map(|(_, n, _)| n.saturating_add(1))
        .max()
        .unwrap_or(0);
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
    let previous = earlier
        .iter()
        .rposition(|(s, ..)| *s <= stamp)
        .or_else(|| earlier.len().checked_sub(1));
    // One that cannot be deleted now is tried again next time.
    for (i, (.., old)) in earlier.iter().enumerate() {
        if Some(i) != previous {
            let _ = std::fs::remove_file(old);
        }
    }
    Ok(Loaded::SetAside { moved_to })
}

/// The bytes of the file, or `None` when there is none.
fn read_file(path: &Path) -> Result<Option<Vec<u8>>, SettingsError> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// Reads the settings, writing nothing: a version 1 file is converted by the
/// first [`save`].
pub fn load(dir: &Path, secrets: &dyn Secrets) -> Result<Loaded, SettingsError> {
    let path = dir.join(FILE_NAME);
    let Some(bytes) = read_file(&path)? else {
        return Ok(Loaded::Fresh(Settings::default()));
    };
    // A store that fails says nothing about the file: report it, move nothing.
    let key = match read_key(secrets)? {
        Key::Valid(k) => k,
        Key::Missing | Key::Malformed => return set_aside(&path),
    };
    match current(&key, &bytes) {
        Some(settings) if settings.validate().is_ok() => Ok(Loaded::Read(settings)),
        _ => set_aside(&path),
    }
}

/// Whether the file is a version 1 one, which the next save converts.
pub(crate) fn is_version_1(dir: &Path, secrets: &dyn Secrets) -> Result<bool, SettingsError> {
    let Some(bytes) = read_file(&dir.join(FILE_NAME))? else {
        return Ok(false);
    };
    Ok(matches!(read_key(secrets)?, Key::Valid(key) if v1::read(&key, &bytes).is_some()))
}

/// Saves the settings. A file that [`load`] would set aside, such as one a
/// newer program wrote since, is set aside first. Over a version 1 file, a
/// copy of it is kept as `connectors.json.v1`, unless an address in it holds
/// a query, and a conversion that fails is tried once more; the save after
/// that one deletes the copy.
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
    let json = serde_json::to_vec(&FileOut {
        v: VERSION,
        settings,
    })
    .map_err(|e| SettingsError::Encode(e.to_string()))?;
    let mut out = STANDARD
        .encode(mac_of(&key, &json)?.finalize().into_bytes())
        .into_bytes();
    out.push(b'\n');
    out.extend_from_slice(&json);

    let (path, copy) = (dir.join(FILE_NAME), dir.join(V1_COPY));
    let mut old = None;
    if let Some(bytes) = read_file(&path)? {
        if current(&key, &bytes).is_some_and(|s| s.validate().is_ok()) {
            old = v1::read(&key, &bytes).map(|s| (bytes, s.connectors.iter().any(holds_query)));
        } else {
            set_aside(&path)?;
        }
    }
    match &old {
        Some((old, false)) => {
            // No copy, no conversion: the file stays as it was.
            let convert = || {
                crate::atomic::write_private(&copy, old)?;
                crate::atomic::write_private(&path, &out)
            };
            convert().or_else(|_| convert())?;
        }
        _ => {
            let write = || crate::atomic::write_private(&path, &out);
            // A query is a secret: a conversion keeps no copy of it, and is
            // tried twice all the same.
            if old.is_some() {
                write().or_else(|_| write())?;
            } else {
                write()?;
            }
            // The settings are saved: a copy that cannot be deleted now is
            // deleted by a later save, not reported as a change that failed.
            let _ = std::fs::remove_file(&copy);
        }
    }
    Ok(())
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
        let mut out = serde_json::to_vec(&FileOut {
            v: VERSION,
            settings,
        })
        .unwrap();
        let mac = STANDARD.encode(mac_of(&key, &out).unwrap().finalize().into_bytes());
        out.splice(..0, format!("{mac}\n").into_bytes());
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

#[cfg(test)]
mod conversion_tests {
    use super::*;
    use crate::atomic::test_hook::fail_writes;

    const OLD: &[u8] = include_bytes!("../tests/fixtures/settings-v1.json");

    /// A version 1 file, its key and the settings it holds.
    fn version_1() -> (tempfile::TempDir, crate::host::MemorySecrets, Settings) {
        let dir = tempfile::tempdir().unwrap();
        let secrets = crate::host::MemorySecrets::new();
        secrets
            .put(SETTINGS_KEY, &STANDARD.encode([7u8; 32]))
            .unwrap();
        std::fs::write(dir.path().join(FILE_NAME), OLD).unwrap();
        let Loaded::Read(settings) = load(dir.path(), &secrets).unwrap() else {
            panic!("the version 1 file is read");
        };
        (dir, secrets, settings)
    }

    #[test]
    fn a_conversion_that_fails_once_is_tried_again() {
        for failing in [V1_COPY, FILE_NAME] {
            let (dir, secrets, settings) = version_1();
            fail_writes(&dir.path().join(failing), 1);
            save(dir.path(), &secrets, &settings).unwrap();
            assert!(matches!(
                load(dir.path(), &secrets).unwrap(),
                Loaded::Read(r) if r == settings
            ));
            assert_eq!(std::fs::read(dir.path().join(V1_COPY)).unwrap(), OLD);
        }
    }

    #[test]
    fn a_conversion_that_fails_twice_is_an_error_and_loses_nothing() {
        for failing in [V1_COPY, FILE_NAME] {
            let (dir, secrets, settings) = version_1();
            fail_writes(&dir.path().join(failing), 2);
            assert!(matches!(
                save(dir.path(), &secrets, &settings),
                Err(SettingsError::Io(_))
            ));
            assert_eq!(std::fs::read(dir.path().join(FILE_NAME)).unwrap(), OLD);
            save(dir.path(), &secrets, &settings).unwrap();
            assert_eq!(std::fs::read(dir.path().join(V1_COPY)).unwrap(), OLD);
        }
    }
}

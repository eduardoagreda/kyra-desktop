//! The tool lists each connector last reported, kept on disk so the listing
//! never has to start a server. Each file is signed with the key that signs
//! the settings: whether a tool asks the person first is read from here, so
//! a list that does not verify is never used.
//!
//! A list is signed in one of two ways. One whose secrets are masked has
//! `2:` before its signature. Any other, such as one stored before lists
//! were masked, is masked by the proxy before a client is given anything of
//! it.

use std::collections::BTreeMap;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use hmac::{Hmac, KeyInit, Mac};
use rmcp::model::{Tool, ToolAnnotations};
use serde::de::{DeserializeOwned, IgnoredAny};
use serde::{Deserialize, Serialize};
use sha2::Sha256;

use crate::gate;
use crate::host::Secrets;

/// Why a stored list that does not verify is not used.
pub const NOT_TRUSTED: &str = "its stored tool list could not be trusted";

/// Signed ahead of the connector's name and its list, so nothing else the
/// key signs can pass for a tool list.
const CONTEXT: &[u8] = b"kyra-mcp-proxy tools 1\0";
/// The same for a list whose secrets are masked.
const MASKED_CONTEXT: &[u8] = b"kyra-mcp-proxy tools 2\0";
/// Before the signature of a masked list; no base64 signature starts so.
const MASKED: &[u8] = b"2:";

/// What a tool is known by, read past the rest of it.
#[derive(Deserialize)]
struct Brief {
    name: String,
    annotations: Option<ToolAnnotations>,
    /// Required, as in a whole tool, and skipped.
    #[serde(rename = "inputSchema")]
    _input_schema: IgnoredAny,
    fingerprint: Option<String>,
}

/// A tool as it is stored: with its fingerprint beside it, which an earlier
/// version reads past.
#[derive(Serialize)]
struct Entry<'a> {
    #[serde(flatten)]
    tool: &'a Tool,
    fingerprint: String,
}

/// The JSON of a stored list of `tools`.
fn entries(tools: &[Tool]) -> io::Result<Vec<u8>> {
    let entries: Vec<_> = tools
        .iter()
        .map(|tool| Entry {
            tool,
            fingerprint: gate::fingerprint(tool),
        })
        .collect();
    serde_json::to_vec(&entries).map_err(io::Error::other)
}

/// The stored tool lists under one directory, and the key that signs them.
#[derive(Clone)]
pub struct Catalog {
    dir: PathBuf,
    /// `None` when the key could not be read or made: nothing verifies and
    /// nothing is stored.
    key: Option<Arc<[u8]>>,
    /// Held across a change of a list's file, so masking a stored list never
    /// writes over a newer one.
    writing: Arc<Mutex<()>>,
}

impl Catalog {
    /// The lists under `dir`, signed with the key in `secrets`, which is
    /// made if there is none. Reads the secrets once, here.
    pub fn open(dir: &Path, secrets: &dyn Secrets) -> Catalog {
        Catalog {
            dir: dir.to_path_buf(),
            key: crate::settings::signing_key(secrets).map(Arc::from),
            writing: Arc::default(),
        }
    }

    fn path_of(&self, connector: &str) -> PathBuf {
        self.dir.join("tools").join(format!("{connector}.json"))
    }

    /// Where the accepted versions of `connector`'s tools are kept.
    fn kept_path(&self, connector: &str) -> PathBuf {
        self.dir.join("accepted").join(format!("{connector}.json"))
    }

    /// The signature of `connector`'s list `json`: a list signed for one
    /// connector does not verify as another's.
    fn mac(&self, context: &[u8], connector: &str, json: &[u8]) -> Option<Hmac<Sha256>> {
        let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(self.key.as_deref()?).ok()?;
        mac.update(context);
        mac.update(connector.as_bytes());
        mac.update(b"\0");
        mac.update(json);
        Some(mac)
    }

    /// A keyed digest of `bytes` under `context`, with the key that signs the
    /// lists: it stands for them and says nothing of them to whoever does not
    /// hold the key. `None` without the key.
    pub(crate) fn seal(&self, context: &[u8], bytes: &[u8]) -> Option<String> {
        let mac = self.mac(context, "", bytes)?;
        Some(STANDARD.encode(mac.finalize().into_bytes()))
    }

    /// The stored tools of `connector`. No file is an empty list; a file
    /// that cannot be read, does not verify or cannot be parsed is an error
    /// saying so.
    pub fn load(&self, connector: &str) -> Result<Vec<Tool>, String> {
        self.parse(connector)
    }

    /// The stored tools of `connector` with their names and annotations
    /// only, failing as [`Catalog::load`] does. Whole lists take several
    /// megabytes that the process does not give back, so whoever needs no
    /// more than this, such as a daemon at rest, reads them this way.
    pub fn brief(&self, connector: &str) -> Result<Vec<Tool>, String> {
        let tools: Vec<Brief> = self.parse(connector)?;
        let schema = Arc::new(serde_json::Map::new());
        Ok(tools
            .into_iter()
            .map(|brief| {
                let mut tool = Tool::new(brief.name, "", Arc::clone(&schema));
                tool.annotations = brief.annotations;
                tool
            })
            .collect())
    }

    /// The fingerprint each stored tool of `connector` carries, by its name,
    /// read as [`Catalog::brief`] reads: compare them with the accepted ones
    /// of its [`Connector`](crate::settings::Connector) to tell which tools
    /// changed. One stored before fingerprints has none.
    pub fn fingerprints(&self, connector: &str) -> Result<BTreeMap<String, String>, String> {
        let tools: Vec<Brief> = self.parse(connector)?;
        let mut told = BTreeMap::new();
        for brief in tools {
            // Of two tools with one name the first is the one offered.
            if let Some(fingerprint) = brief.fingerprint {
                told.entry(brief.name).or_insert(fingerprint);
            }
        }
        Ok(told)
    }

    fn parse<T: DeserializeOwned>(&self, connector: &str) -> Result<Vec<T>, String> {
        let bytes = match std::fs::read(self.path_of(connector)) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(_) => return Err("its stored tool list could not be read".to_string()),
        };
        // The signature is the first line; the list is everything after it.
        let untrusted = || NOT_TRUSTED.to_string();
        let end = bytes
            .iter()
            .position(|&b| b == b'\n')
            .ok_or_else(untrusted)?;
        let (line, json) = (&bytes[..end], &bytes[end + 1..]);
        let (context, line) = match line.strip_prefix(MASKED) {
            Some(line) => (MASKED_CONTEXT, line),
            None => (CONTEXT, line),
        };
        let claimed = STANDARD.decode(line).map_err(|_| untrusted())?;
        self.mac(context, connector, json)
            .ok_or_else(untrusted)?
            .verify_slice(&claimed)
            .map_err(|_| untrusted())?;
        serde_json::from_slice(json)
            .map_err(|_| "its stored tool list could not be understood".to_string())
    }

    /// The stored tools of `connector`; none, or a file that is not used,
    /// is empty.
    pub fn stored(&self, connector: &str) -> Vec<Tool> {
        self.load(connector).unwrap_or_default()
    }

    /// Replaces the stored tools of `connector`, taken as not masked. The
    /// file is readable by its owner only.
    pub fn store(&self, connector: &str, tools: &[Tool]) -> io::Result<()> {
        self.write(connector, &entries(tools)?)
    }

    fn write(&self, connector: &str, json: &[u8]) -> io::Result<()> {
        let bytes = self.signed(CONTEXT, &[], connector, json)?;
        self.put_back(connector, &bytes)
    }

    /// The bytes of the file that holds `json`, `mark` before its signature.
    fn signed(
        &self,
        context: &[u8],
        mark: &[u8],
        connector: &str,
        json: &[u8],
    ) -> io::Result<Vec<u8>> {
        let mac = self
            .mac(context, connector, json)
            .ok_or_else(|| io::Error::other("the key that signs it is not available"))?;
        let mut bytes = mark.to_vec();
        bytes.extend(STANDARD.encode(mac.finalize().into_bytes()).into_bytes());
        bytes.push(b'\n');
        bytes.extend_from_slice(json);
        Ok(bytes)
    }

    fn masked_file(&self, connector: &str, tools: &[Tool]) -> io::Result<Vec<u8>> {
        self.signed(MASKED_CONTEXT, MASKED, connector, &entries(tools)?)
    }

    /// Replaces the stored tools of `connector` with `tools`, whose secrets
    /// are masked.
    pub(crate) fn store_masked(&self, connector: &str, tools: &[Tool]) -> io::Result<()> {
        let bytes = self.masked_file(connector, tools)?;
        self.put_back(connector, &bytes)
    }

    /// Stores `tools` as [`Catalog::store_masked`] does, only while the file
    /// is still `was`, so what was stored or removed meanwhile stays.
    pub(crate) fn mask_over(&self, connector: &str, was: &[u8], tools: &[Tool]) -> io::Result<()> {
        let bytes = self.masked_file(connector, tools)?;
        let _writing = self.writing();
        match self.file(connector)? {
            Some(now) if now == was => self.replace(connector, &bytes),
            _ => Ok(()),
        }
    }

    /// Whether `connector` has a stored list that is not marked as masked.
    /// Only its first bytes are read.
    pub(crate) fn unmasked(&self, connector: &str) -> bool {
        let mut head = [0; MASKED.len()];
        match std::fs::File::open(self.path_of(connector)) {
            Ok(mut file) => file.read_exact(&mut head).is_err() || head != MASKED,
            Err(_) => false,
        }
    }

    fn writing(&self) -> std::sync::MutexGuard<'_, ()> {
        self.writing.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The stored file of `connector` as it is, or `None` when there is none.
    pub(crate) fn file(&self, connector: &str) -> io::Result<Option<Vec<u8>>> {
        match std::fs::read(self.path_of(connector)) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Writes `bytes`, a whole signed file, as the stored file of
    /// `connector`.
    pub(crate) fn put_back(&self, connector: &str, bytes: &[u8]) -> io::Result<()> {
        let _writing = self.writing();
        self.replace(connector, bytes)
    }

    fn replace(&self, connector: &str, bytes: &[u8]) -> io::Result<()> {
        replace(&self.path_of(connector), bytes)
    }

    /// Keeps each of `tools`, masked, as a version the person accepted of
    /// `connector`'s, beside those `accepted` still names; the others are
    /// dropped. Read only to show what changed, never at rest.
    pub(crate) fn keep(
        &self,
        connector: &str,
        accepted: Option<&BTreeMap<String, String>>,
        tools: &[&Tool],
    ) -> io::Result<()> {
        if tools.is_empty() {
            return Ok(());
        }
        let _writing = self.writing();
        let mut versions = self.versions(connector);
        versions.retain(|was, _| accepted.is_some_and(|a| a.values().any(|v| v == was)));
        for tool in tools {
            versions.insert(gate::fingerprint(tool), gate::version(tool));
        }
        let json = serde_json::to_vec(&versions).map_err(io::Error::other)?;
        replace(&self.kept_path(connector), &json)
    }

    /// The kept version of `connector`'s tool `name` that `fingerprint`
    /// stands for. It needs no signature: one changed on disk stands for
    /// another. Tools that differ only in name share one, so the name is the
    /// one asked for.
    pub(crate) fn kept(&self, connector: &str, name: &str, fingerprint: &str) -> Option<Tool> {
        // Only what the fingerprint covers is shown: nothing else was checked.
        let mut version = gate::version(&self.versions(connector).remove(fingerprint)?);
        version.name = name.to_string().into();
        (gate::fingerprint(&version) == fingerprint).then_some(version)
    }

    /// Every kept version of `connector`'s tools, by fingerprint.
    fn versions(&self, connector: &str) -> BTreeMap<String, Tool> {
        std::fs::read(self.kept_path(connector))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    /// Deletes the stored tools of `connector` and the kept versions; none
    /// stored is no error.
    pub fn remove(&self, connector: &str) -> io::Result<()> {
        let _writing = self.writing();
        let remove = |path: PathBuf| match std::fs::remove_file(path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
        let kept = remove(self.kept_path(connector));
        remove(self.path_of(connector)).and(kept)
    }
}

/// Writes `bytes` as the file at `path`, readable by its owner only.
fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = path.parent().expect("a catalog path has a parent");
    std::fs::create_dir_all(parent)?;
    crate::atomic::write_private(path, bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A catalog under `dir`, signed with one key for every test.
    fn catalog(dir: &Path) -> Catalog {
        use crate::host::MemorySecrets;
        static SECRETS: std::sync::OnceLock<MemorySecrets> = std::sync::OnceLock::new();
        let secrets = SECRETS.get_or_init(|| {
            // Made here, once: tests run at the same time.
            let secrets = MemorySecrets::new();
            crate::settings::signing_key(&secrets).unwrap();
            secrets
        });
        Catalog::open(dir, secrets)
    }

    fn tool(name: &'static str) -> Tool {
        Tool::new(name, "", Arc::new(serde_json::Map::new()))
    }

    #[test]
    fn stored_tools_read_back_and_none_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        assert!(catalog(dir.path()).stored("db").is_empty());
        catalog(dir.path())
            .store("db", &[tool("a"), tool("b")])
            .unwrap();
        let names: Vec<_> = catalog(dir.path())
            .stored("db")
            .iter()
            .map(|t| t.name.to_string())
            .collect();
        assert_eq!(names, ["a", "b"]);
    }

    #[test]
    fn an_unreadable_file_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        catalog(dir.path()).write("db", b"not json").unwrap();
        assert!(catalog(dir.path()).stored("db").is_empty());
    }

    #[test]
    fn load_tells_a_missing_file_from_a_broken_one() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(catalog(dir.path()).load("db").unwrap().len(), 0);
        catalog(dir.path()).write("db", b"not json").unwrap();
        assert_eq!(
            catalog(dir.path()).load("db").unwrap_err(),
            "its stored tool list could not be understood"
        );
        // A directory where the file belongs cannot be read.
        std::fs::create_dir(dir.path().join("tools/dir.json")).unwrap();
        assert!(catalog(dir.path()).load("dir").is_err());
    }

    #[test]
    fn a_brief_has_the_names_and_annotations_without_the_schemas() {
        let dir = tempfile::tempdir().unwrap();
        let mut schema = serde_json::Map::new();
        schema.insert("type".into(), "object".into());
        let read = Tool::new("a", "long text", Arc::new(schema))
            .with_annotations(rmcp::model::ToolAnnotations::new().read_only(true));
        catalog(dir.path())
            .store("db", &[read.clone(), tool("b")])
            .unwrap();
        let brief = catalog(dir.path()).brief("db").unwrap();
        let names: Vec<_> = brief.iter().map(|t| t.name.to_string()).collect();
        assert_eq!(names, ["a", "b"]);
        assert_eq!(brief[0].annotations, read.annotations);
        assert_eq!(brief[1].annotations, None);
        assert!(brief.iter().all(|t| t.input_schema.is_empty()));
    }

    #[test]
    fn a_stored_list_carries_each_fingerprint_where_the_light_reading_sees_it() {
        let dir = tempfile::tempdir().unwrap();
        let catalog = catalog(dir.path());
        let read = Tool::new("a", "long text", Arc::new(serde_json::Map::new()));
        catalog.store("db", std::slice::from_ref(&read)).unwrap();
        let carried = BTreeMap::from([("a".to_string(), crate::gate::fingerprint(&read))]);
        assert_eq!(catalog.fingerprints("db").unwrap(), carried);
        catalog
            .store_masked("db", std::slice::from_ref(&read))
            .unwrap();
        assert_eq!(catalog.fingerprints("db").unwrap(), carried);
        assert_eq!(catalog.load("db").unwrap(), [read]);
    }

    #[test]
    fn of_two_tools_with_one_name_the_first_ones_fingerprint_is_told() {
        let dir = tempfile::tempdir().unwrap();
        let catalog = catalog(dir.path());
        let first = Tool::new("a", "first", Arc::new(serde_json::Map::new()));
        let second = Tool::new("a", "second", Arc::new(serde_json::Map::new()));
        catalog.store("db", &[first.clone(), second]).unwrap();
        let told = catalog.fingerprints("db").unwrap();
        assert_eq!(told["a"], crate::gate::fingerprint(&first));
    }

    #[test]
    fn a_brief_fails_as_a_load_does() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(catalog(dir.path()).brief("db").unwrap().len(), 0);
        for broken in ["not json", r#"[{"name":"a"}]"#] {
            catalog(dir.path()).write("db", broken.as_bytes()).unwrap();
            assert_eq!(
                catalog(dir.path()).brief("db").unwrap_err(),
                catalog(dir.path()).load("db").unwrap_err(),
                "{broken}"
            );
        }
    }

    #[test]
    fn masking_a_list_never_writes_over_a_newer_one_or_brings_one_back() {
        let dir = tempfile::tempdir().unwrap();
        let catalog = catalog(dir.path());
        catalog.store("db", &[tool("old")]).unwrap();
        let was = catalog.file("db").unwrap().unwrap();
        catalog.store_masked("db", &[tool("new")]).unwrap();
        catalog.mask_over("db", &was, &[tool("old")]).unwrap();
        assert_eq!(catalog.load("db").unwrap()[0].name, "new");
        catalog.remove("db").unwrap();
        catalog.mask_over("db", &was, &[tool("old")]).unwrap();
        assert!(catalog.file("db").unwrap().is_none());
    }

    #[test]
    fn a_masked_mark_put_on_an_unmasked_list_is_not_trusted() {
        let dir = tempfile::tempdir().unwrap();
        let catalog = catalog(dir.path());
        catalog.store("db", &[tool("a")]).unwrap();
        let mut bytes = b"2:".to_vec();
        bytes.extend(catalog.file("db").unwrap().unwrap());
        std::fs::write(file(dir.path(), "db"), bytes).unwrap();
        assert_eq!(catalog.load("db").unwrap_err(), NOT_TRUSTED);
    }

    #[test]
    fn storing_leaves_no_temporary_file() {
        let dir = tempfile::tempdir().unwrap();
        catalog(dir.path()).store("db", &[tool("a")]).unwrap();
        catalog(dir.path()).store("db", &[tool("b")]).unwrap();
        let names: Vec<_> = std::fs::read_dir(dir.path().join("tools"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["db.json"]);
    }

    #[cfg(unix)]
    #[test]
    fn the_file_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        catalog(dir.path()).store("db", &[tool("a")]).unwrap();
        let mode = std::fs::metadata(dir.path().join("tools/db.json"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    fn file(dir: &Path, connector: &str) -> PathBuf {
        dir.join("tools").join(format!("{connector}.json"))
    }

    #[test]
    fn a_list_changed_on_disk_is_not_trusted() {
        let dir = tempfile::tempdir().unwrap();
        let catalog = catalog(dir.path());
        catalog.store("db", &[tool("write")]).unwrap();
        let path = file(dir.path(), "db");
        let text = std::fs::read_to_string(&path).unwrap();
        let read_only = text.replace(
            r#""name":"write""#,
            r#""name":"write","annotations":{"readOnlyHint":true}"#,
        );
        assert_ne!(read_only, text);
        std::fs::write(&path, read_only).unwrap();
        for read in [Catalog::load, Catalog::brief] {
            assert_eq!(read(&catalog, "db").unwrap_err(), NOT_TRUSTED);
        }
        assert!(catalog.stored("db").is_empty());
    }

    #[test]
    fn a_list_with_no_signature_is_not_trusted() {
        let dir = tempfile::tempdir().unwrap();
        let catalog = catalog(dir.path());
        std::fs::create_dir_all(dir.path().join("tools")).unwrap();
        let unsigned = serde_json::to_vec(&[tool("a")]).unwrap();
        std::fs::write(file(dir.path(), "db"), &unsigned).unwrap();
        assert_eq!(catalog.load("db").unwrap_err(), NOT_TRUSTED);
        // Nor with a first line that is no signature of it.
        let mut bytes = b"AAAA\n".to_vec();
        bytes.extend_from_slice(&unsigned);
        std::fs::write(file(dir.path(), "db"), bytes).unwrap();
        assert_eq!(catalog.load("db").unwrap_err(), NOT_TRUSTED);
    }

    #[test]
    fn one_connectors_list_is_not_trusted_as_anothers() {
        let dir = tempfile::tempdir().unwrap();
        let catalog = catalog(dir.path());
        catalog.store("db", &[tool("a")]).unwrap();
        std::fs::copy(file(dir.path(), "db"), file(dir.path(), "api")).unwrap();
        assert_eq!(catalog.load("db").unwrap().len(), 1);
        assert_eq!(catalog.load("api").unwrap_err(), NOT_TRUSTED);
    }

    #[test]
    fn a_list_signed_with_another_key_is_not_trusted() {
        let dir = tempfile::tempdir().unwrap();
        catalog(dir.path()).store("db", &[tool("a")]).unwrap();
        let other = Catalog::open(dir.path(), &crate::host::MemorySecrets::new());
        assert_eq!(other.load("db").unwrap_err(), NOT_TRUSTED);
    }

    #[test]
    fn without_a_key_nothing_is_stored_or_trusted() {
        let dir = tempfile::tempdir().unwrap();
        catalog(dir.path()).store("db", &[tool("a")]).unwrap();
        let secrets = crate::host::MemorySecrets::new();
        secrets.put(crate::host::SETTINGS_KEY, "not a key").unwrap();
        let keyless = Catalog::open(dir.path(), &secrets);
        assert_eq!(keyless.load("db").unwrap_err(), NOT_TRUSTED);
        assert!(keyless.store("api", &[tool("a")]).is_err());
        assert!(!file(dir.path(), "api").exists());
    }
}

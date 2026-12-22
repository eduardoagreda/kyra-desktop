//! The tool lists each connector last reported, kept on disk so the listing
//! never has to start a server. Each file is signed with the key that signs
//! the settings: whether a tool asks the person first is read from here, so
//! a list that does not verify is never used.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use hmac::{Hmac, KeyInit, Mac};
use rmcp::model::{Tool, ToolAnnotations};
use serde::de::{DeserializeOwned, IgnoredAny};
use serde::Deserialize;
use sha2::Sha256;

use crate::host::Secrets;

/// Why a stored list that does not verify is not used.
pub const NOT_TRUSTED: &str = "its stored tool list could not be trusted";

/// Signed ahead of the connector's name and its list, so nothing else the
/// key signs can pass for a tool list.
const CONTEXT: &[u8] = b"kyra-mcp-proxy tools 1\0";

/// What a tool is known by, read past the rest of it.
#[derive(Deserialize)]
struct Brief {
    name: String,
    annotations: Option<ToolAnnotations>,
    /// Required, as in a whole tool, and skipped.
    #[serde(rename = "inputSchema")]
    _input_schema: IgnoredAny,
}

/// The stored tool lists under one directory, and the key that signs them.
#[derive(Clone)]
pub struct Catalog {
    dir: PathBuf,
    /// `None` when the key could not be read or made: nothing verifies and
    /// nothing is stored.
    key: Option<Arc<[u8]>>,
}

impl Catalog {
    /// The lists under `dir`, signed with the key in `secrets`, which is
    /// made if there is none. Reads the secrets once, here.
    pub fn open(dir: &Path, secrets: &dyn Secrets) -> Catalog {
        Catalog {
            dir: dir.to_path_buf(),
            key: crate::settings::signing_key(secrets).map(Arc::from),
        }
    }

    fn path_of(&self, connector: &str) -> PathBuf {
        self.dir.join("tools").join(format!("{connector}.json"))
    }

    /// The signature of `connector`'s list `json`: a list signed for one
    /// connector does not verify as another's.
    fn mac(&self, connector: &str, json: &[u8]) -> Option<Hmac<Sha256>> {
        let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(self.key.as_deref()?).ok()?;
        mac.update(CONTEXT);
        mac.update(connector.as_bytes());
        mac.update(b"\0");
        mac.update(json);
        Some(mac)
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
        let claimed = STANDARD.decode(line).map_err(|_| untrusted())?;
        self.mac(connector, json)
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

    /// Replaces the stored tools of `connector`. The file is readable by
    /// its owner only.
    pub fn store(&self, connector: &str, tools: &[Tool]) -> io::Result<()> {
        let json = serde_json::to_vec(tools).map_err(io::Error::other)?;
        self.write(connector, &json)
    }

    fn write(&self, connector: &str, json: &[u8]) -> io::Result<()> {
        let mac = self
            .mac(connector, json)
            .ok_or_else(|| io::Error::other("the key that signs it is not available"))?;
        let mut bytes = STANDARD.encode(mac.finalize().into_bytes()).into_bytes();
        bytes.push(b'\n');
        bytes.extend_from_slice(json);
        self.put_back(connector, &bytes)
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
        let path = self.path_of(connector);
        let parent = path.parent().expect("a tools path has a parent");
        std::fs::create_dir_all(parent)?;
        crate::atomic::write_private(&path, bytes)
    }

    /// Deletes the stored tools of `connector`; none stored is no error.
    pub fn remove(&self, connector: &str) -> io::Result<()> {
        match std::fs::remove_file(self.path_of(connector)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }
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

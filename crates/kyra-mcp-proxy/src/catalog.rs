//! The tool lists each connector last reported, kept on disk so the listing
//! never has to start a server.

use std::io;
use std::path::{Path, PathBuf};

use rmcp::model::Tool;

fn path_of(dir: &Path, connector: &str) -> PathBuf {
    dir.join("tools").join(format!("{connector}.json"))
}

/// The stored tools of `connector`. No file is an empty list; a file that
/// exists but cannot be read or parsed is an error saying so.
pub fn load(dir: &Path, connector: &str) -> Result<Vec<Tool>, String> {
    match std::fs::read(path_of(dir, connector)) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|_| "its stored tool list could not be understood".to_string()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(_) => Err("its stored tool list could not be read".to_string()),
    }
}

/// The stored tools of `connector`; none, or an unreadable file, is empty.
pub fn stored(dir: &Path, connector: &str) -> Vec<Tool> {
    load(dir, connector).unwrap_or_default()
}

/// Replaces the stored tools of `connector`. The file is readable by its owner only.
pub fn store(dir: &Path, connector: &str, tools: &[Tool]) -> io::Result<()> {
    let path = path_of(dir, connector);
    let parent = path.parent().expect("a tools path has a parent");
    std::fs::create_dir_all(parent)?;
    let bytes = serde_json::to_vec(tools).map_err(io::Error::other)?;
    crate::atomic::write_private(&path, &bytes)
}

/// Deletes the stored tools of `connector`; none stored is no error.
pub fn remove(dir: &Path, connector: &str) -> io::Result<()> {
    match std::fs::remove_file(path_of(dir, connector)) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn tool(name: &'static str) -> Tool {
        Tool::new(name, "", Arc::new(serde_json::Map::new()))
    }

    #[test]
    fn stored_tools_read_back_and_none_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        assert!(stored(dir.path(), "db").is_empty());
        store(dir.path(), "db", &[tool("a"), tool("b")]).unwrap();
        let names: Vec<_> = stored(dir.path(), "db")
            .iter()
            .map(|t| t.name.to_string())
            .collect();
        assert_eq!(names, ["a", "b"]);
    }

    #[test]
    fn an_unreadable_file_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("tools")).unwrap();
        std::fs::write(dir.path().join("tools/db.json"), b"not json").unwrap();
        assert!(stored(dir.path(), "db").is_empty());
    }

    #[test]
    fn load_tells_a_missing_file_from_a_broken_one() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(load(dir.path(), "db").unwrap().len(), 0);
        std::fs::create_dir_all(dir.path().join("tools")).unwrap();
        std::fs::write(dir.path().join("tools/db.json"), b"not json").unwrap();
        assert!(load(dir.path(), "db").is_err());
        // A directory where the file belongs cannot be read.
        std::fs::create_dir(dir.path().join("tools/dir.json")).unwrap();
        assert!(load(dir.path(), "dir").is_err());
    }

    #[test]
    fn storing_leaves_no_temporary_file() {
        let dir = tempfile::tempdir().unwrap();
        store(dir.path(), "db", &[tool("a")]).unwrap();
        store(dir.path(), "db", &[tool("b")]).unwrap();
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
        store(dir.path(), "db", &[tool("a")]).unwrap();
        let mode = std::fs::metadata(dir.path().join("tools/db.json"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}

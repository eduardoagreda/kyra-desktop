//! The tool lists each connector last reported, kept on disk so the listing
//! never has to start a server.

use std::io::{self, Write};
use std::path::{Path, PathBuf};

use rmcp::model::Tool;

fn path_of(dir: &Path, connector: &str) -> PathBuf {
    dir.join("tools").join(format!("{connector}.json"))
}

/// The stored tools of `connector`; none, or an unreadable file, is empty.
pub fn stored(dir: &Path, connector: &str) -> Vec<Tool> {
    std::fs::read(path_of(dir, connector))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// Replaces the stored tools of `connector`. The file is readable by its owner only.
pub fn store(dir: &Path, connector: &str, tools: &[Tool]) -> io::Result<()> {
    let path = path_of(dir, connector);
    let parent = path.parent().expect("a tools path has a parent");
    std::fs::create_dir_all(parent)?;
    let bytes = serde_json::to_vec(tools).map_err(io::Error::other)?;
    let tmp = path.with_extension("json.tmp");
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&tmp)?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&tmp, &path)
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

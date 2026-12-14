//! The lane list in `KYRA_HOME/sessions.json`, kept so a later plan can resume agents.

use kyra_protocol::SessionInfo;
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;

const FILE: &str = "sessions.json";
const TMP: &str = "sessions.json.tmp";
const VERSION: u32 = 1;

#[derive(Serialize)]
struct SnapshotRef<'a> {
    version: u32,
    sessions: &'a [SessionInfo],
}

#[derive(Deserialize)]
struct Snapshot {
    version: u32,
    sessions: Vec<SessionInfo>,
}

/// Writes `sessions.json.tmp` (0600), fsyncs it, renames it over `sessions.json`, fsyncs the directory.
pub fn write_snapshot(home: &Path, sessions: &[SessionInfo]) -> io::Result<()> {
    let bytes = serde_json::to_vec(&SnapshotRef {
        version: VERSION,
        sessions,
    })
    .map_err(io::Error::other)?;
    let tmp = home.join(TMP);
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)?;
    // `mode` only applies on creation; a stale tmp may carry looser bits.
    file.set_permissions(fs::Permissions::from_mode(0o600))?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    fs::rename(&tmp, home.join(FILE))?;
    File::open(home)?.sync_all()
}

/// A missing file is a first run; a corrupt one warns (path only, never contents). Both give `vec![]`.
pub fn read_snapshot(home: &Path) -> Vec<SessionInfo> {
    let path = home.join(FILE);
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return vec![],
        Err(error) => {
            eprintln!("kyra-sessiond: cannot read {}: {error}", path.display());
            return vec![];
        }
    };
    match serde_json::from_slice::<Snapshot>(&bytes) {
        Ok(snapshot) if snapshot.version == VERSION => snapshot.sessions,
        Ok(snapshot) => {
            eprintln!(
                "kyra-sessiond: ignoring {}: unsupported version {}",
                path.display(),
                snapshot.version
            );
            vec![]
        }
        Err(_) => {
            eprintln!("kyra-sessiond: ignoring corrupt {}", path.display());
            vec![]
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kyra_protocol::SessionStatus;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    fn info(id: &str, status: SessionStatus) -> SessionInfo {
        SessionInfo {
            id: id.to_string(),
            command: vec!["sh".into(), "-c".into(), "echo hi".into()],
            cwd: PathBuf::from("/tmp/work"),
            created_at: "2026-12-14T10:00:00Z".to_string(),
            status,
        }
    }

    fn two() -> Vec<SessionInfo> {
        vec![
            info("a", SessionStatus::Running),
            info("b", SessionStatus::Exited { code: Some(3) }),
        ]
    }

    #[test]
    fn the_snapshot_round_trips() {
        let home = tempfile::tempdir().expect("tempdir");
        write_snapshot(home.path(), &two()).expect("write");
        assert_eq!(read_snapshot(home.path()), two());
    }

    #[test]
    fn a_corrupt_snapshot_reads_as_empty() {
        let home = tempfile::tempdir().expect("tempdir");
        fs::write(home.path().join("sessions.json"), "{not json").expect("seed");
        assert_eq!(read_snapshot(home.path()), vec![]);
    }

    #[test]
    fn a_missing_snapshot_reads_as_empty() {
        let home = tempfile::tempdir().expect("tempdir");
        assert_eq!(read_snapshot(home.path()), vec![]);
    }

    #[test]
    fn a_crash_mid_write_leaves_the_previous_snapshot() {
        let home = tempfile::tempdir().expect("tempdir");
        write_snapshot(home.path(), &two()).expect("write");
        fs::write(home.path().join("sessions.json.tmp"), "{garbage").expect("stale tmp");
        assert_eq!(read_snapshot(home.path()), two());
    }

    #[test]
    fn a_stale_tmp_does_not_break_the_next_write() {
        let home = tempfile::tempdir().expect("tempdir");
        fs::write(home.path().join("sessions.json.tmp"), "x".repeat(10_000)).expect("stale tmp");
        write_snapshot(home.path(), &two()).expect("write");
        assert_eq!(read_snapshot(home.path()), two());
    }

    #[test]
    fn the_snapshot_is_owner_only() {
        let home = tempfile::tempdir().expect("tempdir");
        write_snapshot(home.path(), &two()).expect("write");
        let mode = fs::metadata(home.path().join("sessions.json"))
            .expect("metadata")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}

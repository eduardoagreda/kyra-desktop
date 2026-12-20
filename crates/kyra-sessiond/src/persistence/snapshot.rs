//! The lane list in `KYRA_HOME/sessions.json`, kept so a later plan can resume agents.

use kyra_protocol::SessionInfo;
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

const FILE: &str = "sessions.json";
const PREV: &str = "sessions.prev.json";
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

/// Where the snapshot lives, for callers that log a failed write.
pub fn snapshot_path(home: &Path) -> PathBuf {
    home.join(FILE)
}

enum Loaded {
    Missing,
    Sessions(Vec<SessionInfo>),
    Unusable(String),
}

fn load(path: &Path) -> Loaded {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Loaded::Missing,
        Err(error) => return Loaded::Unusable(format!("cannot read: {error}")),
    };
    match serde_json::from_slice::<Snapshot>(&bytes) {
        Ok(snapshot) if snapshot.version == VERSION => Loaded::Sessions(snapshot.sessions),
        Ok(snapshot) => Loaded::Unusable(format!("unsupported version {}", snapshot.version)),
        Err(_) => Loaded::Unusable("corrupt".to_string()),
    }
}

/// A missing file is a first run; an unusable one warns (path only, never contents). Both give `vec![]`.
pub fn read_snapshot(home: &Path) -> Vec<SessionInfo> {
    let path = snapshot_path(home);
    match load(&path) {
        Loaded::Sessions(sessions) => sessions,
        Loaded::Missing => vec![],
        Loaded::Unusable(why) => {
            crate::daemon_log!("ignoring {}: {why}", path.display());
            vec![]
        }
    }
}

/// Run once at startup, before the first write: moves a snapshot worth keeping to `sessions.prev.json`
/// (0600). An empty or missing one leaves any existing prev alone; an unusable one is kept, never overwritten.
pub fn preserve_previous(home: &Path) -> io::Result<()> {
    let path = snapshot_path(home);
    match load(&path) {
        Loaded::Missing => return Ok(()),
        Loaded::Sessions(sessions) if sessions.is_empty() => return Ok(()),
        Loaded::Sessions(_) => {}
        Loaded::Unusable(why) => {
            crate::daemon_log!("keeping {} as previous: {why}", path.display());
        }
    }
    let prev = home.join(PREV);
    fs::rename(&path, &prev)?;
    fs::set_permissions(&prev, fs::Permissions::from_mode(0o600))?;
    File::open(home)?.sync_all()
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
            live_cwd: None,
            foreground: None,
            git: None,
            agent: None,
            title: None,
        }
    }

    fn two() -> Vec<SessionInfo> {
        vec![
            info("a", SessionStatus::Running),
            info("b", SessionStatus::Exited { code: Some(3) }),
        ]
    }

    #[test]
    fn a_titled_session_round_trips() {
        let home = tempfile::tempdir().expect("tempdir");
        let titled = vec![SessionInfo {
            title: Some("Report".into()),
            ..info("a", SessionStatus::Running)
        }];
        write_snapshot(home.path(), &titled).expect("write");
        assert_eq!(read_snapshot(home.path()), titled);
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

    fn prev(home: &Path) -> PathBuf {
        home.join("sessions.prev.json")
    }

    fn mode_of(path: &Path) -> u32 {
        fs::metadata(path).expect("metadata").permissions().mode() & 0o777
    }

    #[test]
    fn a_stale_loose_tmp_still_ends_owner_only() {
        let home = tempfile::tempdir().expect("tempdir");
        let tmp = home.path().join("sessions.json.tmp");
        fs::write(&tmp, "x").expect("stale tmp");
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o644)).expect("loosen");
        write_snapshot(home.path(), &two()).expect("write");
        assert_eq!(mode_of(&home.path().join("sessions.json")), 0o600);
    }

    #[test]
    fn an_unsupported_version_reads_as_empty() {
        let home = tempfile::tempdir().expect("tempdir");
        let body = r#"{"version":2,"sessions":[]}"#;
        fs::write(home.path().join("sessions.json"), body).expect("seed");
        assert_eq!(read_snapshot(home.path()), vec![]);
        let one = serde_json::to_string(&SnapshotRef {
            version: 2,
            sessions: &two(),
        })
        .expect("json");
        fs::write(home.path().join("sessions.json"), one).expect("seed");
        assert_eq!(read_snapshot(home.path()), vec![]);
    }

    #[test]
    fn a_non_empty_snapshot_becomes_the_previous_one() {
        let home = tempfile::tempdir().expect("tempdir");
        write_snapshot(home.path(), &two()).expect("write");
        preserve_previous(home.path()).expect("preserve");
        assert!(!home.path().join("sessions.json").exists());
        let kept = fs::read(prev(home.path())).expect("prev");
        let parsed: Snapshot = serde_json::from_slice(&kept).expect("valid");
        assert_eq!(parsed.sessions, two());
        assert_eq!(mode_of(&prev(home.path())), 0o600);
    }

    #[test]
    fn an_empty_or_missing_snapshot_never_clobbers_the_previous_one() {
        let home = tempfile::tempdir().expect("tempdir");
        write_snapshot(home.path(), &two()).expect("write");
        preserve_previous(home.path()).expect("first");
        preserve_previous(home.path()).expect("missing");
        write_snapshot(home.path(), &[]).expect("write empty");
        preserve_previous(home.path()).expect("empty");
        let parsed: Snapshot =
            serde_json::from_slice(&fs::read(prev(home.path())).expect("prev")).expect("valid");
        assert_eq!(parsed.sessions, two());
        assert!(home.path().join("sessions.json").exists());
    }

    #[test]
    fn a_corrupt_snapshot_is_preserved_as_previous() {
        let home = tempfile::tempdir().expect("tempdir");
        let path = home.path().join("sessions.json");
        fs::write(&path, "{not json").expect("seed");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).expect("loosen");
        preserve_previous(home.path()).expect("preserve");
        assert_eq!(
            fs::read_to_string(prev(home.path())).expect("prev"),
            "{not json"
        );
        assert!(!path.exists());
        assert_eq!(mode_of(&prev(home.path())), 0o600);
    }
}

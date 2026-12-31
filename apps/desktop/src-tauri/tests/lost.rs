//! Lost sessions: what the app keeps of the session service's previous list, and what it never touches.
#![cfg(unix)]

use kyra_desktop_lib::lost::{collect, dismiss, FILE};
use kyra_protocol::{SessionInfo, SessionStatus};
use std::fs;
use std::path::Path;

fn info(id: &str, running: bool) -> SessionInfo {
    SessionInfo {
        id: id.into(),
        command: vec!["/bin/zsh".into(), "-l".into()],
        cwd: format!("/work/{id}").into(),
        created_at: "2026-12-14T09:00:00Z".into(),
        status: if running {
            SessionStatus::Running
        } else {
            SessionStatus::Exited { code: Some(0) }
        },
        live_cwd: None,
        foreground: None,
        git: None,
        agent: None,
        title: None,
    }
}

/// The daemon's previous list, as it writes it.
fn write_prev(home: &Path, sessions: &[SessionInfo]) {
    let body = serde_json::json!({ "version": 1, "sessions": sessions });
    fs::write(home.join("sessions.prev.json"), body.to_string()).expect("seed prev");
}

fn ids(list: &[SessionInfo]) -> Vec<&str> {
    list.iter().map(|s| s.id.as_str()).collect()
}

struct Folders {
    _root: tempfile::TempDir,
    home: std::path::PathBuf,
    config: std::path::PathBuf,
}

fn folders() -> Folders {
    let root = tempfile::tempdir().expect("tempdir");
    let home = root.path().join("data");
    let config = root.path().join("cfg");
    fs::create_dir_all(&home).expect("home");
    Folders {
        home,
        config,
        _root: root,
    }
}

#[test]
fn running_sessions_of_the_previous_list_are_lost_and_exited_ones_are_not() {
    let f = folders();
    write_prev(
        &f.home,
        &[info("a", true), info("b", false), info("c", true)],
    );
    let lost = collect(&f.home, &f.config, &[]).expect("collect");
    assert_eq!(ids(&lost), ["a", "c"]);
    assert_eq!(lost[0].cwd, Path::new("/work/a"));
}

#[test]
fn a_session_the_daemon_still_has_is_not_lost() {
    let f = folders();
    write_prev(&f.home, &[info("a", true), info("b", true)]);
    let lost = collect(&f.home, &f.config, &["b".to_string()]).expect("collect");
    assert_eq!(ids(&lost), ["a"]);
}

#[test]
fn they_survive_a_second_restart_that_replaces_the_previous_file() {
    let f = folders();
    write_prev(&f.home, &[info("a", true)]);
    collect(&f.home, &f.config, &[]).expect("first");
    // The service restarted again: its previous list now holds only what ran in between.
    write_prev(&f.home, &[info("n", true)]);
    let lost = collect(&f.home, &f.config, &[]).expect("second");
    assert_eq!(ids(&lost), ["a", "n"]);
    fs::remove_file(f.home.join("sessions.prev.json")).expect("gone");
    assert_eq!(
        ids(&collect(&f.home, &f.config, &[]).expect("third")),
        ["a", "n"]
    );
}

#[test]
fn a_dismissed_one_never_comes_back_while_the_previous_file_still_lists_it() {
    let f = folders();
    write_prev(&f.home, &[info("a", true), info("b", true)]);
    collect(&f.home, &f.config, &[]).expect("first");
    dismiss(&f.config, "a").expect("dismiss");
    let lost = collect(&f.home, &f.config, &[]).expect("again");
    assert_eq!(ids(&lost), ["b"]);
    // Even a file the service wrote anew, with it still in.
    write_prev(&f.home, &[info("a", true), info("b", true)]);
    assert_eq!(
        ids(&collect(&f.home, &f.config, &[]).expect("later")),
        ["b"]
    );
    // Dismissing one that was never listed is not an error and keeps it away too.
    dismiss(&f.config, "z").expect("unknown");
    write_prev(&f.home, &[info("z", true)]);
    assert_eq!(ids(&collect(&f.home, &f.config, &[]).expect("z")), ["b"]);
}

#[test]
fn a_missing_or_damaged_file_gives_the_accumulated_list_without_error() {
    let f = folders();
    assert!(collect(&f.home, &f.config, &[])
        .expect("none at all")
        .is_empty());
    write_prev(&f.home, &[info("a", true)]);
    collect(&f.home, &f.config, &[]).expect("first");
    for body in ["{not json", "[]", r#"{"version":9,"sessions":[]}"#] {
        fs::write(f.home.join("sessions.prev.json"), body).expect("seed");
        assert_eq!(ids(&collect(&f.home, &f.config, &[]).expect(body)), ["a"]);
    }
    // A damaged list of the app's own is set aside, not erased by the next save.
    fs::write(f.config.join(FILE), "{broken").expect("seed own");
    assert!(collect(&f.home, &f.config, &[]).expect("own").is_empty());
    assert_eq!(
        fs::read_to_string(f.config.join("lost.damaged.json")).expect("kept"),
        "{broken"
    );
}

#[test]
fn the_daemons_file_is_never_modified() {
    let f = folders();
    write_prev(&f.home, &[info("a", true), info("b", false)]);
    let before = fs::read(f.home.join("sessions.prev.json")).expect("read");
    collect(&f.home, &f.config, &[]).expect("collect");
    dismiss(&f.config, "a").expect("dismiss");
    collect(&f.home, &f.config, &["b".to_string()]).expect("again");
    assert_eq!(
        fs::read(f.home.join("sessions.prev.json")).expect("read"),
        before
    );
    let mut names: Vec<_> = fs::read_dir(&f.home)
        .expect("dir")
        .map(|e| e.expect("entry").file_name())
        .collect();
    names.sort();
    assert_eq!(names, ["sessions.prev.json"]);
}

#[test]
fn the_list_is_private_to_the_owner() {
    use std::os::unix::fs::PermissionsExt;
    let f = folders();
    write_prev(&f.home, &[info("a", true)]);
    collect(&f.home, &f.config, &[]).expect("collect");
    let mode = fs::metadata(f.config.join(FILE))
        .expect("meta")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o600);
}

//! "New terminal" against the real daemon: the typed folder is resolved before the daemon sees it.
#![cfg(unix)]

use kyra_desktop_lib::commands::session::{create_session, CommandError};
use kyra_desktop_lib::daemon::DaemonClient;
use kyra_protocol::{Message, Request};
use std::path::{Path, PathBuf};

mod common;
use common::{sessiond_bin, sleep_spec, Cleanup};

fn spec_in(cwd: &str) -> kyra_protocol::SpawnSpec {
    kyra_protocol::SpawnSpec {
        cwd: PathBuf::from(cwd),
        ..sleep_spec()
    }
}

fn session_count(client: &DaemonClient) -> usize {
    match client.request(Request::List).expect("list") {
        Message::Sessions(list) => list.len(),
        other => panic!("expected Sessions, got {other:?}"),
    }
}

/// A daemon plus a throwaway "home" holding `proj/`.
fn setup() -> (Cleanup, DaemonClient, tempfile::TempDir, PathBuf) {
    let mut cleanup = Cleanup::new();
    let client = DaemonClient::connect_or_spawn(&cleanup.home, &sessiond_bin()).expect("spawn");
    cleanup.pids.extend(client.spawned_pid());
    let home_dir = tempfile::tempdir().expect("home");
    let home = home_dir.path().canonicalize().expect("canonical");
    std::fs::create_dir(home.join("proj")).expect("proj");
    (cleanup, client, home_dir, home)
}

#[test]
fn a_relative_folder_that_exists_under_home_opens_there_and_the_lane_shows_it_absolute() {
    let (_cleanup, client, _home_dir, home) = setup();
    let info = create_session(&client, spec_in(" proj "), Some(&home)).expect("created");
    assert_eq!(info.cwd, home.join("proj"));
    assert!(info.cwd.is_absolute());
    assert_eq!(session_count(&client), 1);
    let _ = client.request(Request::Kill { id: info.id });
}

#[test]
fn a_relative_folder_that_does_not_exist_is_refused_naming_the_resolved_path() {
    let (_cleanup, client, _home_dir, home) = setup();
    let error = create_session(&client, spec_in("proj/../nope"), Some(&home)).expect_err("refused");
    let expected = format!("Folder not found: {}", home.join("nope").display());
    assert_eq!(
        serde_json::to_value(CommandError::from(error)).expect("json"),
        serde_json::json!({ "code": "bad_cwd", "message": expected })
    );
    assert_eq!(session_count(&client), 0);
}

#[test]
fn an_absolute_folder_opens_unchanged() {
    let (_cleanup, client, _home_dir, home) = setup();
    let absolute = home.join("proj");
    let info = create_session(
        &client,
        spec_in(&absolute.to_string_lossy()),
        Some(Path::new("/elsewhere")),
    )
    .expect("created");
    assert_eq!(info.cwd, absolute);
    assert_eq!(session_count(&client), 1);
    let _ = client.request(Request::Kill { id: info.id });
}

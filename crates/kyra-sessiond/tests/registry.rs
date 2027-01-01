use kyra_protocol::{SessionInfo, SessionStatus, SpawnSpec};
use kyra_sessiond::sessions::{Registry, RegistryError};
use std::collections::BTreeMap;
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::Duration;

const DEADLINE: Duration = Duration::from_secs(5);

/// The folder the lanes of these tests begin in.
fn lane_folder() -> std::path::PathBuf {
    if cfg!(unix) {
        "/tmp".into()
    } else {
        std::env::temp_dir()
    }
}

fn spec(command: &[&str]) -> SpawnSpec {
    SpawnSpec {
        command: command.iter().map(|s| s.to_string()).collect(),
        cwd: lane_folder(),
        env: BTreeMap::new(),
        cols: 80,
        rows: 24,
        title: None,
    }
}

fn subscribe(registry: &Registry) -> Receiver<Vec<SessionInfo>> {
    let (tx, rx) = channel();
    registry.on_change(Box::new(move |list| {
        let _ = tx.send(list);
    }));
    rx
}

fn next(rx: &Receiver<Vec<SessionInfo>>) -> Vec<SessionInfo> {
    rx.recv_timeout(DEADLINE).expect("change notification")
}

#[test]
fn on_change_reports_the_full_list_after_create_and_exit() {
    let registry = Registry::new();
    let rx = subscribe(&registry);
    let first = registry
        .create(spec(&["sh", "-c", "sleep 0.3; exit 2"]))
        .expect("create");
    let second = registry.create(spec(&["sleep", "30"])).expect("create");

    // Drain until the first session's exit shows up in a full two-element list.
    let latest = loop {
        let list = next(&rx);
        let exited = list
            .iter()
            .any(|s| s.id == first.id && s.status == SessionStatus::Exited { code: Some(2) });
        if exited && list.len() == 2 {
            break list;
        }
    };
    assert!(latest
        .iter()
        .any(|s| s.id == second.id && s.status == SessionStatus::Running));
    registry.kill(&second.id).expect("kill");
}

#[test]
fn on_change_fires_right_after_a_create() {
    let registry = Registry::new();
    let rx = subscribe(&registry);
    let info = registry.create(spec(&["sleep", "30"])).expect("create");
    let list = rx
        .recv_timeout(Duration::from_millis(200))
        .expect("notified by the create itself");
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].id, info.id);
    registry.kill(&info.id).expect("kill");
}

#[test]
fn on_change_fires_right_after_a_kill_request() {
    let registry = Registry::new();
    // Ignores SIGHUP, so the exit only lands after the 500 ms SIGKILL escalation.
    let info = registry
        .create(spec(&["sh", "-c", "trap '' HUP; sleep 30"]))
        .expect("create");
    std::thread::sleep(Duration::from_millis(300));
    let rx = subscribe(&registry);
    registry.kill(&info.id).expect("kill");
    let list = rx
        .recv_timeout(Duration::from_millis(200))
        .expect("notified by the kill itself");
    assert_eq!(list.len(), 1);
}

#[test]
fn a_subscriber_that_never_reads_does_not_stall_the_session() {
    let registry = Registry::new();
    let rx = subscribe(&registry);
    let info = registry
        .create(spec(&[
            "sh",
            "-c",
            "sleep 0.3; head -c 3000000 /dev/zero | tr '\\0' x",
        ]))
        .expect("create");
    let attached = registry.attach(&info.id).expect("attach").live;
    // Never read `attached`: the session must still reach Exited.
    loop {
        let list = next(&rx);
        if list
            .iter()
            .all(|s| matches!(s.status, SessionStatus::Exited { .. }))
        {
            break;
        }
    }
    drop(attached);
}

#[test]
fn attach_to_an_unknown_id_is_a_typed_error() {
    let registry = Registry::new();
    assert!(registry.attach("nope").is_err());
}

#[test]
fn a_listener_may_register_another_listener_without_deadlock() {
    let registry = Registry::new();
    let (tx, rx) = channel();
    let inner = Arc::clone(&registry);
    registry.on_change(Box::new(move |_| {
        inner.on_change(Box::new(|_| {}));
        let _ = tx.send(());
    }));
    // Off-thread, so a deadlock fails the bounded wait below instead of hanging the test.
    let creator = Arc::clone(&registry);
    std::thread::spawn(move || creator.create(spec(&["sleep", "30"])));
    rx.recv_timeout(Duration::from_secs(2))
        .expect("listener ran to completion");
}

/// Waits until `id` is listed as exited.
fn wait_exited(registry: &Registry, id: &str) {
    let start = std::time::Instant::now();
    while !registry
        .list()
        .iter()
        .any(|s| s.id == id && matches!(s.status, SessionStatus::Exited { .. }))
    {
        assert!(start.elapsed() < DEADLINE, "session {id} never exited");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn forgetting_an_exited_session_removes_exactly_it() {
    let registry = Registry::new();
    let done = registry
        .create(spec(&["sh", "-c", "exit 0"]))
        .expect("create");
    let live = registry.create(spec(&["sleep", "30"])).expect("create");
    wait_exited(&registry, &done.id);
    assert_eq!(registry.list().len(), 2);
    registry.forget(&done.id).expect("forget");
    let left = registry.list();
    assert_eq!(left.len(), 1);
    assert_eq!(left.iter().filter(|s| s.id == live.id).count(), 1);
    registry.kill(&live.id).expect("kill");
}

#[test]
fn forgetting_a_running_session_is_refused_and_keeps_it() {
    let registry = Registry::new();
    let live = registry.create(spec(&["sleep", "30"])).expect("create");
    let error = registry
        .forget(&live.id)
        .expect_err("a running session is kept");
    assert!(matches!(error, RegistryError::StillRunning(ref id) if *id == live.id));
    assert_eq!(
        registry.list().iter().filter(|s| s.id == live.id).count(),
        1
    );
    registry.kill(&live.id).expect("kill");
}

#[test]
fn forgetting_an_unknown_session_is_unknown_session() {
    let registry = Registry::new();
    let error = registry.forget("nope").expect_err("nothing to forget");
    assert!(matches!(error, RegistryError::UnknownSession(ref id) if id == "nope"));
}

fn spec_in(cwd: &std::path::Path, command: &[&str]) -> SpawnSpec {
    SpawnSpec {
        cwd: cwd.to_path_buf(),
        ..spec(command)
    }
}

/// Counts change notifications that arrive within a short window.
fn notifications_within(rx: &Receiver<Vec<SessionInfo>>, window: Duration) -> usize {
    let mut count = 0;
    while rx.recv_timeout(window).is_ok() {
        count += 1;
    }
    count
}

fn assert_bad_cwd(error: RegistryError, cwd: &std::path::Path) {
    assert!(matches!(error, RegistryError::BadCwd(ref path) if path == cwd));
    assert_eq!(
        error.to_string(),
        format!("Folder not found: {}", cwd.display())
    );
}

#[test]
fn a_missing_folder_is_refused_with_no_session_and_no_notification() {
    let registry = Registry::new();
    let rx = subscribe(&registry);
    let tmp = tempfile::tempdir().expect("tempdir");
    let missing = tmp.path().join("aj");

    let error = registry
        .create(spec_in(&missing, &["sleep", "30"]))
        .expect_err("a missing folder is refused");
    assert_bad_cwd(error, &missing);
    assert_eq!(registry.list().len(), 0);
    assert_eq!(notifications_within(&rx, Duration::from_millis(200)), 0);

    let live = registry.create(spec(&["sleep", "30"])).expect("create");
    assert_eq!(notifications_within(&rx, Duration::from_millis(200)), 1);
    let error = registry
        .create(spec_in(&missing, &["sleep", "30"]))
        .expect_err("a missing folder is refused");
    assert_bad_cwd(error, &missing);
    assert_eq!(registry.list().len(), 1);
    assert_eq!(notifications_within(&rx, Duration::from_millis(200)), 0);
    registry.kill(&live.id).expect("kill");
}

#[test]
fn a_regular_file_as_folder_is_refused_the_same_way() {
    let registry = Registry::new();
    let rx = subscribe(&registry);
    let tmp = tempfile::tempdir().expect("tempdir");
    let file = tmp.path().join("notes.txt");
    std::fs::write(&file, "x").expect("file");

    let error = registry
        .create(spec_in(&file, &["sleep", "30"]))
        .expect_err("a file is not a folder");
    assert_bad_cwd(error, &file);
    assert_eq!(registry.list().len(), 0);
    assert_eq!(notifications_within(&rx, Duration::from_millis(200)), 0);
}

#[cfg(unix)]
#[test]
fn an_existing_folder_is_where_the_shell_starts() {
    let registry = Registry::new();
    let tmp = tempfile::tempdir().expect("tempdir");
    let folder = tmp.path().canonicalize().expect("canonical");
    let info = registry
        .create(spec_in(&folder, &["sh", "-c", "pwd -P; sleep 0.2"]))
        .expect("an existing folder is accepted");
    assert_eq!(registry.list().len(), 1);
    assert_eq!(info.cwd, folder);
    let attachment = registry.attach(&info.id).expect("attach");
    let mut output = attachment.replay.clone();
    while let Ok(message) = attachment.live.recv_timeout(DEADLINE) {
        match message {
            kyra_protocol::Message::Output { data, .. } => output.extend(data.0),
            _ => break,
        }
    }
    let text = String::from_utf8_lossy(&output);
    let wanted = folder.to_string_lossy();
    assert_eq!(text.lines().filter(|l| l.trim() == wanted).count(), 1);
}

#[test]
fn a_relative_folder_is_refused_even_when_it_exists_from_the_daemons_cwd() {
    assert!(
        std::path::Path::new("src").is_dir(),
        "the test needs a relative folder that exists"
    );
    let registry = Registry::new();
    let rx = subscribe(&registry);
    let relative = std::path::Path::new("src");
    let error = registry
        .create(spec_in(relative, &["sleep", "30"]))
        .expect_err("a relative folder is refused");
    assert_bad_cwd(error, relative);
    assert_eq!(registry.list().len(), 0);
    assert_eq!(notifications_within(&rx, Duration::from_millis(200)), 0);
}

#[cfg(unix)]
#[test]
fn a_created_session_lists_its_title() {
    let registry = Registry::new();
    let titled = SpawnSpec {
        title: Some("Report".into()),
        ..spec(&["/bin/sh", "-c", "sleep 5"])
    };

    let created = registry.create(titled).expect("create");

    assert_eq!(created.title.as_deref(), Some("Report"));
    assert_eq!(registry.list()[0].title.as_deref(), Some("Report"));
    registry.kill(&created.id).expect("kill");
}

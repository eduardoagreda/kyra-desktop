//! Quit and reopen against the real daemon: quitting kills nothing, reopening restores every lane.
#![cfg(unix)]

use kyra_desktop_lib::daemon::{AttachEvent, Attachments, DaemonClient};
use kyra_desktop_lib::lifecycle::{on_app_exit, restart_and_reopen, restore};
use kyra_protocol::{Message, Request, SessionInfo, SessionStatus, SpawnSpec};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::mpsc;

mod common;
use common::{sessiond_bin, sleep_spec, wait_for, Cleanup, DEADLINE};

fn shell_spec(script: &str) -> SpawnSpec {
    SpawnSpec {
        command: vec!["sh".into(), "-c".into(), script.into()],
        cwd: PathBuf::from("/tmp"),
        env: BTreeMap::new(),
        cols: 80,
        rows: 24,
        title: None,
    }
}

fn create(client: &DaemonClient, spec: SpawnSpec) -> SessionInfo {
    match client.request(Request::Create(spec)).expect("create") {
        Message::Created(info) => info,
        other => panic!("expected Created, got {other:?}"),
    }
}

fn list(client: &DaemonClient) -> Vec<SessionInfo> {
    match client.request(Request::List).expect("list") {
        Message::Sessions(list) => list,
        other => panic!("expected Sessions, got {other:?}"),
    }
}

/// What the UI's `Terminal` receives on attach: every `Replay` chunk up to `ReplayEnd`.
fn replay_of(client: &DaemonClient, id: &str) -> Vec<u8> {
    let (tx, events) = mpsc::channel();
    let _handle = client
        .attach(id.to_string(), move |event| {
            let _ = tx.send(event);
        })
        .expect("attach");
    let mut bytes = Vec::new();
    loop {
        match events.recv_timeout(DEADLINE).expect("an attach event") {
            AttachEvent::Message(Message::Replay { data, .. }) => bytes.extend(data.0),
            AttachEvent::Message(Message::ReplayEnd { .. }) => return bytes,
            other => panic!("expected Replay or ReplayEnd, got {other:?}"),
        }
    }
}

#[test]
fn app_exit_leaves_every_session_running() {
    let mut cleanup = Cleanup::new();
    let client = DaemonClient::connect_or_spawn(&cleanup.home, &sessiond_bin()).expect("spawn");
    cleanup.pids.extend(client.spawned_pid());
    let attachments = Attachments::default();
    let ids: Vec<String> = (0..2).map(|_| create(&client, sleep_spec()).id).collect();
    for id in &ids {
        attachments
            .attach(&client, id.clone(), |_| true)
            .expect("attach");
    }

    on_app_exit(&attachments);

    assert!(ids.iter().all(|id| !attachments.contains(id)));
    let reopened = DaemonClient::connect_or_spawn(&cleanup.home, &sessiond_bin()).expect("reopen");
    assert!(!reopened.spawned(), "the daemon must have outlived the app");
    let sessions = list(&reopened);
    assert_eq!(sessions.len(), 2);
    assert!(sessions.iter().all(|s| s.status == SessionStatus::Running));
}

#[test]
fn restore_returns_every_session_with_its_recent_output() {
    let mut cleanup = Cleanup::new();
    let client = DaemonClient::connect_or_spawn(&cleanup.home, &sessiond_bin()).expect("spawn");
    cleanup.pids.extend(client.spawned_pid());
    let one = create(&client, shell_spec("echo one; sleep 30")).id;
    let two = create(&client, shell_spec("echo two; sleep 30")).id;
    let gone = create(&client, shell_spec("exit 3")).id;
    wait_for("the third session to exit", || {
        list(&client)
            .iter()
            .any(|s| s.id == gone && s.status != SessionStatus::Running)
    });

    let restored = restore(&client).expect("restore");

    assert_eq!(restored.len(), 3);
    let status_of = |id: &str| {
        restored
            .iter()
            .find(|s| s.id == id)
            .expect("lane")
            .status
            .clone()
    };
    assert_eq!(status_of(&gone), SessionStatus::Exited { code: Some(3) });
    assert_eq!(status_of(&one), SessionStatus::Running);
    assert_eq!(status_of(&two), SessionStatus::Running);
    // The UI re-attaches each running lane; its replay must carry the output.
    wait_for("both outputs to be replayed", || {
        String::from_utf8_lossy(&replay_of(&client, &one)).contains("one")
            && String::from_utf8_lossy(&replay_of(&client, &two)).contains("two")
    });
    // Restoring is a read: nothing was killed, and the order is oldest first.
    let after = list(&client);
    assert_eq!(
        after
            .iter()
            .filter(|s| s.status == SessionStatus::Running)
            .count(),
        2
    );
    let keys: Vec<_> = restored.iter().map(|s| (&s.created_at, &s.id)).collect();
    assert!(
        keys.windows(2).all(|pair| pair[0] <= pair[1]),
        "oldest first: {keys:?}"
    );
}

#[test]
fn a_restart_opens_the_running_terminals_again_where_they_were() {
    let mut cleanup = Cleanup::new();
    let client = DaemonClient::connect_or_spawn(&cleanup.home, &sessiond_bin()).expect("spawn");
    cleanup.pids.extend(client.spawned_pid());
    let folder = common::short_tmp();
    let moved = folder.path().canonicalize().expect("a real path");
    let mut titled = shell_spec(&format!("cd {} && sleep 30", moved.display()));
    titled.title = Some("mine".into());
    let first = create(&client, titled).id;
    let second = create(&client, sleep_spec()).id;
    let gone = create(&client, shell_spec("exit 3")).id;
    wait_for("the folder to change and the third to exit", || {
        let sessions = list(&client);
        let of = |id: &str| sessions.iter().find(|s| s.id == id).expect("listed");
        of(&first).live_cwd.as_deref() == Some(&moved) && of(&gone).status != SessionStatus::Running
    });

    let reopened = restart_and_reopen(&client).expect("restarted");
    cleanup.pids.extend(client.spawned_pid());

    let was: Vec<_> = reopened.iter().map(|lane| lane.was.as_str()).collect();
    assert_eq!(was, [first.as_str(), second.as_str()]);
    assert_eq!(reopened[0].now.cwd, moved);
    assert_eq!(reopened[0].now.title.as_deref(), Some("mine"));
    let sessions = list(&client);
    for lane in &reopened {
        let now = sessions
            .iter()
            .find(|s| s.id == lane.now.id)
            .expect("it lives");
        assert_eq!(now.status, SessionStatus::Running);
    }
}

#[test]
fn a_restart_opens_a_shell_where_a_lane_ran_a_command_and_does_not_run_it_again() {
    let mut cleanup = Cleanup::new();
    let client = DaemonClient::connect_or_spawn(&cleanup.home, &sessiond_bin()).expect("spawn");
    cleanup.pids.extend(client.spawned_pid());
    let folder = common::short_tmp();
    let ran = folder.path().join("ran");
    create(
        &client,
        shell_spec(&format!("echo run >> {}; sleep 30", ran.display())),
    );
    let runs = || {
        std::fs::read_to_string(&ran)
            .unwrap_or_default()
            .lines()
            .count()
    };
    wait_for("the first run", || runs() == 1);

    let reopened = restart_and_reopen(&client).expect("restarted");
    cleanup.pids.extend(client.spawned_pid());

    assert_eq!(reopened.len(), 1);
    let command = &reopened[0].now.command;
    assert_eq!(command[1..], ["-l"], "a login shell: {command:?}");
    std::thread::sleep(std::time::Duration::from_secs(1));
    assert_eq!(runs(), 1);
}

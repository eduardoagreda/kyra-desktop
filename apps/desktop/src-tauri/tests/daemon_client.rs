//! The daemon client against the real `kyra-sessiond` binary on a throwaway `KYRA_HOME`.
//! Build the daemon first (`cargo build -p kyra-sessiond`); `KYRA_SESSIOND_BIN` overrides its path.
#![cfg(unix)]

use kyra_desktop_lib::daemon::{AttachEvent, Attachments, DaemonClient};
use kyra_protocol::{Bytes, Message, Request, SessionStatus, SpawnSpec};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread::sleep;
use std::time::Duration;

mod common;
use common::fake_daemon::{FakeDaemon, Seen};
use common::{alive, sessiond_bin, sleep_spec, wait_for, Cleanup, DEADLINE};

const HELPER: &str = "helper_spawn_session_and_wait";

#[test]
fn connect_or_spawn_starts_the_daemon_when_none_runs() {
    let mut cleanup = Cleanup::new();
    let client = DaemonClient::connect_or_spawn(&cleanup.home, &sessiond_bin()).expect("spawn");
    cleanup.pids.extend(client.spawned_pid());
    assert!(client.spawned());
    let log = std::fs::metadata(cleanup.home.join("sessiond.log")).expect("log");
    assert_eq!(
        log.permissions().mode() & 0o777,
        0o600,
        "the log is owner-only"
    );
    assert_eq!(
        client.request(Request::List).expect("list"),
        Message::Sessions(vec![])
    );
}

#[test]
fn the_serving_pid_is_the_daemon_this_client_started() {
    let mut cleanup = Cleanup::new();
    let client = DaemonClient::connect_or_spawn(&cleanup.home, &sessiond_bin()).expect("spawn");
    cleanup.pids.extend(client.spawned_pid());
    let spawned = client.spawned_pid().expect("started by us");
    assert_eq!(client.serving_pid(), i32::try_from(spawned).ok());
}

#[test]
fn connect_or_spawn_reuses_a_running_daemon() {
    let mut cleanup = Cleanup::new();
    let first = DaemonClient::connect_or_spawn(&cleanup.home, &sessiond_bin()).expect("first");
    cleanup.pids.extend(first.spawned_pid());
    let second = DaemonClient::connect_or_spawn(&cleanup.home, &sessiond_bin()).expect("second");
    assert!(first.spawned());
    assert!(!second.spawned());
    let created = first
        .request(Request::Create(sleep_spec()))
        .expect("create");
    assert!(matches!(created, Message::Created(_)));
    match second.request(Request::List).expect("list") {
        Message::Sessions(list) => assert_eq!(list.len(), 1, "both clients see one daemon"),
        other => panic!("expected Sessions, got {other:?}"),
    }
}

#[test]
fn the_liveness_probe_is_a_full_request_never_a_bare_connect() {
    let fake = FakeDaemon::start();
    let client = DaemonClient::connect_or_spawn(
        &fake.home,
        std::path::Path::new("/nonexistent/kyra-sessiond"),
    )
    .expect("the fake answers the probe");
    assert!(!client.spawned());
    wait_for("the probe connection to close", || {
        fake.seen()
            .iter()
            .any(|seen| matches!(seen, Seen::Closed(_)))
    });
    assert_eq!(fake.silent_connections(), 0, "seen: {:?}", fake.seen());
    let probes = fake
        .seen()
        .into_iter()
        .filter(|seen| matches!(seen, Seen::Frame(_, Request::List)))
        .count();
    assert_eq!(probes, 1);
}

/// Re-run by `the_daemon_survives_the_client_process` as the client that gets killed.
#[test]
#[ignore = "helper process for the_daemon_survives_the_client_process"]
fn helper_spawn_session_and_wait() {
    let home = PathBuf::from(std::env::var("KYRA_TEST_HOME").expect("KYRA_TEST_HOME"));
    let client = DaemonClient::connect_or_spawn(&home, &sessiond_bin()).expect("spawn");
    client
        .request(Request::Create(sleep_spec()))
        .expect("create");
    let pid = client.spawned_pid().expect("the helper starts the daemon");
    let marker = home.parent().expect("parent").join("ready");
    // Under its name only once it is whole: the test reads it as soon as it is there.
    let partial = marker.with_extension("partial");
    std::fs::write(&partial, pid.to_string()).expect("marker");
    std::fs::rename(partial, marker).expect("marker in place");
    loop {
        sleep(Duration::from_secs(1));
    }
}

#[test]
fn the_daemon_survives_the_client_process() {
    let mut cleanup = Cleanup::new();
    let helper = Command::new(std::env::current_exe().expect("exe"))
        .args(["--ignored", "--exact", HELPER])
        .env("KYRA_TEST_HOME", &cleanup.home)
        .env("KYRA_SESSIOND_BIN", sessiond_bin())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .expect("helper");
    let helper_pid = helper.id();
    cleanup.helper = Some(helper);
    let marker = cleanup.marker();
    wait_for("the helper's marker", || marker.exists());
    let daemon_pid: u32 = std::fs::read_to_string(&marker)
        .expect("marker")
        .parse()
        .expect("pid");
    cleanup.pids.push(daemon_pid);

    // SAFETY: SIGKILL to the helper's own process group, which the daemon would share without setsid.
    unsafe { libc::kill(-(helper_pid as i32), libc::SIGKILL) };
    cleanup
        .helper
        .take()
        .expect("helper")
        .wait()
        .expect("helper reaped");

    let client = DaemonClient::connect_or_spawn(&cleanup.home, &sessiond_bin()).expect("reconnect");
    assert!(!client.spawned(), "the original daemon must still be there");
    assert!(alive(daemon_pid));
    match client.request(Request::List).expect("list") {
        Message::Sessions(list) => {
            assert_eq!(list.len(), 1);
            assert_eq!(list[0].status, SessionStatus::Running);
        }
        other => panic!("expected Sessions, got {other:?}"),
    }
}

fn cat_spec() -> SpawnSpec {
    SpawnSpec {
        command: vec!["cat".into()],
        ..sleep_spec()
    }
}

fn recv(events: &Receiver<AttachEvent>) -> AttachEvent {
    events.recv_timeout(DEADLINE).expect("an attach event")
}

#[test]
fn an_attach_stream_delivers_replay_then_one_replay_end_then_live_output_then_ended() {
    let mut cleanup = Cleanup::new();
    let client = DaemonClient::connect_or_spawn(&cleanup.home, &sessiond_bin()).expect("spawn");
    let daemon_pid = client.spawned_pid().expect("spawned");
    cleanup.pids.push(daemon_pid);
    let id = match client.request(Request::Create(cat_spec())).expect("create") {
        Message::Created(info) => info.id,
        other => panic!("expected Created, got {other:?}"),
    };
    let (tx, events) = mpsc::channel();
    let _handle = client
        .attach(id.clone(), move |event| {
            let _ = tx.send(event);
        })
        .expect("attach");

    loop {
        match recv(&events) {
            AttachEvent::Message(Message::Replay { .. }) => {}
            AttachEvent::Message(Message::ReplayEnd { .. }) => break,
            other => panic!("expected Replay or ReplayEnd, got {other:?}"),
        }
    }
    let sent = client.request(Request::Input {
        id,
        data: Bytes(b"live-marker\n".to_vec()),
    });
    assert_eq!(sent.expect("input"), Message::Ok);
    let mut seen = Vec::new();
    while !String::from_utf8_lossy(&seen).contains("live-marker") {
        match recv(&events) {
            AttachEvent::Message(Message::Output { data, .. }) => seen.extend(data.0),
            AttachEvent::Message(Message::ReplayEnd { .. }) => panic!("a second ReplayEnd"),
            other => panic!("expected Output, got {other:?}"),
        }
    }

    // SAFETY: SIGKILL to the daemon this test started; its sockets close with it.
    unsafe { libc::kill(daemon_pid as i32, libc::SIGKILL) };
    loop {
        match recv(&events) {
            AttachEvent::Message(Message::Output { .. }) => {}
            AttachEvent::Ended { .. } => break,
            other => panic!("expected Output or Ended, got {other:?}"),
        }
    }
    assert!(
        matches!(
            events.recv_timeout(DEADLINE),
            Err(RecvTimeoutError::Disconnected)
        ),
        "nothing follows Ended"
    );
}

#[test]
fn dropping_the_attach_handle_ends_the_stream_without_an_ended_event() {
    let mut cleanup = Cleanup::new();
    let client = DaemonClient::connect_or_spawn(&cleanup.home, &sessiond_bin()).expect("spawn");
    cleanup.pids.extend(client.spawned_pid());
    let id = match client.request(Request::Create(cat_spec())).expect("create") {
        Message::Created(info) => info.id,
        other => panic!("expected Created, got {other:?}"),
    };
    let (tx, events) = mpsc::channel();
    let handle = client
        .attach(id, move |event| {
            let _ = tx.send(event);
        })
        .expect("attach");
    while !matches!(
        recv(&events),
        AttachEvent::Message(Message::ReplayEnd { .. })
    ) {}
    drop(handle);
    // Disconnected means the reader thread finished and dropped its callback.
    assert!(matches!(
        events.recv_timeout(DEADLINE),
        Err(RecvTimeoutError::Disconnected)
    ));
}

#[test]
fn attaching_to_an_unknown_session_reports_the_error_then_ends() {
    let mut cleanup = Cleanup::new();
    let client = DaemonClient::connect_or_spawn(&cleanup.home, &sessiond_bin()).expect("spawn");
    cleanup.pids.extend(client.spawned_pid());
    let (tx, events) = mpsc::channel();
    let _handle = client
        .attach("no-such-session".into(), move |event| {
            let _ = tx.send(event);
        })
        .expect("attach");
    assert!(matches!(
        recv(&events),
        AttachEvent::Message(Message::Error { .. })
    ));
    assert!(matches!(recv(&events), AttachEvent::Ended { .. }));
}

/// Spawns a daemon with one `cat` session and attaches to it; returns once the replay has ended.
fn attached(
    cleanup: &mut Cleanup,
    attachments: &Attachments,
    keep: impl Fn(AttachEvent) -> bool + Send + 'static,
) -> (DaemonClient, String) {
    let client = DaemonClient::connect_or_spawn(&cleanup.home, &sessiond_bin()).expect("spawn");
    cleanup.pids.extend(client.spawned_pid());
    let id = match client.request(Request::Create(cat_spec())).expect("create") {
        Message::Created(info) => info.id,
        other => panic!("expected Created, got {other:?}"),
    };
    attachments
        .attach(&client, id.clone(), keep)
        .expect("attach");
    (client, id)
}

/// A callback that forwards every event and keeps the stream; returns the receiving end.
fn forwarding() -> (
    impl Fn(AttachEvent) -> bool + Send + 'static,
    Receiver<AttachEvent>,
) {
    let (tx, rx) = mpsc::channel();
    (move |event| tx.send(event).is_ok(), rx)
}

fn until_replay_end(events: &Receiver<AttachEvent>) {
    while !matches!(
        recv(events),
        AttachEvent::Message(Message::ReplayEnd { .. })
    ) {}
}

#[test]
fn detach_drops_the_stream_without_an_ended_event() {
    let mut cleanup = Cleanup::new();
    let attachments = Attachments::default();
    let (callback, events) = forwarding();
    let (_client, id) = attached(&mut cleanup, &attachments, callback);
    until_replay_end(&events);
    assert!(attachments.contains(&id));
    assert!(attachments.detach(&id));
    assert!(!attachments.contains(&id));
    assert!(!attachments.detach(&id), "a second detach finds nothing");
    assert!(matches!(
        events.recv_timeout(DEADLINE),
        Err(RecvTimeoutError::Disconnected)
    ));
}

#[test]
fn killing_a_session_drops_its_stream() {
    let mut cleanup = Cleanup::new();
    let attachments = Attachments::default();
    let (callback, events) = forwarding();
    let (client, id) = attached(&mut cleanup, &attachments, callback);
    until_replay_end(&events);
    assert!(attachments.kill(&client, "no-such-session".into()).is_err());
    assert!(
        attachments.contains(&id),
        "a kill of an unknown session leaves other streams alone"
    );
    attachments.kill(&client, id.clone()).expect("kill");
    assert!(!attachments.contains(&id));
}

#[test]
fn forgetting_an_exited_session_drops_its_stream_and_the_daemon_entry() {
    let mut cleanup = Cleanup::new();
    let attachments = Attachments::default();
    let (callback, events) = forwarding();
    let (client, id) = attached(&mut cleanup, &attachments, callback);
    until_replay_end(&events);
    assert!(attachments.forget(&client, id.clone()).is_err());
    assert!(
        attachments.contains(&id),
        "a refused forget keeps the stream"
    );
    client
        .request_ok(Request::Kill { id: id.clone() })
        .expect("kill");
    while !matches!(recv(&events), AttachEvent::Message(Message::Exited { .. })) {}
    assert!(
        attachments.contains(&id),
        "an exited stream stays until forgotten"
    );
    attachments.forget(&client, id.clone()).expect("forget");
    assert!(!attachments.contains(&id));
    match client.request(Request::List).expect("list") {
        Message::Sessions(list) => assert_eq!(list.iter().filter(|s| s.id == id).count(), 0),
        other => panic!("expected Sessions, got {other:?}"),
    }
}

#[test]
fn forgetting_a_session_the_daemon_no_longer_has_counts_as_done() {
    let mut cleanup = Cleanup::new();
    let attachments = Attachments::default();
    let (callback, events) = forwarding();
    let (client, id) = attached(&mut cleanup, &attachments, callback);
    until_replay_end(&events);
    attachments
        .forget(&client, "no-such-session".into())
        .expect("an unknown id is already forgotten");
    assert!(attachments.contains(&id), "other streams are left alone");
}

#[test]
fn an_ended_stream_removes_its_entry() {
    let mut cleanup = Cleanup::new();
    let attachments = Attachments::default();
    let (callback, events) = forwarding();
    let (client, _) = attached(&mut cleanup, &attachments, callback);
    let (callback2, events2) = forwarding();
    attachments
        .attach(&client, "no-such-session".into(), callback2)
        .expect("attach");
    assert!(matches!(
        recv(&events2),
        AttachEvent::Message(Message::Error { .. })
    ));
    assert!(matches!(recv(&events2), AttachEvent::Ended { .. }));
    wait_for("the ended entry to go", || {
        !attachments.contains("no-such-session")
    });
    drop(events);
}

#[test]
fn a_callback_that_reports_a_dead_channel_closes_the_stream() {
    let mut cleanup = Cleanup::new();
    let attachments = Attachments::default();
    let (tx, events) = mpsc::channel();
    let (_client, id) = attached(&mut cleanup, &attachments, move |event| {
        let _ = tx.send(event);
        false
    });
    assert!(matches!(recv(&events), AttachEvent::Message(_)));
    wait_for("the entry to go", || !attachments.contains(&id));
    assert!(matches!(
        events.recv_timeout(DEADLINE),
        Err(RecvTimeoutError::Disconnected)
    ));
}

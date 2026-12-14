//! The daemon client against the real `kyra-sessiond` binary on a throwaway `KYRA_HOME`.
//! Build the daemon first (`cargo build -p kyra-sessiond`); `KYRA_SESSIOND_BIN` overrides its path.

use kyra_desktop_lib::daemon::{AttachEvent, Attachments, DaemonClient};
use kyra_protocol::{read_frame, write_frame, Bytes, Message, Request, SessionStatus, SpawnSpec};
use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread::sleep;
use std::time::{Duration, Instant};
use tempfile::TempDir;

const DEADLINE: Duration = Duration::from_secs(10);
const HELPER: &str = "helper_spawn_session_and_wait";

fn sessiond_bin() -> PathBuf {
    if let Some(bin) = std::env::var_os("KYRA_SESSIOND_BIN") {
        return PathBuf::from(bin);
    }
    let bin = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../target/debug/kyra-sessiond");
    assert!(bin.exists(), "build it first: cargo build -p kyra-sessiond");
    bin
}

/// Short path: macOS limits `sun_path` to about 104 bytes.
fn short_tmp() -> TempDir {
    tempfile::Builder::new()
        .prefix("k")
        .tempdir_in("/tmp")
        .expect("tempdir")
}

fn sleep_spec() -> SpawnSpec {
    SpawnSpec {
        command: vec!["sleep".into(), "30".into()],
        cwd: PathBuf::from("/tmp"),
        env: BTreeMap::new(),
        cols: 80,
        rows: 24,
    }
}

fn alive(pid: u32) -> bool {
    // SAFETY: signal 0 only probes for existence.
    unsafe { libc::kill(pid as i32, 0) == 0 }
}

/// One request straight on the socket, independent of the client under test.
fn raw_request(home: &Path, request: &Request) -> Option<Message> {
    let mut stream = UnixStream::connect(home.join("sessiond.sock")).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    write_frame(&mut stream, request).ok()?;
    read_frame(&mut stream).ok()
}

/// Kills the sessions and every daemon pid it was given when the test ends, pass or fail.
struct Cleanup {
    home: PathBuf,
    pids: Vec<u32>,
    helper: Option<Child>,
    _tmp: TempDir,
}

impl Cleanup {
    fn new() -> Self {
        let tmp = short_tmp();
        Cleanup {
            home: tmp.path().join("h"),
            pids: Vec::new(),
            helper: None,
            _tmp: tmp,
        }
    }

    fn marker(&self) -> PathBuf {
        self.home.parent().expect("parent").join("ready")
    }
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        if let Some(mut helper) = self.helper.take() {
            // SAFETY: SIGKILL to the helper's own process group.
            unsafe { libc::kill(-(helper.id() as i32), libc::SIGKILL) };
            let _ = helper.wait();
        }
        if let Some(Message::Sessions(list)) = raw_request(&self.home, &Request::List) {
            for info in list {
                raw_request(&self.home, &Request::Kill { id: info.id });
            }
        }
        for pid in &self.pids {
            // SAFETY: SIGKILL to a daemon this test started.
            unsafe { libc::kill(*pid as i32, libc::SIGKILL) };
        }
    }
}

fn wait_for(what: &str, mut ready: impl FnMut() -> bool) {
    let start = Instant::now();
    while !ready() {
        assert!(start.elapsed() < DEADLINE, "timed out waiting for {what}");
        sleep(Duration::from_millis(20));
    }
}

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
    std::fs::write(marker, pid.to_string()).expect("marker");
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

//! End-to-end tests: the real `kyra-sessiond` binary on a throwaway `KYRA_HOME`.

#[cfg(unix)]
use kyra_protocol::REPLAY_CHUNK;
use kyra_protocol::{
    read_frame, write_frame, Bytes, Message, Request, SessionInfo, SessionStatus, SpawnSpec,
};
#[cfg(unix)]
use kyra_sessiond::persistence::read_snapshot;
#[cfg(unix)]
use kyra_sessiond::sessions::MAX_BYTES;
use std::collections::BTreeMap;
// The harness's socket: a named pipe on Windows.
#[cfg(windows)]
use kyra_os::channel::Stream as UnixStream;
use std::io::Read;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
#[cfg(unix)]
use std::os::unix::net::UnixStream;
#[cfg(unix)]
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};
use tempfile::TempDir;

const DEADLINE: Duration = Duration::from_secs(5);

/// A daemon that is always killed when the test ends.
struct Daemon {
    child: Child,
    home: PathBuf,
    _tmp: TempDir,
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Short path: macOS limits `sun_path` to about 104 bytes.
fn short_tmp() -> TempDir {
    let mut builder = tempfile::Builder::new();
    builder.prefix("k");
    if cfg!(unix) {
        builder.tempdir_in("/tmp").expect("tempdir")
    } else {
        builder.tempdir().expect("tempdir")
    }
}

/// The folder the lanes of these tests begin in.
fn lane_folder() -> PathBuf {
    if cfg!(unix) {
        "/tmp".into()
    } else {
        std::env::temp_dir()
    }
}

fn daemon_command(home: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_kyra-sessiond"));
    command.arg("serve").env("KYRA_HOME", home);
    command
}

fn start_daemon() -> Daemon {
    start_daemon_seeded(|_| {})
}

/// Like `start_daemon`, but `seed` can lay files into the (private) home before the daemon runs.
fn start_daemon_seeded(seed: impl FnOnce(&Path)) -> Daemon {
    let tmp = short_tmp();
    let home = tmp.path().join("h");
    // Of its owner alone on every system.
    kyra_os::private::create_folder(&home).expect("home");
    seed(&home);
    let child = daemon_command(&home).spawn().expect("spawn daemon");
    Daemon {
        child,
        home,
        _tmp: tmp,
    }
}

struct Client {
    stream: UnixStream,
}

fn connect(home: &Path) -> Client {
    let start = Instant::now();
    loop {
        match UnixStream::connect(home.join("sessiond.sock").as_path()) {
            Ok(stream) => {
                stream.set_read_timeout(Some(DEADLINE)).expect("timeout");
                return Client { stream };
            }
            Err(error) => {
                assert!(
                    start.elapsed() < Duration::from_secs(3),
                    "daemon never accepted: {error}"
                );
                sleep(Duration::from_millis(20));
            }
        }
    }
}

impl Client {
    fn send(&mut self, request: &Request) {
        write_frame(&mut self.stream, request).expect("send");
    }

    fn recv(&mut self) -> Message {
        read_frame(&mut self.stream).expect("recv")
    }

    fn request(&mut self, request: &Request) -> Message {
        self.send(request);
        self.recv()
    }

    fn create(&mut self, command: &[&str]) -> SessionInfo {
        let spec = SpawnSpec {
            command: command.iter().map(|s| s.to_string()).collect(),
            cwd: lane_folder(),
            env: BTreeMap::new(),
            cols: 80,
            rows: 24,
            title: None,
        };
        match self.request(&Request::Create(spec)) {
            Message::Created(info) => info,
            other => panic!("expected Created, got {other:?}"),
        }
    }

    /// Sends `Attach` and returns the replay chunks received before `ReplayEnd`.
    fn attach(&mut self, id: &str) -> Vec<Vec<u8>> {
        self.send(&Request::Attach { id: id.to_string() });
        let mut chunks = Vec::new();
        loop {
            match self.recv() {
                Message::Replay { data, .. } => chunks.push(data.0),
                Message::ReplayEnd { .. } => return chunks,
                other => panic!("expected Replay or ReplayEnd, got {other:?}"),
            }
        }
    }

    fn list(&mut self) -> Vec<SessionInfo> {
        match self.request(&Request::List) {
            Message::Sessions(list) => list,
            other => panic!("expected Sessions, got {other:?}"),
        }
    }

    /// Reads messages until `pick` returns a value.
    fn recv_until<T>(&mut self, mut pick: impl FnMut(Message) -> Option<T>) -> T {
        loop {
            let message = self.recv();
            if let Some(found) = pick(message) {
                return found;
            }
        }
    }
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

#[cfg(unix)]
fn mode(path: &Path) -> u32 {
    std::fs::metadata(path)
        .expect("metadata")
        .permissions()
        .mode()
        & 0o777
}

#[test]
fn a_session_outlives_its_client_and_replays_on_reattach() {
    let daemon = start_daemon();
    let mut a = connect(&daemon.home);
    let info = a.create(&["sh", "-c", "echo ready; sleep 30"]);
    drop(a);

    let mut b = connect(&daemon.home);
    let start = Instant::now();
    loop {
        let replay = b.attach(&info.id).concat();
        if contains(&replay, b"ready") {
            return;
        }
        assert!(start.elapsed() < DEADLINE, "never replayed `ready`");
        // A second attach on the same connection would interleave streams: use a fresh one.
        b = connect(&daemon.home);
        sleep(Duration::from_millis(50));
    }
}

#[test]
fn two_clients_attached_to_one_session_both_get_output() {
    let daemon = start_daemon();
    let mut owner = connect(&daemon.home);
    let info = owner.create(&["cat"]);
    let mut a = connect(&daemon.home);
    let mut b = connect(&daemon.home);
    for client in [&mut a, &mut b] {
        client.attach(&info.id);
    }
    let sent = owner.request(&Request::Input {
        id: info.id.clone(),
        data: Bytes(b"x-marker\n".to_vec()),
    });
    assert_eq!(sent, Message::Ok);
    for client in [&mut a, &mut b] {
        let mut seen = Vec::new();
        client.recv_until(|m| match m {
            Message::Output { data, .. } => {
                seen.extend_from_slice(&data.0);
                contains(&seen, b"x-marker").then_some(())
            }
            _ => None,
        });
    }
}

#[test]
fn a_second_daemon_exits_nonzero_and_leaves_the_first_serving() {
    let first = start_daemon();
    let mut client = connect(&first.home);
    assert!(client.list().is_empty());

    let mut second = daemon_command(&first.home)
        .stderr(Stdio::piped())
        .spawn()
        .expect("run second daemon");
    let start = Instant::now();
    let status = loop {
        if let Some(status) = second.try_wait().expect("try_wait") {
            break status;
        }
        if start.elapsed() > DEADLINE {
            let _ = second.kill();
            panic!("the second daemon kept running instead of refusing");
        }
        sleep(Duration::from_millis(20));
    };
    assert!(!status.success());
    let mut stderr = String::new();
    second
        .stderr
        .take()
        .expect("stderr")
        .read_to_string(&mut stderr)
        .expect("read stderr");
    assert!(stderr.contains("already running"), "stderr was: {stderr}");

    assert!(client.list().is_empty(), "first daemon stopped answering");
    assert!(connect(&first.home).list().is_empty());
}

#[test]
fn a_stale_socket_file_is_replaced() {
    let tmp = short_tmp();
    let home = tmp.path().join("h");
    std::fs::create_dir(&home).expect("home");
    std::fs::write(home.join("sessiond.sock"), b"stale").expect("stale file");
    let child = daemon_command(&home).spawn().expect("spawn");
    let daemon = Daemon {
        child,
        home,
        _tmp: tmp,
    };
    assert!(connect(&daemon.home).list().is_empty());
}

#[test]
fn an_exit_while_detached_is_listed_with_its_code() {
    let daemon = start_daemon();
    let mut a = connect(&daemon.home);
    let info = a.create(&["sh", "-c", "exit 3"]);
    drop(a);
    sleep(Duration::from_secs(1));
    let listed = connect(&daemon.home).list();
    let found = listed
        .iter()
        .find(|s| s.id == info.id)
        .expect("session kept");
    assert_eq!(found.status, SessionStatus::Exited { code: Some(3) });
}

fn read_snapshot_file(home: &Path) -> Option<serde_json::Value> {
    let text = std::fs::read_to_string(home.join("sessions.json")).ok()?;
    serde_json::from_str(&text).ok()
}

/// Polls `sessions.json` until `done` accepts it; never a fixed sleep.
fn wait_for_snapshot(home: &Path, done: impl Fn(&serde_json::Value) -> bool) -> serde_json::Value {
    let start = Instant::now();
    loop {
        if let Some(value) = read_snapshot_file(home).filter(|v| done(v)) {
            return value;
        }
        assert!(
            start.elapsed() < DEADLINE,
            "sessions.json never reached the expected state"
        );
        sleep(Duration::from_millis(20));
    }
}

#[test]
fn the_snapshot_tracks_create_and_exit() {
    let daemon = start_daemon();
    let info = connect(&daemon.home).create(&["sh", "-c", "exit 3"]);
    let snapshot = wait_for_snapshot(&daemon.home, |v| {
        v["sessions"][0]["status"]["Exited"]["code"] == 3
    });
    assert_eq!(snapshot["version"], 1);
    assert_eq!(snapshot["sessions"].as_array().map(Vec::len), Some(1));
    assert_eq!(snapshot["sessions"][0]["id"], info.id.as_str());
    #[cfg(unix)]
    assert_eq!(mode(&daemon.home.join("sessions.json")), 0o600);
}

#[test]
fn a_restart_keeps_the_previous_snapshot() {
    let old = r#"{"version":1,"sessions":[{"id":"old-lane","command":["sh"],"cwd":"/tmp","created_at":"2026-12-14T09:00:00Z","status":"Running"}]}"#;
    let daemon = start_daemon_seeded(|home| {
        std::fs::write(home.join("sessions.json"), old).expect("seed");
    });
    let info = connect(&daemon.home).create(&["sh", "-c", "exit 0"]);
    let current = wait_for_snapshot(&daemon.home, |v| v["sessions"][0]["id"] == info.id.as_str());
    assert_eq!(current["sessions"].as_array().map(Vec::len), Some(1));
    let text = std::fs::read_to_string(daemon.home.join("sessions.prev.json")).expect("prev kept");
    let prev: serde_json::Value = serde_json::from_str(&text).expect("prev json");
    assert_eq!(prev["sessions"][0]["id"], "old-lane");
    assert_eq!(prev["sessions"].as_array().map(Vec::len), Some(1));
    #[cfg(unix)]
    assert_eq!(mode(&daemon.home.join("sessions.prev.json")), 0o600);
}

#[test]
fn an_unknown_session_is_an_error_message() {
    let daemon = start_daemon();
    let mut client = connect(&daemon.home);
    for request in [
        Request::Attach { id: "nope".into() },
        Request::Input {
            id: "nope".into(),
            data: Bytes(vec![]),
        },
        Request::Resize {
            id: "nope".into(),
            cols: 1,
            rows: 1,
        },
        Request::Kill { id: "nope".into() },
        Request::Forget { id: "nope".into() },
    ] {
        match client.request(&request) {
            Message::Error { code, .. } => assert_eq!(code, "unknown_session", "for {request:?}"),
            other => panic!("expected Error for {request:?}, got {other:?}"),
        }
    }
    assert!(client.list().is_empty(), "connection must stay usable");
}

#[cfg(unix)]
#[test]
fn the_home_is_private_and_the_socket_owner_only() {
    let daemon = start_daemon();
    connect(&daemon.home);
    assert_eq!(mode(&daemon.home), 0o700);
    assert_eq!(mode(&daemon.home.join("sessiond.sock")), 0o600);
}

#[cfg(unix)]
#[test]
fn every_output_byte_arrives_before_exited() {
    let daemon = start_daemon();
    let mut owner = connect(&daemon.home);
    let script = "sleep 0.3; head -c 300000 /dev/zero | tr '\\0' x; printf tail; exit 4";
    let info = owner.create(&["sh", "-c", script]);
    let mut client = connect(&daemon.home);
    let mut seen = client.attach(&info.id).concat();
    let code = client.recv_until(|m| match m {
        Message::Replay { data, .. } | Message::Output { data, .. } => {
            seen.extend_from_slice(&data.0);
            None
        }
        Message::Exited { code, .. } => Some(code),
        other => panic!("unexpected {other:?}"),
    });
    assert_eq!(code, Some(4));
    assert_eq!(seen.iter().filter(|&&b| b == b'x').count(), 300_000);
    assert!(seen.ends_with(b"tail"), "tail missing before Exited");
}

#[cfg(unix)]
#[test]
fn attaching_mid_stream_loses_and_repeats_nothing() {
    let daemon = start_daemon();
    let mut owner = connect(&daemon.home);
    let info = owner.create(&["sh", "-c", "i=0; while :; do echo $i; i=$((i+1)); done"]);
    // Wait until the session is demonstrably producing before attaching.
    let mut probe = connect(&daemon.home);
    probe.send(&Request::Attach {
        id: info.id.clone(),
    });
    probe.recv_until(|m| matches!(m, Message::Output { .. }).then_some(()));
    drop(probe);

    let mut client = connect(&daemon.home);
    let mut seen = client.attach(&info.id).concat();
    let mut live = 0;
    while live < 300 {
        match client.recv() {
            Message::Output { data, .. } => {
                seen.extend_from_slice(&data.0);
                live += 1;
            }
            other => panic!("unexpected {other:?}"),
        }
    }
    let text = String::from_utf8(seen).expect("utf8");
    let lines: Vec<&str> = text.split('\n').collect();
    // The replay may start mid-line and the last line may be cut anywhere: only the lines between them are whole.
    // A macOS PTY whose output queue is full writes one `\r` twice (`\r\r\n`), so any `\r` ends a line.
    let numbers: Vec<u64> = lines[1..lines.len() - 1]
        .iter()
        .map(|l| l.trim_end_matches('\r'))
        .filter(|l| !l.is_empty())
        .map(|l| {
            l.parse()
                .unwrap_or_else(|_| panic!("a number per line, got {l:?}"))
        })
        .collect();
    assert!(numbers.len() > 100, "too little data: {}", numbers.len());
    for pair in numbers.windows(2) {
        assert_eq!(pair[1], pair[0] + 1, "gap or repeat near {}", pair[0]);
    }
    let _ = client.request(&Request::Kill { id: info.id });
}

#[test]
fn a_blocked_input_write_does_not_block_other_clients() {
    let daemon = start_daemon();
    let mut a = connect(&daemon.home);
    let info = a.create(&["sleep", "30"]);
    // `sleep` never reads, so the PTY input queue fills and the write blocks.
    let flood = Bytes(b"x\n".repeat(500_000));
    a.send(&Request::Input {
        id: info.id.clone(),
        data: flood,
    });
    sleep(Duration::from_millis(300));
    let mut b = connect(&daemon.home);
    assert_eq!(b.list().len(), 1, "List must answer while a write is stuck");
}

#[test]
fn kill_ends_the_session() {
    let daemon = start_daemon();
    let mut client = connect(&daemon.home);
    let info = client.create(&["sleep", "30"]);
    assert_eq!(
        client.request(&Request::Kill {
            id: info.id.clone()
        }),
        Message::Ok
    );
    let start = Instant::now();
    loop {
        let listed = client.list();
        if matches!(listed[0].status, SessionStatus::Exited { .. }) {
            return;
        }
        assert!(start.elapsed() < DEADLINE, "session never exited");
        sleep(Duration::from_millis(20));
    }
}

/// Runs `kyra-sessiond serve` with `home` and returns its exit code and stderr; a daemon that keeps running fails.
fn run_to_exit(home: &std::ffi::OsStr, cwd: &Path) -> (Option<i32>, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_kyra-sessiond"))
        .arg("serve")
        .env("KYRA_HOME", home)
        .current_dir(cwd)
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn");
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().expect("try_wait") {
            break status;
        }
        if start.elapsed() > DEADLINE {
            let _ = child.kill();
            let _ = child.wait();
            panic!("the daemon kept running instead of refusing");
        }
        sleep(Duration::from_millis(20));
    };
    let mut stderr = String::new();
    child
        .stderr
        .take()
        .expect("stderr")
        .read_to_string(&mut stderr)
        .expect("read stderr");
    (status.code(), stderr)
}

#[test]
fn a_relative_kyra_home_is_refused() {
    let cwd = short_tmp();
    let (code, stderr) = run_to_exit(std::ffi::OsStr::new("relative/dir"), cwd.path());
    assert_eq!(code, Some(1));
    assert!(stderr.contains("absolute"), "stderr was: {stderr}");
}

#[cfg(unix)]
#[test]
fn a_socket_path_too_long_for_sun_path_is_a_clear_error() {
    let tmp = short_tmp();
    let home = tmp.path().join("h".repeat(120));
    let (code, stderr) = run_to_exit(home.as_os_str(), tmp.path());
    assert_eq!(code, Some(1));
    assert!(stderr.contains("too long"), "stderr was: {stderr}");
}

#[cfg(unix)]
#[test]
fn an_empty_scrollback_attach_is_just_replay_end() {
    let daemon = start_daemon();
    let mut client = connect(&daemon.home);
    let info = client.create(&["cat"]);
    client.send(&Request::Attach {
        id: info.id.clone(),
    });
    assert_eq!(client.recv(), Message::ReplayEnd { id: info.id });
}

#[cfg(unix)]
#[test]
fn a_full_scrollback_replays_in_bounded_chunks_and_reattaches_intact() {
    let daemon = start_daemon();
    let mut client = connect(&daemon.home);
    // No newlines, so only the byte cap trims: 12 MB in, MAX_BYTES kept.
    let script = "head -c 12000000 /dev/zero | tr '\\0' x; exit 0";
    let info = client.create(&["sh", "-c", script]);
    let start = Instant::now();
    while !matches!(client.list()[0].status, SessionStatus::Exited { .. }) {
        assert!(start.elapsed() < DEADLINE, "generator never finished");
        sleep(Duration::from_millis(50));
    }
    let chunks = client.attach(&info.id);
    assert!(
        chunks.iter().all(|c| c.len() <= REPLAY_CHUNK),
        "a chunk exceeds REPLAY_CHUNK"
    );
    assert!(chunks.len() > 1, "8 MiB must span several frames");
    let total: usize = chunks.iter().map(Vec::len).sum();
    assert_eq!(total, MAX_BYTES);
    assert!(chunks.concat().iter().all(|&b| b == b'x'));
    assert!(matches!(client.recv(), Message::Exited { .. }));
}

/// Like `start_daemon`, but stderr goes to `<home>/../stderr.log` so a test can read the log lines.
fn start_daemon_logged() -> (Daemon, PathBuf) {
    let tmp = short_tmp();
    let home = tmp.path().join("h");
    let log_path = tmp.path().join("stderr.log");
    kyra_os::private::create_folder(&home).expect("home");
    let log = std::fs::File::create(&log_path).expect("log");
    let child = daemon_command(&home)
        .stderr(Stdio::from(log))
        .spawn()
        .expect("spawn daemon");
    (
        Daemon {
            child,
            home,
            _tmp: tmp,
        },
        log_path,
    )
}

#[test]
fn a_client_that_hangs_up_before_setup_leaves_no_log_line() {
    let (daemon, log_path) = start_daemon_logged();
    let mut client = connect(&daemon.home);
    assert!(client.list().is_empty());
    for _ in 0..20 {
        drop(UnixStream::connect(daemon.home.join("sessiond.sock").as_path()).expect("connect"));
    }
    // Each hang-up is handled on its own thread; give them time to run (and to log, if they would).
    sleep(Duration::from_millis(300));
    assert!(
        connect(&daemon.home).list().is_empty(),
        "the daemon still serves"
    );
    let log = std::fs::read_to_string(&log_path).expect("read log");
    assert_eq!(
        log.matches("cannot set up connection").count(),
        0,
        "log was: {log}"
    );
}

#[test]
fn every_daemon_log_line_starts_with_a_utc_timestamp() {
    let tmp = short_tmp();
    let (code, stderr) = run_to_exit(std::ffi::OsStr::new("relative/dir"), tmp.path());
    assert_eq!(code, Some(1));
    let lines: Vec<&str> = stderr.lines().collect();
    assert_eq!(lines.len(), 1, "stderr was: {stderr}");
    for line in lines {
        let (stamp, rest) = line.split_once(' ').expect("a space after the timestamp");
        assert_eq!(
            stamp.len(),
            "2026-12-14T22:45:14Z".len(),
            "line was: {line}"
        );
        assert!(stamp.ends_with('Z'), "UTC, line was: {line}");
        time::OffsetDateTime::parse(stamp, &time::format_description::well_known::Rfc3339)
            .unwrap_or_else(|error| panic!("not RFC 3339 ({error}): {line}"));
        assert!(rest.starts_with("kyra-sessiond: "), "line was: {line}");
    }
}

#[cfg(unix)]
/// Collects everything the session prints until it exits.
fn output_until_exit(client: &mut Client, id: &str) -> String {
    let mut seen = client.attach(id).concat();
    client.recv_until(|m| match m {
        Message::Output { data, .. } => {
            seen.extend_from_slice(&data.0);
            None
        }
        Message::Exited { .. } => Some(()),
        other => panic!("unexpected {other:?}"),
    });
    String::from_utf8(seen).expect("utf8")
}

#[cfg(unix)]
fn lines_starting(text: &str, prefix: &str) -> Vec<String> {
    text.split("\r\n")
        .filter(|line| line.starts_with(prefix))
        .map(str::to_string)
        .collect()
}

#[cfg(unix)]
#[test]
fn a_session_gets_kyras_terminal_identity_not_the_launching_terminals() {
    let tmp = short_tmp();
    let home = tmp.path().join("h");
    std::fs::create_dir(&home).expect("home");
    std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o700)).expect("chmod");
    let mut command = daemon_command(&home);
    command
        .env("TERM_PROGRAM", "Apple_Terminal")
        .env("TERM_PROGRAM_VERSION", "455")
        .env("TERM_SESSION_ID", "w0t0p0:F00")
        .env("ITERM_SESSION_ID", "w0t0p0:BA5")
        .env("__CFBundleIdentifier", "com.apple.Terminal")
        .env("LC_TERMINAL", "iTerm2")
        .env("LC_TERMINAL_VERSION", "3.5.0")
        .env("TERM", "dumb");
    let daemon = Daemon {
        child: command.spawn().expect("spawn daemon"),
        home,
        _tmp: tmp,
    };
    let mut client = connect(&daemon.home);
    let spec = SpawnSpec {
        command: vec!["sh".into(), "-c".into(), "sleep 0.2; env".into()],
        cwd: PathBuf::from("/tmp"),
        env: BTreeMap::from([("TERM".to_string(), "xterm-256color".to_string())]),
        cols: 80,
        rows: 24,
        title: None,
    };
    let info = match client.request(&Request::Create(spec)) {
        Message::Created(info) => info,
        other => panic!("expected Created, got {other:?}"),
    };
    let env = output_until_exit(&mut client, &info.id);
    assert_eq!(lines_starting(&env, "TERM="), ["TERM=xterm-256color"]);
    assert_eq!(lines_starting(&env, "LC_TERMINAL=").len(), 0);
    assert_eq!(lines_starting(&env, "LC_TERMINAL_VERSION=").len(), 0);
    assert_eq!(lines_starting(&env, "TERM_PROGRAM="), ["TERM_PROGRAM=Kyra"]);
    let version = format!("TERM_PROGRAM_VERSION={}", env!("CARGO_PKG_VERSION"));
    assert_eq!(lines_starting(&env, "TERM_PROGRAM_VERSION="), [version]);
    assert_eq!(lines_starting(&env, "TERM_SESSION_ID=").len(), 0);
    assert_eq!(lines_starting(&env, "ITERM_SESSION_ID=").len(), 0);
    assert_eq!(lines_starting(&env, "__CFBundleIdentifier=").len(), 0);
    assert_eq!(lines_starting(&env, "KYRA_SESSION_ID=").len(), 1);
}

#[test]
fn a_forgotten_session_leaves_the_list_and_the_snapshot() {
    let daemon = start_daemon();
    let mut client = connect(&daemon.home);
    let done = client.create(&["sh", "-c", "exit 0"]);
    let live = client.create(&["sleep", "30"]);
    wait_for_snapshot(&daemon.home, |v| {
        v["sessions"].as_array().is_some_and(|all| {
            all.iter()
                .any(|s| s["id"] == done.id.as_str() && s["status"] != "Running")
        })
    });
    assert_eq!(
        client.request(&Request::Forget {
            id: done.id.clone()
        }),
        Message::Ok
    );
    assert_eq!(client.list().len(), 1);
    let snapshot = wait_for_snapshot(&daemon.home, |v| {
        v["sessions"].as_array().map(Vec::len) == Some(1)
    });
    assert_eq!(snapshot["sessions"][0]["id"], live.id.as_str());
    let _ = client.request(&Request::Kill { id: live.id });
}

#[test]
fn forgetting_a_running_session_replies_still_running() {
    let daemon = start_daemon();
    let mut client = connect(&daemon.home);
    let live = client.create(&["sleep", "30"]);
    match client.request(&Request::Forget {
        id: live.id.clone(),
    }) {
        Message::Error { code, .. } => assert_eq!(code, "still_running"),
        other => panic!("expected Error, got {other:?}"),
    }
    assert_eq!(client.list().iter().filter(|s| s.id == live.id).count(), 1);
    let _ = client.request(&Request::Kill { id: live.id });
}

#[test]
fn a_missing_folder_replies_bad_cwd_and_creates_nothing() {
    let daemon = start_daemon();
    let mut client = connect(&daemon.home);
    let missing = daemon.home.join("aj");
    let spec = SpawnSpec {
        command: vec!["sleep".into(), "30".into()],
        cwd: missing.clone(),
        env: BTreeMap::new(),
        cols: 80,
        rows: 24,
        title: None,
    };
    assert_eq!(
        client.request(&Request::Create(spec)),
        Message::Error {
            code: "bad_cwd".into(),
            message: format!("Folder not found: {}", missing.display()),
        }
    );
    assert_eq!(client.list().len(), 0);
}

#[test]
fn a_relative_folder_replies_bad_cwd_and_creates_nothing() {
    let daemon = start_daemon();
    let mut client = connect(&daemon.home);
    let spec = SpawnSpec {
        command: vec!["sleep".into(), "30".into()],
        cwd: PathBuf::from("src"),
        env: BTreeMap::new(),
        cols: 80,
        rows: 24,
        title: None,
    };
    assert_eq!(
        client.request(&Request::Create(spec)),
        Message::Error {
            code: "bad_cwd".into(),
            message: "Folder not found: src".into(),
        }
    );
    assert_eq!(client.list().len(), 0);
}

/// Lists until `done` holds for the one session, or panics after `DEADLINE` with the last listing.
fn list_until(client: &mut Client, what: &str, done: impl Fn(&SessionInfo) -> bool) -> SessionInfo {
    let start = Instant::now();
    loop {
        let listed = client.list();
        assert_eq!(listed.len(), 1, "one session: {listed:?}");
        if done(&listed[0]) {
            return listed[0].clone();
        }
        assert!(start.elapsed() < DEADLINE, "never {what}: {:?}", listed[0]);
        sleep(Duration::from_millis(50));
    }
}

fn input(client: &mut Client, id: &str, text: &str) {
    let request = Request::Input {
        id: id.to_string(),
        data: Bytes(text.as_bytes().to_vec()),
    };
    assert_eq!(client.request(&request), Message::Ok);
}

/// An interactive shell without rc files, so it runs foreground jobs in their own process group. Chosen by system and
/// not by what is installed, so that a failure is the same on every computer.
#[cfg(target_os = "macos")]
const SHELL: [&str; 3] = ["/bin/zsh", "-f", "-i"];
#[cfg(all(unix, not(target_os = "macos")))]
const SHELL: [&str; 4] = ["/bin/bash", "--noprofile", "--norc", "-i"];

#[cfg(unix)]
#[test]
fn a_shell_that_changes_folder_is_listed_in_its_new_folder() {
    let daemon = start_daemon();
    let mut client = connect(&daemon.home);
    let target = short_tmp();
    let target = target.path().canonicalize().expect("canonical");
    let info = client.create(&SHELL);
    let running = wait_for_snapshot(&daemon.home, |v| v["sessions"][0]["status"] == "Running");
    let saved = running["sessions"][0]
        .as_object()
        .expect("one saved session");
    assert_eq!(
        saved.len(),
        5,
        "the live place is never persisted: {saved:?}"
    );
    input(&mut client, &info.id, &format!("cd {}\n", target.display()));
    let listed = list_until(&mut client, "moved", |s| {
        s.live_cwd.as_deref() == Some(target.as_path())
    });
    assert_eq!(
        listed.cwd,
        PathBuf::from("/tmp"),
        "the creation folder is kept as is"
    );
    input(&mut client, &info.id, "exit\n");
}

#[cfg(unix)]
#[test]
fn a_foreground_program_is_named_and_the_bare_shell_is_not() {
    let daemon = start_daemon();
    let mut client = connect(&daemon.home);
    let info = client.create(&SHELL);
    // Until the shell has its name, it may still be seen under that of the service.
    let bare = list_until(&mut client, "at its prompt", |s| {
        s.live_cwd.is_some() && s.foreground.is_none()
    });
    assert_eq!(bare.foreground, None, "the shell itself at its prompt");
    input(&mut client, &info.id, "sleep 30\n");
    // A program just started still has the shell's name for an instant, until it takes the shell's place.
    let busy = list_until(&mut client, "running sleep", |s| {
        s.foreground.as_deref() == Some("sleep")
    });
    assert_eq!(
        busy.live_cwd, bare.live_cwd,
        "sleep runs where the shell is"
    );
    assert_eq!(client.request(&Request::Kill { id: info.id }), Message::Ok);
}

#[test]
fn an_exited_session_has_no_place() {
    let daemon = start_daemon();
    let mut client = connect(&daemon.home);
    client.create(&["sh", "-c", "exit 0"]);
    let exited = list_until(&mut client, "exited", |s| {
        s.status != SessionStatus::Running
    });
    assert_eq!(
        (exited.live_cwd, exited.foreground, exited.git),
        (None, None, None)
    );
}

#[cfg(unix)]
#[test]
fn a_program_run_through_a_symlink_is_named_after_the_symlink() {
    let daemon = start_daemon();
    let mut client = connect(&daemon.home);
    let bin = short_tmp();
    let link = bin.path().join("kyratool");
    std::os::unix::fs::symlink("/bin/sleep", &link).expect("symlink");
    let info = client.create(&SHELL);
    list_until(&mut client, "located", |s| s.live_cwd.is_some());
    input(&mut client, &info.id, &format!("{} 30\n", link.display()));
    list_until(&mut client, "named as typed, not as its target", |s| {
        s.foreground.as_deref() == Some("kyratool")
    });
    assert_eq!(client.request(&Request::Kill { id: info.id }), Message::Ok);
}

#[cfg(unix)]
/// Pids a fake agent wrote; any still alive when the test ends (it failed midway) are SIGKILLed by exact pid.
struct AgentPids(Vec<libc::pid_t>);

#[cfg(unix)]
impl Drop for AgentPids {
    fn drop(&mut self) {
        for &pid in self.0.iter().filter(|&&pid| alive(pid)) {
            // SAFETY: plain syscall on a pid this test's own fake agent started.
            unsafe { libc::kill(pid, libc::SIGKILL) };
        }
    }
}

#[cfg(unix)]
fn alive(pid: libc::pid_t) -> bool {
    // SAFETY: signal 0 only checks existence.
    unsafe { libc::kill(pid, 0) == 0 }
}

#[cfg(unix)]
fn count_alive(pids: &[libc::pid_t]) -> usize {
    pids.iter().filter(|&&pid| alive(pid)).count()
}

#[cfg(unix)]
/// A bash script run through a symlink named `claude`, so it is named like the real agent. It starts two
/// children in its own group, one in a group of its own, and `extra` more; it writes every pid to `pids`.
struct FakeAgent {
    _dir: TempDir,
    link: PathBuf,
    script: PathBuf,
    pids: PathBuf,
}

#[cfg(unix)]
fn fake_agent(extra: &str) -> FakeAgent {
    let dir = short_tmp();
    let link = dir.path().join("claude");
    std::os::unix::fs::symlink("/bin/bash", &link).expect("symlink");
    let pids = dir.path().join("pids");
    let script = dir.path().join("agent.sh");
    let body = format!(
        "sleep 60 & a=$!\nsleep 60 & b=$!\nperl -e 'setpgrp(0,0); exec @ARGV' sleep 60 & c=$!\n{extra}\n\
         echo $$ $a $b $c $d > {pids}.tmp && mv {pids}.tmp {pids}\nwait\n",
        pids = pids.display()
    );
    std::fs::write(&script, body).expect("script");
    FakeAgent {
        _dir: dir,
        link,
        script,
        pids,
    }
}

#[cfg(unix)]
impl FakeAgent {
    /// Types the agent's command into the session, then waits for its pids and for it to be in front.
    fn start(&self, client: &mut Client, id: &str) -> AgentPids {
        input(
            client,
            id,
            &format!("{} {}\n", self.link.display(), self.script.display()),
        );
        let start = Instant::now();
        let pids = loop {
            if let Ok(text) = std::fs::read_to_string(&self.pids) {
                break text
                    .split_whitespace()
                    .map(|pid| pid.parse().expect("pid"))
                    .collect::<Vec<libc::pid_t>>();
            }
            assert!(
                start.elapsed() < DEADLINE,
                "the fake agent never wrote its pids"
            );
            sleep(Duration::from_millis(20));
        };
        list_until(client, "agent in front", |s| {
            s.foreground.as_deref() == Some("claude")
        });
        AgentPids(pids)
    }
}

#[cfg(unix)]
/// True once the shell echoes a fresh marker, proving it is alive and reading input.
fn shell_answers(home: &Path, id: &str, marker: u32) -> bool {
    let mut watcher = connect(home);
    watcher.attach(id);
    let mut typist = connect(home);
    input(&mut typist, id, &format!("echo kyra-$((6*{marker}))\n"));
    let expected = format!("kyra-{}", 6 * marker);
    let mut seen = Vec::new();
    let start = Instant::now();
    while start.elapsed() < DEADLINE {
        match watcher.recv() {
            Message::Output { data, .. } => seen.extend_from_slice(&data.0),
            Message::Exited { .. } => return false,
            other => panic!("unexpected {other:?}"),
        }
        if contains(&seen, expected.as_bytes()) {
            return true;
        }
    }
    false
}

fn agents(client: &mut Client) -> Vec<kyra_protocol::AgentInfo> {
    match client.request(&Request::AgentSummary) {
        Message::Agents(list) => list,
        other => panic!("expected Agents, got {other:?}"),
    }
}

/// A stop may take the whole SIGTERM grace and its settle time, longer than an ordinary reply.
fn stop(client: &mut Client, id: &str) -> Message {
    let patient = DEADLINE * 2;
    client
        .stream
        .set_read_timeout(Some(patient))
        .expect("timeout");
    let reply = client.request(&Request::StopAgent { id: id.to_string() });
    client
        .stream
        .set_read_timeout(Some(DEADLINE))
        .expect("timeout");
    reply
}

#[cfg(unix)]
fn shell_session(client: &mut Client) -> SessionInfo {
    let info = client.create(&SHELL);
    list_until(client, "located", |s| s.live_cwd.is_some());
    info
}

#[cfg(unix)]
#[test]
fn an_agent_is_listed_once_with_the_footprint_of_its_process_tree() {
    let daemon = start_daemon();
    let mut client = connect(&daemon.home);
    let bare = shell_session(&mut client);
    assert_eq!(agents(&mut client).len(), 0, "a bare shell is no agent");
    let agent = fake_agent("d=");
    let pids = agent.start(&mut client, &bare.id);
    assert_eq!(pids.0.len(), 4);
    let listed = agents(&mut client);
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(
        (listed[0].session_id.as_str(), listed[0].name.as_str()),
        (bare.id.as_str(), "claude")
    );
    assert!(listed[0].footprint_kib > 0);
    assert_eq!(stop(&mut client, &bare.id), Message::Ok);
}

#[cfg(unix)]
#[test]
fn stopping_the_agent_ends_its_four_processes_and_keeps_the_shell() {
    let daemon = start_daemon();
    let mut client = connect(&daemon.home);
    let info = shell_session(&mut client);
    match stop(&mut client, &info.id) {
        Message::Error { code, .. } => assert_eq!(code, "no_agent"),
        other => panic!("a bare shell has no agent to stop, got {other:?}"),
    }
    assert!(
        shell_answers(&daemon.home, &info.id, 1),
        "the bare shell survives the refused stop"
    );
    let pids = fake_agent("d=").start(&mut client, &info.id);
    assert_eq!(count_alive(&pids.0), 4);
    let start = Instant::now();
    assert_eq!(stop(&mut client, &info.id), Message::Ok);
    assert!(
        start.elapsed() < kyra_sessiond::sessions::STOP_GRACE,
        "SIGTERM alone reached all of them, the stray group included"
    );
    assert_eq!(
        count_alive(&pids.0),
        0,
        "every agent process is gone: {:?}",
        pids.0
    );
    assert!(
        shell_answers(&daemon.home, &info.id, 2),
        "the shell outlives its agent"
    );
    list_until(&mut client, "back at the prompt", |s| {
        s.foreground.is_none()
    });
}

#[cfg(unix)]
#[test]
fn a_program_that_is_not_an_agent_is_never_stopped() {
    let daemon = start_daemon();
    let mut client = connect(&daemon.home);
    let info = shell_session(&mut client);
    input(&mut client, &info.id, "sleep 30\n");
    list_until(&mut client, "running sleep", |s| {
        s.foreground.as_deref() == Some("sleep")
    });
    match stop(&mut client, &info.id) {
        Message::Error { code, .. } => assert_eq!(code, "no_agent"),
        other => panic!("sleep is no agent, got {other:?}"),
    }
    let listed = list_until(&mut client, "listed", |_| true);
    assert_eq!(
        listed.foreground.as_deref(),
        Some("sleep"),
        "sleep keeps running"
    );
    assert_eq!(client.request(&Request::Kill { id: info.id }), Message::Ok);
}

#[cfg(unix)]
#[test]
fn a_child_ignoring_sigterm_is_gone_after_the_kill_step() {
    let daemon = start_daemon();
    let mut client = connect(&daemon.home);
    let info = shell_session(&mut client);
    let pids = fake_agent("(trap '' TERM; exec sleep 60) & d=$!").start(&mut client, &info.id);
    assert_eq!(pids.0.len(), 5);
    let start = Instant::now();
    assert_eq!(stop(&mut client, &info.id), Message::Ok);
    assert!(
        start.elapsed() >= kyra_sessiond::sessions::STOP_GRACE,
        "only SIGKILL ends it, after the grace"
    );
    assert_eq!(count_alive(&pids.0), 0, "{:?}", pids.0);
    assert!(shell_answers(&daemon.home, &info.id, 3));
}

#[cfg(unix)]
#[test]
fn sigterm_writes_the_snapshot() {
    let mut daemon = start_daemon();
    let mut client = connect(&daemon.home);
    let info = client.create(&["sleep", "30"]);
    let snapshot = daemon.home.join("sessions.json");
    // The list was written when the terminal started; without it only the signal can bring it back.
    let start = Instant::now();
    while std::fs::remove_file(&snapshot).is_err() {
        assert!(start.elapsed() < DEADLINE, "no snapshot after the create");
        sleep(Duration::from_millis(20));
    }

    // SAFETY: SIGTERM to the daemon this test started.
    unsafe { libc::kill(daemon.child.id() as i32, libc::SIGTERM) };
    let status = daemon.child.wait().expect("the daemon ends");

    assert_eq!(
        status.signal(),
        Some(libc::SIGTERM),
        "it still ends by the signal"
    );
    let written = read_snapshot(&daemon.home);
    assert_eq!(written.len(), 1);
    assert_eq!(written[0].id, info.id);
    assert_eq!(written[0].status, SessionStatus::Running);
}

/// What every system's service does, on the system the tests run on: its `sh` and `sleep` are Git's on Windows.
#[test]
fn a_lane_outlives_the_client_that_made_it() {
    let tmp = short_tmp();
    let home = tmp.path().join("José Pérez");
    kyra_os::private::create_folder(&home).expect("home");
    let child = daemon_command(&home).spawn().expect("spawn daemon");
    let daemon = Daemon {
        child,
        home,
        _tmp: tmp,
    };
    let info = connect(&daemon.home).create(&["sh", "-c", "echo ready; sleep 30"]);

    let start = Instant::now();
    loop {
        // Each look is a client of its own.
        let replay = connect(&daemon.home).attach(&info.id).concat();
        if contains(&replay, b"ready") {
            break;
        }
        assert!(start.elapsed() < DEADLINE, "never replayed `ready`");
        sleep(Duration::from_millis(50));
    }
    let mut client = connect(&daemon.home);
    assert_eq!(client.list()[0].status, SessionStatus::Running);
    assert_eq!(client.request(&Request::Kill { id: info.id }), Message::Ok);
}

#[cfg(windows)]
mod windows {
    use super::*;
    use kyra_os::processes::exists;

    /// A shell of Windows takes its time to start on a computer at work.
    const PATIENCE: Duration = Duration::from_secs(30);
    /// `cmd` with a prompt that says the folder, as Kyra starts it.
    const CMD: [&str; 5] = ["cmd", "/d", "/k", "prompt", r"$e]9;9;$P$e\$P$G"];
    const GIT_BASH: [&str; 3] = [r"C:\Program Files\Git\bin\bash.exe", "--login", "-i"];
    /// Where the stand-in agent writes its number and that of its child.
    const PIDS: &str = "KYRA_TEST_PIDS";

    fn listed_until(
        client: &mut Client,
        what: &str,
        done: impl Fn(&SessionInfo) -> bool,
    ) -> SessionInfo {
        let start = Instant::now();
        loop {
            let listed = client.list();
            assert_eq!(listed.len(), 1, "one session: {listed:?}");
            if done(&listed[0]) {
                return listed[0].clone();
            }
            assert!(start.elapsed() < PATIENCE, "never {what}: {:?}", listed[0]);
            sleep(Duration::from_millis(100));
        }
    }

    fn wait_to_show(home: &Path, id: &str, text: &str) {
        let start = Instant::now();
        loop {
            let replay = connect(home).attach(id).concat();
            if contains(&replay, text.as_bytes()) {
                return;
            }
            assert!(
                start.elapsed() < PATIENCE,
                "never {text:?}: {:?}",
                String::from_utf8_lossy(&replay)
            );
            sleep(Duration::from_millis(100));
        }
    }

    fn same_folder(said: Option<&Path>, folder: &Path) -> bool {
        let whole = |path: &Path| std::fs::canonicalize(path).ok();
        said.and_then(whole)
            .is_some_and(|said| Some(said) == whole(folder))
    }

    #[test]
    fn a_folder_the_prompt_says_is_where_the_lane_is() {
        let daemon = start_daemon();
        let mut client = connect(&daemon.home);
        let info = client.create(&CMD);
        let tmp = short_tmp();
        let folder = tmp.path().join("José Pérez");
        std::fs::create_dir(&folder).expect("folder");
        wait_to_show(&daemon.home, &info.id, ">");
        let bare = listed_until(&mut client, "at its prompt", |s| s.live_cwd.is_some());
        assert_eq!(bare.foreground, None, "the shell itself");

        let cd = format!("cd /d \"{}\"\r", folder.display());
        input(&mut client, &info.id, &cd);

        listed_until(&mut client, "moved", |s| {
            same_folder(s.live_cwd.as_deref(), &folder)
        });
    }

    #[test]
    fn git_bash_at_its_prompt_has_nothing_in_front_and_then_its_newest_program() {
        let daemon = start_daemon();
        let mut client = connect(&daemon.home);
        let info = client.create(&GIT_BASH);
        wait_to_show(&daemon.home, &info.id, "$ ");
        listed_until(&mut client, "at its prompt", |s| s.foreground.is_none());

        input(&mut client, &info.id, "sleep 30\r");

        listed_until(&mut client, "running sleep", |s| {
            s.foreground.as_deref() == Some("sleep")
        });
        assert_eq!(client.request(&Request::Kill { id: info.id }), Message::Ok);
    }

    /// Not a test by itself: the program the test below runs under the name of an agent, with a child of its own.
    #[test]
    #[ignore = "a stand-in agent for the tests"]
    fn a_stand_in_agent() {
        let Some(file) = std::env::var_os(PIDS) else {
            return;
        };
        let mut child = Command::new("ping")
            .args(["-n", "60", "127.0.0.1"])
            .stdout(Stdio::null())
            .spawn()
            .expect("ping");
        let pids = format!("{} {}\n", std::process::id(), child.id());
        std::fs::write(file, pids).expect("pids");
        // Ends by itself if the test that started it is gone.
        sleep(Duration::from_secs(60));
        let _ = child.kill();
        let _ = child.wait();
    }

    #[test]
    fn an_agent_is_listed_with_its_folder_and_stopped_with_its_children_and_the_shell_stays() {
        let daemon = start_daemon();
        let mut client = connect(&daemon.home);
        let tmp = short_tmp();
        let folder = tmp.path().join("work");
        std::fs::create_dir(&folder).expect("folder");
        let claude = tmp.path().join("claude.exe");
        std::fs::copy(std::env::current_exe().expect("this program"), &claude).expect("copy");
        let pids = tmp.path().join("pids");
        let spec = SpawnSpec {
            command: CMD.map(String::from).to_vec(),
            cwd: lane_folder(),
            env: BTreeMap::from([(PIDS.to_string(), pids.display().to_string())]),
            cols: 200,
            rows: 24,
            title: None,
        };
        let info = match client.request(&Request::Create(spec)) {
            Message::Created(info) => info,
            other => panic!("expected Created, got {other:?}"),
        };
        wait_to_show(&daemon.home, &info.id, ">");
        match stop(&mut client, &info.id) {
            Message::Error { code, .. } => assert_eq!(code, "no_agent"),
            other => panic!("a bare shell has no agent to stop, got {other:?}"),
        }

        // In a folder of its own, while the prompt says the lane's.
        let start = format!(
            "start \"\" /d \"{}\" /b \"{}\" --exact windows::a_stand_in_agent --ignored --nocapture\r",
            folder.display(),
            claude.display()
        );
        input(&mut client, &info.id, &start);

        let clock = Instant::now();
        let pids: Vec<u32> = loop {
            let text = std::fs::read_to_string(&pids).unwrap_or_default();
            if text.ends_with('\n') {
                break text
                    .split_whitespace()
                    .map(|pid| pid.parse().expect("pid"))
                    .collect();
            }
            assert!(
                clock.elapsed() < PATIENCE,
                "no agent: {}",
                String::from_utf8_lossy(&connect(&daemon.home).attach(&info.id).concat())
            );
            sleep(Duration::from_millis(50));
        };
        listed_until(&mut client, "the agent in front, in its folder", |s| {
            s.foreground.as_deref() == Some("claude") && same_folder(s.live_cwd.as_deref(), &folder)
        });
        let listed = agents(&mut client);
        assert_eq!(listed.len(), 1, "{listed:?}");
        assert_eq!(
            (listed[0].session_id.as_str(), listed[0].name.as_str()),
            (info.id.as_str(), "claude")
        );
        assert!(listed[0].footprint_kib > 0);

        assert_eq!(stop(&mut client, &info.id), Message::Ok);

        assert!(pids.iter().all(|&pid| !exists(pid)), "{pids:?}");
        assert_eq!(agents(&mut client).len(), 0);
        input(&mut client, &info.id, "echo kyra^-alive\r");
        wait_to_show(&daemon.home, &info.id, "kyra-alive");
        assert_eq!(client.request(&Request::Kill { id: info.id }), Message::Ok);
    }
}

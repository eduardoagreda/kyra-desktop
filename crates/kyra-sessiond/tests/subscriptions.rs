//! The server run in-process, so the registry's subscriber counts are observable.

use kyra_protocol::{read_frame, write_frame, FrameError, Message, Request, SpawnSpec};
use kyra_sessiond::ipc::{serve, Instance};
use kyra_sessiond::sessions::Registry;
use std::collections::BTreeMap;
// The harness's socket: a named pipe on Windows.
#[cfg(windows)]
use kyra_os::channel::Stream as UnixStream;
#[cfg(unix)]
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::thread::{self, sleep};
use std::time::{Duration, Instant};
use tempfile::TempDir;

const DEADLINE: Duration = Duration::from_secs(10);

struct Server {
    registry: Arc<Registry>,
    socket: std::path::PathBuf,
    _tmp: TempDir,
}

fn start_server() -> Server {
    let mut builder = tempfile::Builder::new();
    builder.prefix("k");
    let tmp = if cfg!(unix) {
        builder.tempdir_in("/tmp")
    } else {
        builder.tempdir()
    }
    .expect("tempdir");
    let home = tmp.path().join("h");
    let instance = Instance::acquire(&home).expect("acquire");
    let socket = instance.socket_path();
    let registry = Registry::new();
    let served = Arc::clone(&registry);
    // Serves until the test process exits.
    thread::spawn(move || serve(&instance, served));
    let start = Instant::now();
    while UnixStream::connect(&socket).is_err() {
        assert!(start.elapsed() < DEADLINE, "server never accepted");
        sleep(Duration::from_millis(20));
    }
    Server {
        registry,
        socket,
        _tmp: tmp,
    }
}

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

fn wait_for_count(registry: &Registry, id: &str, want: usize) {
    let start = Instant::now();
    loop {
        let got = registry.subscriber_count(id).expect("count");
        if got == want {
            return;
        }
        assert!(
            start.elapsed() < DEADLINE,
            "subscriber count stayed {got}, wanted {want}"
        );
        sleep(Duration::from_millis(20));
    }
}

fn attach(socket: &std::path::Path, id: &str) -> UnixStream {
    let mut stream = UnixStream::connect(socket).expect("connect");
    stream.set_read_timeout(Some(DEADLINE)).expect("timeout");
    write_frame(&mut stream, &Request::Attach { id: id.into() }).expect("send");
    loop {
        match read_frame::<_, Message>(&mut stream).expect("recv") {
            Message::ReplayEnd { .. } => return stream,
            Message::Replay { .. } => {}
            other => panic!("unexpected {other:?}"),
        }
    }
}

#[test]
fn a_disconnected_client_unsubscribes_from_an_idle_session() {
    let server = start_server();
    let info = server.registry.create(spec(&["cat"])).expect("create");
    let client = attach(&server.socket, &info.id);
    wait_for_count(&server.registry, &info.id, 1);
    drop(client);
    wait_for_count(&server.registry, &info.id, 0);
    server.registry.kill(&info.id).expect("kill");
}

#[test]
fn a_client_that_stops_reading_is_dropped_and_others_are_still_served() {
    let server = start_server();
    let info = server
        .registry
        .create(spec(&[
            "sh",
            "-c",
            "sleep 0.5; yes xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx",
        ]))
        .expect("create");
    let stalled = attach(&server.socket, &info.id);
    wait_for_count(&server.registry, &info.id, 1);
    // `stalled` never reads again while the session floods.
    wait_for_count(&server.registry, &info.id, 0);

    let mut fresh = attach(&server.socket, &info.id);
    let message: Message = read_frame(&mut fresh).expect("a fresh client still gets live output");
    assert!(matches!(message, Message::Output { .. }), "got {message:?}");
    server.registry.kill(&info.id).expect("kill");

    // The cut-off client is told by a closed socket, after the frames already buffered for it.
    let mut stalled = stalled;
    loop {
        match read_frame::<_, Message>(&mut stalled) {
            Ok(_) => {}
            Err(FrameError::Eof) => break,
            Err(other) => panic!("expected a clean close, got {other:?}"),
        }
    }
}

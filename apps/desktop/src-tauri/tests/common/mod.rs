//! Helpers shared by the integration tests: a real daemon on a throwaway `KYRA_HOME`.
#![allow(dead_code)] // each test crate uses a subset

pub mod fake_daemon;
pub mod program;
pub mod repo;

use kyra_protocol::{read_frame, write_frame, Message, Request, SpawnSpec};
use std::collections::BTreeMap;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::thread::sleep;
use std::time::{Duration, Instant};
use tempfile::TempDir;

pub const DEADLINE: Duration = Duration::from_secs(10);

pub fn sessiond_bin() -> PathBuf {
    if let Some(bin) = std::env::var_os("KYRA_SESSIOND_BIN") {
        return PathBuf::from(bin);
    }
    let bin = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../target/debug/kyra-sessiond");
    assert!(bin.exists(), "build it first: cargo build -p kyra-sessiond");
    bin
}

/// Short path: macOS limits `sun_path` to about 104 bytes.
pub fn short_tmp() -> TempDir {
    tempfile::Builder::new()
        .prefix("k")
        .tempdir_in("/tmp")
        .expect("tempdir")
}

pub fn sleep_spec() -> SpawnSpec {
    SpawnSpec {
        command: vec!["sleep".into(), "30".into()],
        cwd: PathBuf::from("/tmp"),
        env: BTreeMap::new(),
        cols: 80,
        rows: 24,
        title: None,
    }
}

pub fn alive(pid: u32) -> bool {
    // SAFETY: signal 0 only probes for existence.
    unsafe { libc::kill(pid as i32, 0) == 0 }
}

/// One request straight on the socket, independent of the client under test.
pub fn raw_request(home: &Path, request: &Request) -> Option<Message> {
    let mut stream = UnixStream::connect(home.join("sessiond.sock")).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    write_frame(&mut stream, request).ok()?;
    read_frame(&mut stream).ok()
}

/// Kills the sessions and every daemon pid it was given when the test ends, pass or fail.
pub struct Cleanup {
    pub home: PathBuf,
    pub pids: Vec<u32>,
    pub helper: Option<Child>,
    _tmp: TempDir,
}

impl Cleanup {
    pub fn new() -> Self {
        let tmp = short_tmp();
        Cleanup {
            home: tmp.path().join("h"),
            pids: Vec::new(),
            helper: None,
            _tmp: tmp,
        }
    }

    pub fn marker(&self) -> PathBuf {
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

pub fn wait_for(what: &str, mut ready: impl FnMut() -> bool) {
    let start = Instant::now();
    while !ready() {
        assert!(start.elapsed() < DEADLINE, "timed out waiting for {what}");
        sleep(Duration::from_millis(20));
    }
}

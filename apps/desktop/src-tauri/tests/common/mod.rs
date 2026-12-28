//! Helpers shared by the integration tests: a real daemon on a throwaway `KYRA_HOME`.
#![allow(dead_code)] // each test crate uses a subset

pub mod fake_daemon;
pub mod program;
pub mod repo;

use kyra_protocol::{read_frame, write_frame, Message, Request, SpawnSpec};
use std::collections::BTreeMap;
use std::os::fd::AsRawFd;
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
        // A test that failed half way may have left a service it never listed.
        if self.home.starts_with(self._tmp.path()) {
            end_whoever_answers(&self.home);
        }
    }
}

/// SIGKILLs the process serving the socket in `home`, which must be a test's own temporary home:
/// whatever answers there was started under it. Never this process, which hosts the fakes.
fn end_whoever_answers(home: &Path) {
    let Ok(stream) = UnixStream::connect(home.join("sessiond.sock")) else {
        return;
    };
    if let Some(pid) = peer_pid(&stream) {
        if pid > 1 && u32::try_from(pid) != Ok(std::process::id()) {
            // SAFETY: SIGKILL to the listener on this test's own socket.
            unsafe { libc::kill(pid, libc::SIGKILL) };
        }
    }
}

#[cfg(target_os = "macos")]
fn peer_pid(stream: &UnixStream) -> Option<libc::pid_t> {
    let mut pid: libc::pid_t = 0;
    let mut len = std::mem::size_of::<libc::pid_t>() as libc::socklen_t;
    // SAFETY: `pid` and `len` outlive the call and `len` is the size of `pid`.
    let rc = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_LOCAL,
            libc::LOCAL_PEERPID,
            std::ptr::addr_of_mut!(pid).cast(),
            &mut len,
        )
    };
    (rc == 0).then_some(pid)
}

#[cfg(target_os = "linux")]
fn peer_pid(stream: &UnixStream) -> Option<libc::pid_t> {
    let mut cred = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: `cred` and `len` outlive the call and `len` is the size of `cred`.
    let rc = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            std::ptr::addr_of_mut!(cred).cast(),
            &mut len,
        )
    };
    (rc == 0).then_some(cred.pid)
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn peer_pid(_stream: &UnixStream) -> Option<libc::pid_t> {
    None
}

pub fn wait_for(what: &str, mut ready: impl FnMut() -> bool) {
    let start = Instant::now();
    while !ready() {
        assert!(start.elapsed() < DEADLINE, "timed out waiting for {what}");
        sleep(Duration::from_millis(20));
    }
}

//! `kyra-sessiond open`: another program of the same user opens a lane, through a contract of its own.

use kyra_protocol::{read_frame, write_frame, Message, Request, SessionInfo, SessionStatus};
use serde_json::Value;
// The harness's socket: a named pipe on Windows.
#[cfg(windows)]
use kyra_os::channel::{Listener, Stream as UnixStream};
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
#[cfg(unix)]
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output};
use std::thread::sleep;
use std::time::{Duration, Instant};
use tempfile::TempDir;

const DEADLINE: Duration = Duration::from_secs(5);

/// A private, short home (macOS limits `sun_path` to about 104 bytes); whatever daemon serves it ends with the test.
struct Home {
    path: PathBuf,
    daemon: Option<Child>,
    _tmp: TempDir,
}

impl Home {
    fn new() -> Home {
        let mut builder = tempfile::Builder::new();
        builder.prefix("k");
        let tmp = if cfg!(unix) {
            builder.tempdir_in("/tmp")
        } else {
            builder.tempdir()
        }
        .expect("tempdir");
        let path = tmp.path().join("h");
        // Of its owner alone on every system.
        kyra_os::private::create_folder(&path).expect("home");
        Home {
            path,
            daemon: None,
            _tmp: tmp,
        }
    }

    fn with_daemon() -> Home {
        let mut home = Home::new();
        let child = Command::new(env!("CARGO_BIN_EXE_kyra-sessiond"))
            .arg("serve")
            .env("KYRA_HOME", &home.path)
            .spawn()
            .expect("spawn daemon");
        home.daemon = Some(child);
        home.list();
        home
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_kyra-sessiond"))
            .args(args)
            .env("KYRA_HOME", &self.path)
            .output()
            .expect("run kyra-sessiond")
    }

    fn list(&self) -> Vec<SessionInfo> {
        let start = Instant::now();
        let mut stream = loop {
            match UnixStream::connect(self.path.join("sessiond.sock").as_path()) {
                Ok(stream) => break stream,
                Err(error) => {
                    assert!(start.elapsed() < DEADLINE, "no daemon answered: {error}");
                    sleep(Duration::from_millis(20));
                }
            }
        };
        stream.set_read_timeout(Some(DEADLINE)).expect("timeout");
        write_frame(&mut stream, &Request::List).expect("send");
        match read_frame(&mut stream).expect("reply") {
            Message::Sessions(list) => list,
            other => panic!("expected sessions, got {other:?}"),
        }
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        if let Some(child) = &mut self.daemon {
            let _ = child.kill();
            let _ = child.wait();
        }
        // A daemon `open` started answers on the socket; the socket says which process it is.
        if let Some(pid) = UnixStream::connect(self.path.join("sessiond.sock").as_path())
            .ok()
            .and_then(|stream| peer_pid(&stream))
        {
            end(pid);
        }
    }
}

/// Ends the service that answered on a home's socket.
#[cfg(unix)]
fn end(pid: libc::pid_t) {
    // A stand-in service listens in this very process.
    if pid as u32 != std::process::id() {
        // SAFETY: plain signal to a pid the system just named as the socket's owner.
        unsafe { libc::kill(pid, libc::SIGTERM) };
    }
}

#[cfg(windows)]
fn end(pid: u32) {
    if pid != std::process::id() {
        let _ = kyra_os::stop::kill_hard(pid);
    }
}

#[cfg(windows)]
fn peer_pid(stream: &UnixStream) -> Option<u32> {
    stream.peer_pid()
}

/// Pid of the process listening on the other end of `stream`, if the system says.
#[cfg(target_os = "macos")]
fn peer_pid(stream: &UnixStream) -> Option<libc::pid_t> {
    use std::os::fd::AsRawFd;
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
    (rc == 0 && pid > 0).then_some(pid)
}

#[cfg(target_os = "linux")]
fn peer_pid(stream: &UnixStream) -> Option<libc::pid_t> {
    use std::os::fd::AsRawFd;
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
    (rc == 0 && cred.pid > 0).then_some(cred.pid)
}

/// A stand-in session service on `home`'s socket that answers each request with `reply`
/// (`None` hangs up without answering).
fn fake_service(home: &Home, reply: fn(Request) -> Option<Message>) {
    let socket = home.path.join("sessiond.sock");
    #[cfg(unix)]
    let listener = UnixListener::bind(socket).expect("bind");
    #[cfg(windows)]
    let listener = Listener::bind(&socket).expect("bind");
    std::thread::spawn(move || {
        #[cfg(unix)]
        let streams = listener.incoming();
        #[cfg(windows)]
        let streams = std::iter::repeat_with(|| listener.accept());
        for stream in streams {
            let mut stream = stream.expect("stream");
            let Ok(request) = read_frame::<_, Request>(&mut stream) else {
                continue;
            };
            if let Some(message) = reply(request) {
                let _ = write_frame(&mut stream, &message);
            }
        }
    });
}

fn json_line(out: &Output) -> Value {
    let text = String::from_utf8(out.stdout.clone()).expect("utf-8");
    assert_eq!(text.lines().count(), 1, "one line: {text:?}");
    serde_json::from_str(text.trim()).expect("json")
}

fn folder() -> (TempDir, String) {
    let dir = tempfile::tempdir().expect("folder");
    let path = dir
        .path()
        .canonicalize()
        .expect("canonical")
        .display()
        .to_string();
    // Windows writes a whole path in a form that not every program takes as its folder.
    let path = path.strip_prefix(r"\\?\").map(String::from).unwrap_or(path);
    (dir, path)
}

fn open_report(home: &Home, cwd: &str) -> (Output, Vec<SessionInfo>) {
    let out = home.run(&[
        "open", "--cwd", cwd, "--title", "Report", "--", "sleep", "30",
    ]);
    let list = home.list();
    (out, list)
}

#[test]
fn entry_names_its_version() {
    let home = Home::new();
    let out = home.run(&["entry"]);
    assert!(out.status.success());
    assert_eq!(json_line(&out), serde_json::json!({"entry": 1}));
}

#[test]
fn open_starts_a_lane_with_its_title_and_folder() {
    let home = Home::with_daemon();
    let (_dir, cwd) = folder();

    let (out, list) = open_report(&home, &cwd);

    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let line = json_line(&out);
    assert_eq!(line["entry"], 1);
    assert_eq!(list.len(), 1);
    let lane = &list[0];
    assert_eq!(line["id"], lane.id.as_str());
    assert_eq!(lane.title.as_deref(), Some("Report"));
    assert_eq!(lane.cwd, Path::new(&cwd));
    assert_eq!(lane.command, ["sleep", "30"]);
    assert_eq!(lane.status, SessionStatus::Running);
}

#[test]
fn open_starts_the_daemon_when_none_runs() {
    let home = Home::new();
    let (_dir, cwd) = folder();

    let (out, list) = open_report(&home, &cwd);

    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].title.as_deref(), Some("Report"));
}

#[test]
fn open_refuses_a_missing_folder() {
    let home = Home::with_daemon();

    let out = home.run(&["open", "--cwd", "/no/such/folder", "--", "sleep", "30"]);

    assert_eq!(out.status.code(), Some(1));
    let line = json_line(&out);
    assert_eq!(line["entry"], 1);
    assert_eq!(line["error"]["code"], "bad_cwd");
    assert!(home.list().is_empty());
}

#[test]
fn open_without_a_command_is_a_usage_error() {
    let home = Home::new();

    let out = home.run(&["open", "--cwd", "/tmp"]);

    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty());
    assert!(!out.stderr.is_empty());
}

#[test]
fn open_without_a_title_has_no_warning() {
    let home = Home::with_daemon();
    let (_dir, cwd) = folder();

    let out = home.run(&["open", "--cwd", &cwd, "--", "sleep", "30"]);

    assert!(out.status.success());
    assert!(json_line(&out).get("warning").is_none());
}

#[test]
fn an_old_service_that_drops_the_title_is_reported_as_a_warning() {
    let home = Home::new();
    fake_service(&home, |request| match request {
        Request::Create(spec) => Some(Message::Created(SessionInfo {
            id: "old".into(),
            command: spec.command,
            cwd: spec.cwd,
            created_at: "2026-12-19T00:00:00Z".into(),
            status: SessionStatus::Running,
            live_cwd: None,
            foreground: None,
            git: None,
            agent: None,
            title: None,
        })),
        _ => None,
    });
    let (_dir, cwd) = folder();

    let out = home.run(&[
        "open", "--cwd", &cwd, "--title", "Report", "--", "sleep", "30",
    ]);

    assert!(out.status.success());
    let line = json_line(&out);
    assert_eq!(line["id"], "old");
    assert_eq!(line["warning"], "title_ignored");
}

#[test]
fn a_service_that_hangs_up_after_the_request_is_no_reply() {
    let home = Home::new();
    fake_service(&home, |_| None);
    let (_dir, cwd) = folder();

    let out = home.run(&["open", "--cwd", &cwd, "--", "sleep", "30"]);

    assert_eq!(out.status.code(), Some(1));
    assert_eq!(json_line(&out)["error"]["code"], "no_reply");
}

#[cfg(unix)]
#[test]
fn a_socket_it_may_not_use_starts_no_service() {
    // SAFETY: plain query of this process's user.
    if unsafe { libc::geteuid() } == 0 {
        eprintln!("skipped: root may use any socket");
        return;
    }
    let home = Home::new();
    let socket = home.path.join("sessiond.sock");
    let _listener = UnixListener::bind(&socket).expect("bind");
    std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o000)).expect("chmod");
    let (_dir, cwd) = folder();

    let started = Instant::now();
    let out = home.run(&["open", "--cwd", &cwd, "--", "sleep", "30"]);

    assert_eq!(out.status.code(), Some(1));
    assert_eq!(json_line(&out)["error"]["code"], "unreachable");
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "no wait for a service it did not start"
    );
    assert!(
        !home.path.join("sessiond.log").exists(),
        "no service was started"
    );
}

#[test]
fn two_opens_at_once_with_no_service_both_get_their_lane() {
    let home = Home::new();
    let (_dir, cwd) = folder();

    let outs: Vec<Output> = std::thread::scope(|scope| {
        let runs: Vec<_> = (0..2)
            .map(|_| scope.spawn(|| home.run(&["open", "--cwd", &cwd, "--", "sleep", "30"])))
            .collect();
        runs.into_iter()
            .map(|run| run.join().expect("open"))
            .collect()
    });

    for out in &outs {
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stdout)
        );
    }
    assert_eq!(home.list().len(), 2, "one service holds both lanes");
}

#[cfg(unix)]
/// A caller reads `open`'s output to its end; a service `open` starts must not keep any of the caller's
/// descriptors open, or the caller waits for that end forever.
#[test]
fn a_service_open_starts_keeps_none_of_the_callers_descriptors() {
    let home = Home::new();
    let (_dir, cwd) = folder();
    let mut fds = [0; 2];
    // SAFETY: `fds` has room for both ends; neither end is close-on-exec, so the child inherits the write end.
    assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
    let [read_end, write_end] = fds;

    let out = home.run(&["open", "--cwd", &cwd, "--", "sleep", "30"]);
    // SAFETY: closes this process's own copy of the write end, once.
    unsafe { libc::close(write_end) };

    assert!(out.status.success());
    let mut poll = libc::pollfd {
        fd: read_end,
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: one pollfd, waited on for at most 3 s.
    let ready = unsafe { libc::poll(&mut poll, 1, 3000) };
    let mut byte = 0u8;
    // SAFETY: reads at most one byte into `byte`.
    let read = (ready == 1)
        .then(|| unsafe { libc::read(read_end, std::ptr::addr_of_mut!(byte).cast(), 1) });
    // SAFETY: closes the read end, once.
    unsafe { libc::close(read_end) };
    assert_eq!(
        read,
        Some(0),
        "the pipe ends once open has exited: no service holds it"
    );
}

/// The service would open the lane with another text, and no system says which bytes were meant.
#[cfg(unix)]
#[test]
fn an_argument_that_is_not_unicode_is_a_usage_error() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let home = Home::with_daemon();
    let (_dir, cwd) = folder();
    let out = Command::new(env!("CARGO_BIN_EXE_kyra-sessiond"))
        .args(["open", "--cwd", &cwd, "--", "echo"])
        .arg(OsStr::from_bytes(b"f\xff"))
        .env("KYRA_HOME", &home.path)
        .output()
        .expect("run kyra-sessiond");
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert!(out.stdout.is_empty(), "{out:?}");
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(
        said.contains("kyra-sessiond: an argument is not valid Unicode"),
        "{said}"
    );
    assert!(home.list().is_empty());
}

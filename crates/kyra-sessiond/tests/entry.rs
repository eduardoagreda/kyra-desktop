//! `kyra-sessiond open`: another program of the same user opens a lane, through a contract of its own.

use kyra_protocol::{read_frame, write_frame, Message, Request, SessionInfo, SessionStatus};
use serde_json::Value;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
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
        let tmp = tempfile::Builder::new()
            .prefix("k")
            .tempdir_in("/tmp")
            .expect("tempdir");
        let path = tmp.path().join("h");
        std::fs::create_dir(&path).expect("home");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).expect("chmod");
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
            match UnixStream::connect(self.path.join("sessiond.sock")) {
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
        // A daemon `open` started holds the lock; end it too.
        if let Ok(out) = Command::new("lsof")
            .arg("-t")
            .arg(self.path.join("sessiond.lock"))
            .output()
        {
            for pid in String::from_utf8_lossy(&out.stdout).split_whitespace() {
                let _ = Command::new("kill").arg(pid).status();
            }
        }
    }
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

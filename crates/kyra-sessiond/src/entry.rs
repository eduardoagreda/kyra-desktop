//! `kyra-sessiond entry` and `kyra-sessiond open`: the public way for another program of the same user to open a lane.
//! The contract is the arguments and one JSON line on stdout, each carrying `"entry": ENTRY`; the socket protocol
//! behind it stays private and may change. See `docs/lane-entry.md`.

use crate::paths::kyra_home;
use anyhow::{bail, Context, Result};
use kyra_protocol::{read_frame, write_frame, Message, Request, SpawnSpec};
use serde_json::json;
use std::collections::BTreeMap;
use std::fs::{DirBuilder, OpenOptions};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

/// The version of this contract. A new field keeps it; a changed or removed one bumps it.
pub const ENTRY: u32 = 1;

/// How long `open` waits for a daemon it started to answer.
const START_WAIT: Duration = Duration::from_secs(5);
/// How long `open` waits for the daemon's reply once the request is sent; past it, `no_reply`.
const REPLY_WAIT: Duration = Duration::from_secs(10);
/// What a lane opened here starts as; Kyra resizes it when shown.
const TERM: (&str, &str) = ("TERM", "xterm-256color");
const COLORTERM: (&str, &str) = ("COLORTERM", "truecolor");
const COLS: u16 = 80;
const ROWS: u16 = 24;
/// The highest descriptor the started service is cleared of; past it a caller would have to try hard.
const MAX_INHERITED_FD: libc::c_long = 4096;

const USAGE: &str = "usage: kyra-sessiond entry\n       kyra-sessiond open --cwd <absolute folder> [--title <text>] -- <command> [args...]";

/// What `open` was asked for.
#[derive(Debug, PartialEq)]
struct Open {
    cwd: PathBuf,
    title: Option<String>,
    command: Vec<String>,
}

/// Runs `entry` (`args` empty) or `open` (`args` after the word `open`).
pub fn run(word: &str, args: &[String]) -> ExitCode {
    match word {
        "entry" if args.is_empty() => {
            println!("{}", json!({ "entry": ENTRY }));
            ExitCode::SUCCESS
        }
        "open" => match parse(args) {
            Ok(open) => opened(open),
            Err(error) => usage(&error.to_string()),
        },
        _ => usage("unknown arguments"),
    }
}

fn usage(why: &str) -> ExitCode {
    eprintln!("kyra-sessiond: {why}\n{USAGE}");
    ExitCode::from(2)
}

fn parse(args: &[String]) -> Result<Open> {
    let (mut cwd, mut title) = (None, None);
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--cwd" => cwd = Some(PathBuf::from(rest.next().context("--cwd needs a folder")?)),
            "--title" => title = Some(rest.next().context("--title needs a text")?.clone()),
            "--" => {
                let command: Vec<String> = rest.cloned().collect();
                if command.is_empty() {
                    bail!("a command must follow --");
                }
                let cwd = cwd.context("--cwd is required")?;
                return Ok(Open {
                    cwd,
                    title,
                    command,
                });
            }
            other => bail!("unknown argument {other}"),
        }
    }
    bail!("a command must follow --")
}

/// Why `open` got no answer: before the request left (`unreachable`), or after (`no_reply`, the lane may exist).
enum Failure {
    Unreachable(anyhow::Error),
    NoReply(anyhow::Error),
}

fn opened(open: Open) -> ExitCode {
    let title = open.title.clone();
    match create(open) {
        Ok(Message::Created(info)) => {
            let mut line = json!({ "entry": ENTRY, "id": info.id });
            // A session service older than titles answers without one.
            if title.is_some() && info.title != title {
                line["warning"] = json!("title_ignored");
            }
            println!("{line}");
            ExitCode::SUCCESS
        }
        Ok(Message::Error { code, message }) => refused(&code, &message),
        Ok(other) => refused(
            "unexpected",
            &format!("the session service answered {other:?}"),
        ),
        Err(Failure::Unreachable(error)) => refused("unreachable", &format!("{error:#}")),
        Err(Failure::NoReply(error)) => refused("no_reply", &format!("{error:#}")),
    }
}

fn refused(code: &str, message: &str) -> ExitCode {
    println!(
        "{}",
        json!({ "entry": ENTRY, "error": { "code": code, "message": message } })
    );
    ExitCode::from(1)
}

fn create(open: Open) -> Result<Message, Failure> {
    let mut stream = connect().map_err(Failure::Unreachable)?;
    let env = BTreeMap::from([TERM, COLORTERM].map(|(k, v)| (k.to_string(), v.to_string())));
    let spec = SpawnSpec {
        command: open.command,
        cwd: open.cwd,
        env,
        cols: COLS,
        rows: ROWS,
        title: open.title,
    };
    // Once a byte may have left, the daemon may have opened the lane: no longer `unreachable`.
    write_frame(&mut stream, &Request::Create(spec))
        .context("cannot send the request")
        .map_err(Failure::NoReply)?;
    read_frame(&mut stream)
        .context("the session service did not answer")
        .map_err(Failure::NoReply)
}

/// The daemon's socket, starting a daemon only when none listens there (no socket, or refused).
/// Any other error, such as a socket this user may not use, is reported as is.
fn connect() -> Result<UnixStream> {
    let home = kyra_home();
    if !home.is_absolute() {
        bail!("Kyra home must be an absolute path, got {}", home.display());
    }
    let socket = home.join("sessiond.sock");
    let stream = match UnixStream::connect(&socket) {
        Ok(stream) => stream,
        Err(error)
            if matches!(
                error.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
            ) =>
        {
            start_daemon(&home)?;
            wait_for(&socket)?
        }
        Err(error) => {
            return Err(error).with_context(|| format!("cannot connect to {}", socket.display()))
        }
    };
    stream.set_read_timeout(Some(REPLY_WAIT))?;
    stream.set_write_timeout(Some(REPLY_WAIT))?;
    Ok(stream)
}

fn wait_for(socket: &Path) -> Result<UnixStream> {
    let start = Instant::now();
    loop {
        match UnixStream::connect(socket) {
            Ok(stream) => return Ok(stream),
            Err(error) if start.elapsed() >= START_WAIT => {
                return Err(error).context("the session service did not start")
            }
            Err(_) => sleep(Duration::from_millis(20)),
        }
    }
}

/// Starts `<this binary> serve` in its own session, as the app does, so it outlives this command.
fn start_daemon(home: &Path) -> Result<()> {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(home)
        .with_context(|| format!("cannot create {}", home.display()))?;
    let log = OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(home.join("sessiond.log"))?;
    let log_err = log.try_clone()?;
    let mut command = Command::new(std::env::current_exe().context("cannot find kyra-sessiond")?);
    command
        .arg("serve")
        .env("KYRA_HOME", home)
        .stdin(Stdio::null())
        .stdout(log)
        .stderr(log_err);
    // Whatever this command inherited (a caller's pipe, say) must not live on in the service: the caller
    // would wait for that pipe's end for as long as the service runs.
    // SAFETY: `sysconf` before the fork; only the async-signal-safe `setsid` and `fcntl` run between fork and exec.
    let open_max = match unsafe { libc::sysconf(libc::_SC_OPEN_MAX) } {
        n if n > 0 => n.min(MAX_INHERITED_FD) as libc::c_int,
        _ => MAX_INHERITED_FD as libc::c_int,
    };
    unsafe {
        command.pre_exec(move || {
            if libc::setsid() == -1 {
                return Err(std::io::Error::last_os_error());
            }
            for fd in 3..open_max {
                libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
            }
            Ok(())
        });
    }
    command
        .spawn()
        .context("cannot start the session service")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn everything_after_the_dashes_is_the_command() {
        let open = parse(&args(&[
            "--title", "T", "--cwd", "/x", "--", "sh", "--cwd", "--",
        ]))
        .unwrap();
        assert_eq!(
            open,
            Open {
                cwd: "/x".into(),
                title: Some("T".into()),
                command: args(&["sh", "--cwd", "--"])
            }
        );
    }

    #[test]
    fn a_missing_folder_or_command_is_refused() {
        assert!(parse(&args(&["--", "sh"])).is_err());
        assert!(parse(&args(&["--cwd", "/x", "--"])).is_err());
        assert!(parse(&args(&["--cwd", "/x", "sh"])).is_err());
    }
}

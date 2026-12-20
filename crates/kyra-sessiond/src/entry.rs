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
const REPLY_WAIT: Duration = Duration::from_secs(10);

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

fn opened(open: Open) -> ExitCode {
    match create(open) {
        Ok(Message::Created(info)) => {
            println!("{}", json!({ "entry": ENTRY, "id": info.id }));
            ExitCode::SUCCESS
        }
        Ok(Message::Error { code, message }) => refused(&code, &message),
        Ok(other) => refused(
            "unexpected",
            &format!("the session service answered {other:?}"),
        ),
        Err(error) => refused("unreachable", &format!("{error:#}")),
    }
}

fn refused(code: &str, message: &str) -> ExitCode {
    println!(
        "{}",
        json!({ "entry": ENTRY, "error": { "code": code, "message": message } })
    );
    ExitCode::from(1)
}

fn create(open: Open) -> Result<Message> {
    let home = kyra_home();
    if !home.is_absolute() {
        bail!("Kyra home must be an absolute path, got {}", home.display());
    }
    let socket = home.join("sessiond.sock");
    let mut stream = match UnixStream::connect(&socket) {
        Ok(stream) => stream,
        Err(_) => {
            start_daemon(&home)?;
            wait_for(&socket)?
        }
    };
    stream.set_read_timeout(Some(REPLY_WAIT))?;
    stream.set_write_timeout(Some(REPLY_WAIT))?;
    let env = BTreeMap::from([
        ("TERM".to_string(), "xterm-256color".to_string()),
        ("COLORTERM".to_string(), "truecolor".to_string()),
    ]);
    let spec = SpawnSpec {
        command: open.command,
        cwd: open.cwd,
        env,
        cols: 80,
        rows: 24,
        title: open.title,
    };
    write_frame(&mut stream, &Request::Create(spec)).context("cannot send the request")?;
    read_frame(&mut stream).context("cannot read the reply")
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
    // SAFETY: only the async-signal-safe `setsid` runs between fork and exec.
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(std::io::Error::last_os_error());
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

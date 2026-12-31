//! App exit and restore decisions: quitting never kills a session, reopening lists every lane.

use crate::daemon::{Attachments, DaemonClient};
use crate::shell::{self, ShellCommand};
use anyhow::{anyhow, bail, Result};
use kyra_protocol::{is_shell, Message, Request, SessionInfo, SessionStatus, SpawnSpec};
use serde::Serialize;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::thread;
use std::time::Duration;

/// Closes every attach stream and sends nothing else: the sessions keep running in the daemon.
pub fn on_app_exit(attachments: &Attachments) {
    attachments.clear();
}

/// Every session the daemon knows, exited ones included, in the daemon's oldest-first order. The UI
/// re-attaches the running ones, which replays their output.
pub fn restore(client: &DaemonClient) -> Result<Vec<SessionInfo>> {
    Ok(match client.request(Request::List)? {
        Message::Sessions(list) => list,
        Message::Error { code, message } => bail!("daemon error {code}: {message}"),
        other => return Err(anyhow!("unexpected daemon reply: {other:?}")),
    })
}

/// A lane that a restart of the session service closed, and the terminal that takes its place.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Reopened {
    pub was: String,
    pub now: SessionInfo,
}

const LIST_TRIES: u32 = 3;
const LIST_AGAIN: Duration = Duration::from_millis(500);

/// What `list` answers, asked again after `wait` when it fails: what is not listed is not opened again.
fn listed<T>(mut list: impl FnMut() -> Result<T>, wait: Duration) -> Result<T> {
    for _ in 1..LIST_TRIES {
        match list() {
            Ok(all) => return Ok(all),
            Err(error) => eprintln!("kyra: the terminals could not be listed: {error:#}"),
        }
        thread::sleep(wait);
    }
    list()
}

/// Restarts the session service and opens again, in the folder each one was in, the terminals that were running.
/// What ran in them ended and is not run again. One that cannot be opened is left out: it stays as a lost lane.
pub fn restart_and_reopen(client: &DaemonClient) -> Result<Vec<Reopened>> {
    let before = listed(|| restore(client), LIST_AGAIN).unwrap_or_else(|error| {
        // The window finds them missing after the restart, and says that they were lost.
        eprintln!("kyra: the terminals could not be listed before the restart: {error:#}");
        vec![]
    });
    client.restart()?;
    let running = before
        .into_iter()
        .filter(|info| info.status == SessionStatus::Running);
    Ok(running
        .filter_map(|info| match reopen(client, &info) {
            Ok(now) => Some(Reopened { was: info.id, now }),
            Err(error) => {
                eprintln!("kyra: a terminal was not opened again: {error:#}");
                None
            }
        })
        .collect())
}

/// The lane's own shell, or the person's for a lane opened to run a command: that one is never run twice. A shell of
/// Windows says the folder only with what is chosen now, so there the person's takes the place of every lane's.
fn shell_of(command: &[String]) -> Vec<String> {
    let only_a_shell =
        |args: &[String]| args.iter().all(|a| ["-l", "-i", "--login"].contains(&&**a));
    match command {
        [program, args @ ..] if !cfg!(windows) && is_shell(program) && only_a_shell(args) => {
            command.to_vec()
        }
        _ => {
            let own = own_shell().and_then(|shell| shell.into_string().ok());
            login(own.unwrap_or_else(|| "/bin/sh".into()))
        }
    }
}

/// The person's shell, where the system says one. On Windows it is the one chosen in Settings.
pub fn own_shell() -> Option<OsString> {
    if cfg!(windows) {
        return Some(shell::program(shell::chosen()).into());
    }
    std::env::var_os("SHELL").filter(|shell| !shell.is_empty())
}

/// `shell` as a lane starts it: a login one, which the shells of Windows are not asked to be. `powershell.exe -l`
/// would run `-l` as a command and end.
fn login(shell: String) -> Vec<String> {
    if cfg!(windows) {
        vec![shell]
    } else {
        vec![shell, "-l".into()]
    }
}

/// A shell of Windows says the folder only when Kyra starts it: a lane that asks for a shell by its name alone, as
/// the window does, gets the chosen one. Elsewhere `spec` stays as it is.
pub fn in_chosen_shell(spec: &mut SpawnSpec) {
    start_in(spec, chosen_command);
}

fn chosen_command() -> ShellCommand {
    shell::command(shell::chosen())
}

/// As [`in_chosen_shell`], with what starts the chosen shell asked of `chosen`, and only when it is needed.
fn start_in(spec: &mut SpawnSpec, chosen: impl FnOnce() -> ShellCommand) {
    if cfg!(windows) && matches!(&spec.command[..], [program] if is_shell(program)) {
        chosen().start(spec);
    }
}

fn reopen(client: &DaemonClient, info: &SessionInfo) -> Result<SessionInfo> {
    match client.request(Request::Create(again(info, chosen_command)))? {
        Message::Created(info) => Ok(info),
        Message::Error { code, message } => bail!("daemon error {code}: {message}"),
        other => Err(anyhow!("unexpected daemon reply: {other:?}")),
    }
}

/// The lane that takes the place of `info`'s. On Windows the old command says nothing of the choice of today.
fn again(info: &SessionInfo, chosen: impl FnOnce() -> ShellCommand) -> SpawnSpec {
    let mut spec = SpawnSpec {
        command: shell_of(&info.command),
        cwd: info.live_cwd.clone().unwrap_or_else(|| info.cwd.clone()),
        // What a new terminal gets: the service does not tell what the lane was started with.
        env: BTreeMap::from([
            ("TERM".into(), "xterm-256color".into()),
            ("COLORTERM".into(), "truecolor".into()),
        ]),
        cols: 80,
        rows: 24,
        title: info.title.clone(),
    };
    start_in(&mut spec, chosen);
    spec
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn a_lane_opens_again_in_the_shell_chosen_now_whatever_it_ran() {
        for ran in [
            vec!["node.exe", "agent.js"],
            vec!["powershell.exe", "-NoLogo"],
            vec!["bash.exe", "--login", "-i"],
        ] {
            let info = SessionInfo {
                id: "a".into(),
                command: ran.into_iter().map(String::from).collect(),
                cwd: std::env::temp_dir(),
                created_at: "2026-12-30T00:00:00Z".into(),
                status: SessionStatus::Running,
                live_cwd: None,
                foreground: None,
                git: None,
                agent: None,
                title: None,
            };
            // Told apart from the real one, which would write Kyra's file in the home of who runs the test.
            let chosen = ShellCommand {
                program: "chosen.exe".into(),
                args: vec!["--its".into()],
                env: BTreeMap::from([("ITS".into(), "1".into())]),
            };
            let spec = again(&info, || chosen.clone());
            assert_eq!(spec.command, ["chosen.exe", "--its"]);
            assert_eq!(spec.env["ITS"], "1");
            assert_eq!(spec.env["TERM"], "xterm-256color");
        }
    }

    /// `command` after the choice of shell had its say.
    fn chosen_for(command: &[&str]) -> Vec<String> {
        let mut spec = SpawnSpec {
            command: command.iter().map(|part| part.to_string()).collect(),
            cwd: std::env::temp_dir(),
            env: BTreeMap::new(),
            cols: 80,
            rows: 24,
            title: None,
        };
        in_chosen_shell(&mut spec);
        assert!(spec.env.is_empty(), "{command:?}: {:?}", spec.env);
        spec.command
    }

    #[test]
    fn a_command_of_the_lanes_own_is_left_alone() {
        for command in [&["node"][..], &["node", "x.js"]] {
            assert_eq!(chosen_for(command), command);
        }
    }

    #[cfg(not(windows))]
    #[test]
    fn off_windows_a_shell_alone_is_left_alone_too() {
        for command in [&["bash"][..], &["zsh"], &["powershell.exe"], &["bash.exe"]] {
            assert_eq!(chosen_for(command), command);
        }
    }

    #[test]
    fn a_listing_that_fails_is_asked_again_and_the_last_failure_is_answered() {
        let mut asked = 0;
        let mut after = |good: u32| {
            asked = 0;
            let found = listed(
                || {
                    asked += 1;
                    if asked >= good {
                        Ok(asked)
                    } else {
                        Err(anyhow!("no answer {asked}"))
                    }
                },
                Duration::ZERO,
            );
            found.map_err(|error| error.to_string())
        };
        assert_eq!(after(1), Ok(1));
        assert_eq!(after(3), Ok(3));
        assert_eq!(after(9), Err("no answer 3".into()));
    }
}

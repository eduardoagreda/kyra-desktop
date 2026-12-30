//! App exit and restore decisions: quitting never kills a session, reopening lists every lane.

use crate::daemon::{Attachments, DaemonClient};
use anyhow::{anyhow, bail, Result};
use kyra_protocol::{is_shell, Message, Request, SessionInfo, SessionStatus, SpawnSpec};
use serde::Serialize;
use std::collections::BTreeMap;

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

/// Restarts the session service and opens again, in the folder each one was in, the terminals that were running.
/// What ran in them ended and is not run again. One that cannot be opened is left out: it stays as a lost lane.
pub fn restart_and_reopen(client: &DaemonClient) -> Result<Vec<Reopened>> {
    let before = restore(client).unwrap_or_else(|error| {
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

/// The lane's own shell, or the person's for a lane opened to run a command: that one is never run twice.
fn shell_of(command: &[String]) -> Vec<String> {
    let only_a_shell =
        |args: &[String]| args.iter().all(|a| ["-l", "-i", "--login"].contains(&&**a));
    match command {
        [program, args @ ..] if is_shell(program) && only_a_shell(args) => command.to_vec(),
        _ => {
            let own = std::env::var("SHELL")
                .ok()
                .filter(|shell| !shell.is_empty());
            vec![own.unwrap_or_else(|| "/bin/sh".into()), "-l".into()]
        }
    }
}

fn reopen(client: &DaemonClient, info: &SessionInfo) -> Result<SessionInfo> {
    let spec = SpawnSpec {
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
    match client.request(Request::Create(spec))? {
        Message::Created(info) => Ok(info),
        Message::Error { code, message } => bail!("daemon error {code}: {message}"),
        other => Err(anyhow!("unexpected daemon reply: {other:?}")),
    }
}

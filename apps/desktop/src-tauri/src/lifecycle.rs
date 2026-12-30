//! App exit and restore decisions: quitting never kills a session, reopening lists every lane.

use crate::daemon::{Attachments, DaemonClient};
use anyhow::{anyhow, bail, Result};
use kyra_protocol::{Message, Request, SessionInfo, SessionStatus, SpawnSpec};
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
/// What ran in them ended. One that cannot be opened is left out: it stays as a lost lane.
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

fn reopen(client: &DaemonClient, info: &SessionInfo) -> Result<SessionInfo> {
    let spec = SpawnSpec {
        command: info.command.clone(),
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

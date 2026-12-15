//! App exit and restore decisions: quitting never kills a session, reopening lists every lane.

use crate::daemon::{Attachments, DaemonClient};
use anyhow::{anyhow, bail, Result};
use kyra_protocol::{Message, Request, SessionInfo};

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

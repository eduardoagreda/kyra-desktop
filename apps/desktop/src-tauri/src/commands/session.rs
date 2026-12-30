//! Session commands: one request to the daemon each (input on its session's channel); errors cross to the UI
//! as text, or as `{ code, message }` when the message is meant for the user as is.

use super::folder::resolve_folder;
use crate::daemon::{kyra_home, AttachEvent, Attachments, DaemonClient, DaemonUnreachable};
use crate::{lifecycle, lost};
use anyhow::{anyhow, Context, Result};
use kyra_protocol::{Message, Request, SessionInfo, SpawnSpec};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tauri::ipc::Channel;
use tauri::{AppHandle, Manager, State};

/// Shared by every command: the daemon client and the live attach streams, one per session.
pub struct AppState {
    pub client: Arc<DaemonClient>,
    pub attachments: Arc<Attachments>,
}

/// An error crossing the IPC boundary: a refusal's code and human message, or else the full cause chain.
#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum CommandError {
    Refused { code: String, message: String },
    Failed(String),
}

impl From<anyhow::Error> for CommandError {
    fn from(error: anyhow::Error) -> Self {
        if let Some(unreachable) = error.downcast_ref::<DaemonUnreachable>() {
            return CommandError::Refused {
                code: "daemon_unreachable".into(),
                message: unreachable.to_string(),
            };
        }
        match error.downcast::<DaemonRefusal>() {
            Ok(DaemonRefusal { code, message }) => CommandError::Refused { code, message },
            Err(error) => CommandError::Failed(format!("{error:#}")),
        }
    }
}

/// The daemon's `Error` reply, kept typed so its message reaches the user without internals around it.
#[derive(Debug)]
struct DaemonRefusal {
    code: String,
    message: String,
}

impl std::fmt::Display for DaemonRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "daemon error {}: {}", self.code, self.message)
    }
}

impl std::error::Error for DaemonRefusal {}

/// Runs blocking work off the async runtime.
pub(super) async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T, CommandError> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|error| CommandError::from(anyhow!("a background task panicked: {error}")))?
        .map_err(CommandError::from)
}

/// Turns the daemon's `Error` reply into a Rust error.
pub(super) fn reply(message: Message) -> Result<Message> {
    match message {
        Message::Error { code, message } => Err(DaemonRefusal { code, message }.into()),
        other => Ok(other),
    }
}

/// Creates a session in the resolved folder (see `resolve_folder`), so the lane shows an absolute path.
pub fn create_session(
    client: &DaemonClient,
    mut spec: SpawnSpec,
    home: Option<&Path>,
) -> Result<SessionInfo> {
    spec.cwd = resolve_folder(&spec.cwd, home);
    match reply(client.request(Request::Create(spec))?)? {
        Message::Created(info) => Ok(info),
        other => Err(anyhow!("unexpected daemon reply: {other:?}")),
    }
}

#[tauri::command]
pub async fn session_create(
    state: State<'_, AppState>,
    spec: SpawnSpec,
) -> Result<SessionInfo, CommandError> {
    let client = Arc::clone(&state.client);
    let home = std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(PathBuf::from);
    blocking(move || create_session(&client, spec, home.as_deref())).await
}

#[tauri::command]
pub async fn session_list(state: State<'_, AppState>) -> Result<Vec<SessionInfo>, CommandError> {
    let client = Arc::clone(&state.client);
    blocking(move || match reply(client.request(Request::List)?)? {
        Message::Sessions(list) => Ok(list),
        other => Err(anyhow!("unexpected daemon reply: {other:?}")),
    })
    .await
}

/// Every session, exited ones included, for the UI to rebuild its lanes on startup.
#[tauri::command]
pub async fn session_restore(state: State<'_, AppState>) -> Result<Vec<SessionInfo>, CommandError> {
    let client = Arc::clone(&state.client);
    blocking(move || lifecycle::restore(&client)).await
}

/// Terminals that were running when the session service last stopped and that it no longer has; only read.
#[tauri::command]
pub async fn lost_sessions(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Vec<SessionInfo>, CommandError> {
    let client = Arc::clone(&state.client);
    let config = app
        .path()
        .app_config_dir()
        .context("no app config folder")?;
    let home = kyra_home()?;
    blocking(move || {
        let live: Vec<_> = lifecycle::restore(&client)?
            .into_iter()
            .map(|info| info.id)
            .collect();
        lost::collect(&home, &config, &live)
    })
    .await
}

/// Removes a lost terminal for good.
#[tauri::command]
pub async fn lost_dismiss(app: AppHandle, id: String) -> Result<(), CommandError> {
    let config = app
        .path()
        .app_config_dir()
        .context("no app config folder")?;
    blocking(move || lost::dismiss(&config, &id)).await
}

/// Streams `AttachEvent`s into `channel`; a second attach replaces the first, and a dead channel
/// closes the stream.
#[tauri::command]
pub async fn session_attach(
    state: State<'_, AppState>,
    id: String,
    channel: Channel<AttachEvent>,
) -> Result<(), CommandError> {
    let (client, attachments) = (Arc::clone(&state.client), Arc::clone(&state.attachments));
    blocking(move || {
        attachments.attach(&client, id, move |event| match channel.send(event) {
            Ok(()) => true,
            Err(error) => {
                eprintln!("kyra: attach channel is gone, closing the stream: {error}");
                false
            }
        })
    })
    .await
}

/// Closes the stream for `id`; the session itself keeps running.
#[tauri::command]
pub async fn session_detach(state: State<'_, AppState>, id: String) -> Result<(), CommandError> {
    state.attachments.detach(&id);
    Ok(())
}

#[tauri::command]
pub async fn session_input(
    state: State<'_, AppState>,
    id: String,
    data: Vec<u8>,
) -> Result<(), CommandError> {
    let (client, attachments) = (Arc::clone(&state.client), Arc::clone(&state.attachments));
    blocking(move || attachments.input(&client, &id, data)).await
}

/// Writes to a session whose terminal may not be on screen.
#[tauri::command]
pub async fn session_write(
    state: State<'_, AppState>,
    id: String,
    data: Vec<u8>,
) -> Result<(), CommandError> {
    let (client, attachments) = (Arc::clone(&state.client), Arc::clone(&state.attachments));
    blocking(move || attachments.write(&client, &id, data)).await
}

#[tauri::command]
pub async fn session_resize(
    state: State<'_, AppState>,
    id: String,
    cols: u16,
    rows: u16,
) -> Result<(), CommandError> {
    let client = Arc::clone(&state.client);
    blocking(move || client.request_ok(Request::Resize { id, cols, rows })).await
}

#[tauri::command]
pub async fn session_kill(state: State<'_, AppState>, id: String) -> Result<(), CommandError> {
    let (client, attachments) = (Arc::clone(&state.client), Arc::clone(&state.attachments));
    blocking(move || attachments.kill(&client, id)).await
}

/// The user saw the status numbered `change` of what runs in session `id`.
#[tauri::command]
pub async fn session_seen(
    state: State<'_, AppState>,
    id: String,
    change: u64,
) -> Result<(), CommandError> {
    let client = Arc::clone(&state.client);
    blocking(move || client.request_ok(Request::Seen { id, change })).await
}

/// Drops an exited session from the daemon and closes its stream; a running session is refused.
#[tauri::command]
pub async fn session_forget(state: State<'_, AppState>, id: String) -> Result<(), CommandError> {
    let (client, attachments) = (Arc::clone(&state.client), Arc::clone(&state.attachments));
    blocking(move || attachments.forget(&client, id)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn json(error: CommandError) -> serde_json::Value {
        serde_json::to_value(error).expect("serializable")
    }

    #[test]
    fn a_daemon_refusal_crosses_as_its_code_and_human_message_only() {
        let refusal = reply(Message::Error {
            code: "bad_cwd".into(),
            message: "Folder not found: /x".into(),
        })
        .expect_err("an Error reply is an error");
        assert_eq!(
            json(CommandError::from(refusal)),
            serde_json::json!({ "code": "bad_cwd", "message": "Folder not found: /x" })
        );
    }

    #[test]
    fn an_unreachable_daemon_crosses_as_a_refusal_with_only_its_human_message() {
        let error = anyhow::Error::from(DaemonUnreachable).context("listing sessions");
        assert_eq!(
            json(CommandError::from(error)),
            serde_json::json!({
                "code": "daemon_unreachable",
                "message": "Kyra's session service stopped and could not be started again."
            })
        );
    }

    #[test]
    fn any_other_error_still_crosses_as_its_full_cause_chain() {
        let error = anyhow!("socket closed").context("reading the reply");
        assert_eq!(
            json(CommandError::from(error)),
            serde_json::json!("reading the reply: socket closed")
        );
    }
}

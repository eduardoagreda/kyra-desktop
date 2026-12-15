//! Session commands: one request to the daemon each (input on its session's channel), errors returned to the UI as text.

use super::folder::expand_home;
use crate::daemon::{AttachEvent, Attachments, DaemonClient};
use crate::lifecycle;
use anyhow::{anyhow, Result};
use kyra_protocol::{Message, Request, SessionInfo, SpawnSpec};
use serde::Serialize;
use std::sync::Arc;
use tauri::ipc::Channel;
use tauri::State;

/// Shared by every command: the daemon client and the live attach streams, one per session.
pub struct AppState {
    pub client: Arc<DaemonClient>,
    pub attachments: Arc<Attachments>,
}

/// An error crossing the IPC boundary: the full cause chain as one string.
#[derive(Debug, Serialize)]
pub struct CommandError(String);

impl From<anyhow::Error> for CommandError {
    fn from(error: anyhow::Error) -> Self {
        CommandError(format!("{error:#}"))
    }
}

/// Runs a blocking daemon call off the async runtime.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T, CommandError> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|error| CommandError::from(anyhow!("daemon call panicked: {error}")))?
        .map_err(CommandError::from)
}

/// Turns the daemon's `Error` reply into a Rust error.
fn reply(message: Message) -> Result<Message> {
    match message {
        Message::Error { code, message } => Err(anyhow!("daemon error {code}: {message}")),
        other => Ok(other),
    }
}

/// `~` in the folder means home; with `HOME` unset it passes as typed and the daemon refuses it.
#[tauri::command]
pub async fn session_create(
    state: State<'_, AppState>,
    mut spec: SpawnSpec,
) -> Result<SessionInfo, CommandError> {
    if let Some(home) = std::env::var_os("HOME").filter(|h| !h.is_empty()) {
        spec.cwd = expand_home(&spec.cwd, std::path::Path::new(&home));
    }
    let client = Arc::clone(&state.client);
    blocking(
        move || match reply(client.request(Request::Create(spec))?)? {
            Message::Created(info) => Ok(info),
            other => Err(anyhow!("unexpected daemon reply: {other:?}")),
        },
    )
    .await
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

/// Drops an exited session from the daemon and closes its stream; a running session is refused.
#[tauri::command]
pub async fn session_forget(state: State<'_, AppState>, id: String) -> Result<(), CommandError> {
    let (client, attachments) = (Arc::clone(&state.client), Arc::clone(&state.attachments));
    blocking(move || attachments.forget(&client, id)).await
}

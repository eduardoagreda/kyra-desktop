//! Session commands: one request to the daemon each, errors returned to the UI as text.

use crate::daemon::{AttachEvent, AttachHandle, DaemonClient};
use anyhow::{anyhow, Result};
use kyra_protocol::{Bytes, Message, Request, SessionInfo, SpawnSpec};
use serde::Serialize;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use tauri::ipc::Channel;
use tauri::State;

/// Shared by every command: the daemon client and the live attach streams, one per session.
pub struct AppState {
    pub client: Arc<DaemonClient>,
    pub attachments: Mutex<HashMap<String, AttachHandle>>,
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

fn expect_ok(client: &DaemonClient, request: Request) -> Result<()> {
    match reply(client.request(request)?)? {
        Message::Ok => Ok(()),
        other => Err(anyhow!("unexpected daemon reply: {other:?}")),
    }
}

#[tauri::command]
pub async fn session_create(
    state: State<'_, AppState>,
    spec: SpawnSpec,
) -> Result<SessionInfo, CommandError> {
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

/// Streams `AttachEvent`s into `channel`; a second attach to the same session replaces the first.
#[tauri::command]
pub async fn session_attach(
    state: State<'_, AppState>,
    id: String,
    channel: Channel<AttachEvent>,
) -> Result<(), CommandError> {
    let client = Arc::clone(&state.client);
    let key = id.clone();
    let handle = blocking(move || {
        client.attach(id, move |event| {
            if let Err(error) = channel.send(event) {
                eprintln!("kyra: cannot deliver an attach event: {error}");
            }
        })
    })
    .await?;
    state
        .attachments
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(key, handle);
    Ok(())
}

#[tauri::command]
pub async fn session_input(
    state: State<'_, AppState>,
    id: String,
    data: Vec<u8>,
) -> Result<(), CommandError> {
    let client = Arc::clone(&state.client);
    blocking(move || {
        expect_ok(
            &client,
            Request::Input {
                id,
                data: Bytes(data),
            },
        )
    })
    .await
}

#[tauri::command]
pub async fn session_resize(
    state: State<'_, AppState>,
    id: String,
    cols: u16,
    rows: u16,
) -> Result<(), CommandError> {
    let client = Arc::clone(&state.client);
    blocking(move || expect_ok(&client, Request::Resize { id, cols, rows })).await
}

#[tauri::command]
pub async fn session_kill(state: State<'_, AppState>, id: String) -> Result<(), CommandError> {
    let client = Arc::clone(&state.client);
    blocking(move || expect_ok(&client, Request::Kill { id })).await
}

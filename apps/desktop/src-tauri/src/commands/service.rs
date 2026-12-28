//! Session service commands: which version runs, and restarting it.

use super::session::{blocking, AppState, CommandError};
use kyra_protocol::SERVICE_VERSION;
use serde::Serialize;
use std::sync::Arc;
use tauri::State;

#[derive(Debug, Serialize)]
pub struct ServiceVersion {
    /// What the running service says; 0 for one built before it could.
    running: u32,
    /// What this build of the app carries.
    expected: u32,
}

#[tauri::command]
pub async fn service_version(state: State<'_, AppState>) -> Result<ServiceVersion, CommandError> {
    let client = Arc::clone(&state.client);
    blocking(move || {
        Ok(ServiceVersion {
            running: client.service_version()?,
            expected: SERVICE_VERSION,
        })
    })
    .await
}

/// Ends the running service, with every terminal it holds, and starts this build's.
#[tauri::command]
pub async fn service_restart(state: State<'_, AppState>) -> Result<(), CommandError> {
    let client = Arc::clone(&state.client);
    blocking(move || client.restart()).await
}

//! Agent commands: which lanes run an agent, and stopping one without its shell.

use super::session::{blocking, reply, AppState, CommandError};
use crate::daemon::DaemonClient;
use anyhow::{anyhow, Result};
use kyra_protocol::{AgentInfo, Message, Request};
use std::sync::Arc;
use tauri::State;

/// Every running session with an agent in front, with what the agent and its processes weigh.
pub fn agent_summary_from(client: &DaemonClient) -> Result<Vec<AgentInfo>> {
    match reply(client.request(Request::AgentSummary)?)? {
        Message::Agents(list) => Ok(list),
        other => Err(anyhow!("unexpected daemon reply: {other:?}")),
    }
}

/// Stops the agent in front of `id`; a daemon refusal (e.g. `no_agent`) stays typed for the UI.
pub fn stop_agent(client: &DaemonClient, id: String) -> Result<()> {
    match reply(client.request(Request::StopAgent { id })?)? {
        Message::Ok => Ok(()),
        other => Err(anyhow!("unexpected daemon reply: {other:?}")),
    }
}

#[tauri::command]
pub async fn agent_summary(state: State<'_, AppState>) -> Result<Vec<AgentInfo>, CommandError> {
    let client = Arc::clone(&state.client);
    blocking(move || agent_summary_from(&client)).await
}

/// Stops the agent in front of `id` and its processes; the lane's shell keeps running.
#[tauri::command]
pub async fn agent_stop(state: State<'_, AppState>, id: String) -> Result<(), CommandError> {
    let client = Arc::clone(&state.client);
    blocking(move || stop_agent(&client, id)).await
}

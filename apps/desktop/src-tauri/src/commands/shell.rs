//! What the window asks of the shells of this computer.

use super::session::{blocking, CommandError};
use crate::shell;
use serde::Serialize;

#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Found {
    git_bash: bool,
}

#[tauri::command]
pub async fn shell_found() -> Result<Found, CommandError> {
    // It reads the registry and the folders of `PATH`.
    blocking(|| {
        Ok(Found {
            git_bash: shell::git_bash().is_some(),
        })
    })
    .await
}

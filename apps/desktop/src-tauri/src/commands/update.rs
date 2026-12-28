//! Asking for Kyra's latest release.

use super::preferences;
use super::session::AppState;
use crate::update::{self, Offer, MANIFEST_URL};
use std::sync::Arc;
use tauri::{AppHandle, Manager, Runtime, State};

/// The newer version there is, if any. `force` is the person asking: it asks with the check off too, and
/// says why it failed.
#[tauri::command]
pub async fn update_check<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, AppState>,
    force: bool,
) -> Result<Option<Offer>, String> {
    let dir = app
        .path()
        .app_config_dir()
        .map_err(|error| format!("no app config folder: {error}"))?;
    let current = app.package_info().version.to_string();
    let client = Arc::clone(&state.client);
    tauri::async_runtime::spawn_blocking(move || {
        let enabled = preferences::load(&dir).check_updates;
        // A service that cannot be reached counts as older than any.
        let running_service = || client.service_version().unwrap_or(0);
        update::check(MANIFEST_URL, enabled, force, &current, running_service)
    })
    .await
    .map_err(|error| format!("a background task panicked: {error}"))?
}

//! Leaving the app once the frontend confirmed: the sessions keep running in the daemon.

use tauri::{AppHandle, Runtime};

/// Exits the app; `RunEvent::Exit` then closes the attach streams and nothing else.
#[tauri::command]
pub fn app_quit<R: Runtime>(app: AppHandle<R>) {
    app.exit(0);
}

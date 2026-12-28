//! Asking for Kyra's latest release, and what installing it would mean.

use super::preferences;
use super::session::AppState;
use crate::daemon::DaemonClient;
use crate::update::{self, Offer, MANIFEST_URL};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tauri::{AppHandle, Manager, Runtime, State};

/// The newer version there is, if any. `force` is the person asking: it asks with the check off too. A
/// failure says why; the interface keeps one of its own checks from the person and tries again.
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
        update::check(MANIFEST_URL, enabled, force, &current, || {
            running_service(&client)
        })
    })
    .await
    .map_err(|error| format!("a background task panicked: {error}"))?
}

/// What signing the next version means to macOS: `named`, `own` or `new`. See [`update::next_identity`].
#[tauri::command]
pub async fn update_identity() -> Result<&'static str, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let program = std::env::current_exe()
            .map_err(|error| format!("cannot locate the app executable: {error}"))?;
        let own = update::signing_dir().map_err(|error| error.to_string())?;
        update::next_identity(&app_bundle(&program), &own).map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| format!("a background task panicked: {error}"))?
}

/// The `.app` that `program` runs from; a program in none, as in development, stands for itself.
fn app_bundle(program: &Path) -> PathBuf {
    program
        .ancestors()
        .find(|path| path.extension().is_some_and(|extension| extension == "app"))
        .unwrap_or(program)
        .to_owned()
}

/// The version of the session service that runs. Asking starts a service when none answers; one that still
/// cannot be reached counts as older than any.
fn running_service(client: &DaemonClient) -> u32 {
    client.service_version().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kyra_protocol::{read_frame, write_frame, Message, Request};
    use std::os::unix::net::UnixListener;

    #[test]
    fn the_installed_app_is_the_bundle_the_program_runs_from() {
        let program = Path::new("/Apps/Kyra.app/Contents/MacOS/kyra-desktop");
        assert_eq!(app_bundle(program), Path::new("/Apps/Kyra.app"));
        // A development build is in no bundle.
        let loose = Path::new("/work/target/debug/kyra-desktop");
        assert_eq!(app_bundle(loose), loose);
    }

    #[test]
    fn a_service_that_cannot_be_reached_counts_as_older_than_any() {
        let home = tempfile::tempdir().expect("home");
        let socket = home.path().join("sessiond.sock");
        let listener = UnixListener::bind(&socket).expect("bind");
        // Answers the liveness check of the connection, then is gone.
        let service = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let _ = read_frame::<_, Request>(&mut stream);
            let _ = write_frame(&mut stream, &Message::Sessions(vec![]));
        });
        // Nothing to start another with.
        let client = DaemonClient::connect_or_spawn(home.path(), Path::new("/nonexistent"))
            .expect("connect");
        service.join().expect("the service");

        assert!(client.service_version().is_err());
        assert_eq!(running_service(&client), 0);
    }
}

//! What the window asks of the shells of this computer.

use super::session::{blocking, CommandError};
use crate::daemon::kyra_home;
use crate::shell::{self, install};
use serde::Serialize;
use tauri::ipc::Channel;

#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Found {
    git_bash: bool,
    /// An installer of Git still runs: its Git is not taken for installed, and nothing is offered.
    git_installing: bool,
}

#[tauri::command]
pub async fn shell_found() -> Result<Found, CommandError> {
    // It reads the registry and the folders of `PATH`.
    blocking(|| {
        let git_installing = install::under_way(&kyra_home()?);
        Ok(Found {
            git_bash: !git_installing && shell::git_bash().is_some(),
            git_installing,
        })
    })
    .await
}

/// Downloads and runs the installer of Git for Windows, telling `channel` each step until `Ready` or `Failed`. Only
/// the window's "Install" asks for it.
#[tauri::command]
pub async fn git_bash_install(channel: Channel<install::State>) -> Result<(), CommandError> {
    blocking(move || {
        let home = kyra_home()?;
        install::install_from_internet(&install::Computer, &home, &mut |state| {
            // A window that is gone is told nothing; the install goes on.
            let _ = channel.send(state);
        });
        Ok(())
    })
    .await
}

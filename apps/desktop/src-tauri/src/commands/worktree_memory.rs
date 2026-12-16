//! Tauri adapters over the worktree memory, kept in the same folder as the preferences.

use super::session::CommandError;
use crate::worktree_memory::{self, WorktreeMemory};
use anyhow::Context;
use tauri::{AppHandle, Manager, Runtime};

#[tauri::command]
pub fn worktree_memory_load<R: Runtime>(app: AppHandle<R>) -> Result<WorktreeMemory, CommandError> {
    let dir = app
        .path()
        .app_config_dir()
        .context("no app config folder")?;
    Ok(worktree_memory::load(&dir)?)
}

#[tauri::command]
pub fn worktree_memory_save<R: Runtime>(
    app: AppHandle<R>,
    memory: WorktreeMemory,
) -> Result<(), CommandError> {
    let dir = app
        .path()
        .app_config_dir()
        .context("no app config folder")?;
    Ok(worktree_memory::save(&dir, &memory)?)
}

//! Review commands: the repos around some folders, what a checkout changed, one file of it, and its live watch.

use super::session::{blocking, CommandError};
use crate::review::{changes::changes, file_view, Changes, FileView, Git, ReviewWatcher};
use anyhow::{bail, Result};
use kyra_gitdir::{repo_at, Repo};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use tauri::ipc::Channel;
use tauri::State;

/// The git in use and the only watch there is. Clones share both.
#[derive(Default, Clone)]
pub struct ReviewState {
    /// Looked for once; until it is found, every command looks again.
    git: Arc<Mutex<Option<Git>>>,
    watcher: Arc<Mutex<Option<ReviewWatcher>>>,
}

/// The repo around each folder, in the same order; `None` where there is none.
pub fn repos(folders: &[String]) -> Vec<Option<Repo>> {
    folders.iter().map(|f| repo_at(Path::new(f))).collect()
}

/// The checkout whose top folder is `root`. Any other folder is an error: git's paths would be read from the wrong
/// place.
fn checkout_at(root: &str) -> Result<Repo> {
    let folder = Path::new(root);
    match repo_at(folder) {
        Some(repo) if folder.canonicalize().ok().as_ref() == Some(&repo.current.root) => Ok(repo),
        _ => bail!("{root:?} is not the top folder of a checkout"),
    }
}

impl ReviewState {
    fn git(&self) -> Result<Git> {
        let mut git = self.git.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(git) = &*git {
            return Ok(git.clone());
        }
        Ok(git.insert(Git::locate()?).clone())
    }

    pub fn changes(&self, root: &str) -> Result<Changes> {
        changes(&self.git()?, &checkout_at(root)?.current.root)
    }

    pub fn file(
        &self,
        root: &str,
        base: &str,
        path: &str,
        old_path: Option<&str>,
    ) -> Result<FileView> {
        let root = checkout_at(root)?.current.root;
        file_view(&self.git()?, &root, base, path, old_path)
    }

    /// Watches `root` instead of what was watched, which stops first and also when this fails.
    pub fn watch(&self, root: &str, on_change: impl Fn() + Send + 'static) -> Result<()> {
        let mut watcher = self.watcher.lock().unwrap_or_else(PoisonError::into_inner);
        *watcher = None;
        *watcher = Some(ReviewWatcher::start(
            self.git()?,
            &checkout_at(root)?,
            on_change,
        )?);
        Ok(())
    }

    /// Once it returns nothing is notified any more.
    pub fn unwatch(&self) {
        *self.watcher.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
}

#[tauri::command]
pub async fn review_repos(folders: Vec<String>) -> Result<Vec<Option<Repo>>, CommandError> {
    blocking(move || Ok(repos(&folders))).await
}

#[tauri::command]
pub async fn review_changes(
    state: State<'_, ReviewState>,
    root: String,
) -> Result<Changes, CommandError> {
    let state = state.inner().clone();
    blocking(move || state.changes(&root)).await
}

#[tauri::command]
pub async fn review_file(
    state: State<'_, ReviewState>,
    root: String,
    base: String,
    path: String,
    old_path: Option<String>,
) -> Result<FileView, CommandError> {
    let state = state.inner().clone();
    blocking(move || state.file(&root, &base, &path, old_path.as_deref())).await
}

/// Sends `()` into `channel` whenever the review of `root` may have changed. Replaces any earlier watch.
#[tauri::command]
pub async fn review_watch(
    state: State<'_, ReviewState>,
    root: String,
    channel: Channel<()>,
) -> Result<(), CommandError> {
    let state = state.inner().clone();
    blocking(move || {
        state.watch(&root, move || {
            if let Err(error) = channel.send(()) {
                eprintln!("kyra: the review channel is gone: {error}");
            }
        })
    })
    .await
}

#[tauri::command]
pub async fn review_unwatch(state: State<'_, ReviewState>) -> Result<(), CommandError> {
    let state = state.inner().clone();
    // Stopping waits for the watcher's threads.
    blocking(move || {
        state.unwatch();
        Ok(())
    })
    .await
}

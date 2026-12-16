//! Review commands: the repos around some folders, what a checkout changed, one file of it, the documents of a lane, and
//! the live watch.

use super::session::{blocking, CommandError};
use crate::review::docs::{doc_view, docs, Baselines, DocEntry, DocSource, DocView, Opened};
use crate::review::{changes::changes, file_view, Changes, FileView, Git, ReviewWatcher};
use anyhow::{bail, Result};
use kyra_gitdir::{repo_at, Repo};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use tauri::ipc::Channel;
use tauri::State;

/// The most checkouts whose last list of changes is kept for `review_docs`.
const LISTED_LIMIT: usize = 16;

/// The git in use, the only watch there is, and what the documents remember. Clones share all of it.
#[derive(Default, Clone)]
pub struct ReviewState {
    /// Looked for once; until it is found, every command looks again.
    git: Arc<Mutex<Option<Git>>>,
    watcher: Arc<Mutex<Option<ReviewWatcher>>>,
    /// The list each checkout's last `review_changes` made, until its documents are listed. By checkout, so a slow
    /// answer for one never replaces another's.
    listed: Arc<Mutex<HashMap<PathBuf, Changes>>>,
    baselines: Arc<Mutex<Baselines>>,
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
        let root = checkout_at(root)?.current.root;
        let list = changes(&self.git()?, &root)?;
        let mut listed = self.listed.lock().unwrap_or_else(PoisonError::into_inner);
        if listed.len() >= LISTED_LIMIT && !listed.contains_key(&root) {
            listed.clear();
        }
        listed.insert(root, list.clone());
        Ok(list)
    }

    /// The documents of `root`. A refresh lists the changes once: this uses the list `changes` just made for `root`, or
    /// makes one when there is none. The first listing for a lane remembers the unversioned documents as they are.
    /// No lock is held while git runs or a file is read.
    pub fn docs(&self, lane: &str, root: &str) -> Result<Vec<DocEntry>> {
        let repo = checkout_at(root)?;
        let git = self.git()?;
        let reused = self
            .listed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&repo.current.root);
        let list = match reused {
            Some(list) => list,
            None => changes(&git, &repo.current.root)?,
        };
        let entries = docs(&git, &repo, &list)?;
        let known = self.baselines().knows(lane, &repo.current.root);
        if !known {
            let opened = Opened::read(&repo, &entries);
            self.baselines().keep(lane, &repo.current.root, opened);
        }
        Ok(entries)
    }

    pub fn doc(
        &self,
        lane: &str,
        root: &str,
        base: &str,
        path: &str,
        old_path: Option<&str>,
        source: DocSource,
    ) -> Result<DocView> {
        let repo = checkout_at(root)?;
        let opened = self
            .baselines()
            .text_at_open(lane, &repo.current.root, path);
        doc_view(
            &self.git()?,
            &repo,
            base,
            path,
            old_path,
            source,
            opened.as_deref(),
        )
    }

    /// Drops what the lane's first open saw.
    pub fn forget(&self, lane: &str) {
        self.baselines().forget(lane);
    }

    fn baselines(&self) -> std::sync::MutexGuard<'_, Baselines> {
        self.baselines
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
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

#[tauri::command]
pub async fn review_docs(
    state: State<'_, ReviewState>,
    lane_id: String,
    root: String,
) -> Result<Vec<DocEntry>, CommandError> {
    let state = state.inner().clone();
    blocking(move || state.docs(&lane_id, &root)).await
}

#[tauri::command]
pub async fn review_doc(
    state: State<'_, ReviewState>,
    lane_id: String,
    root: String,
    base: String,
    path: String,
    old_path: Option<String>,
    source: DocSource,
) -> Result<DocView, CommandError> {
    let state = state.inner().clone();
    blocking(move || state.doc(&lane_id, &root, &base, &path, old_path.as_deref(), source)).await
}

/// The lane is gone: what its first open saw is no longer needed.
#[tauri::command]
pub async fn review_forget(
    state: State<'_, ReviewState>,
    lane_id: String,
) -> Result<(), CommandError> {
    let state = state.inner().clone();
    blocking(move || {
        state.forget(&lane_id);
        Ok(())
    })
    .await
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

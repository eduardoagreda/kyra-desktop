//! Review commands: the repos around some folders, what a checkout changed, one file of it, the documents of a lane, and
//! the live watch; and the web address a document opens in the browser.

use super::session::{blocking, CommandError};
use crate::review::changes::changes;
use crate::review::docs::{doc_view, docs, only_code, root_of, DocEntry, DocSource, DocView};
use crate::review::elsewhere::{neighbours, sol_code, sols_of, work, Neighbour, SolCode, Work};
use crate::review::evidence::{self, evidence, Evidence};
use crate::review::image::image;
use crate::review::in_main::{in_main, InMain};
use crate::review::loose::{self, LooseDoc};
use crate::review::reviewed::{mark, remembered_listing, Reviewed, Shown};
use crate::review::{file_view, Changes, FileView, Git, ReviewWatcher};
use anyhow::{bail, Context, Result};
use kyra_gitdir::{repo_at, Repo};
use serde::Serialize;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tauri::ipc::Channel;
use tauri::State;

/// The code of a SOL in one repo, and how much its branch changed.
#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SolRepo {
    #[serde(flatten)]
    pub code: SolCode,
    /// Files of code, documents left out; `None` in the three of them when the changes could not be read.
    pub files: Option<usize>,
    pub added: Option<u64>,
    pub removed: Option<u64>,
}

/// The SOL a lane is about, and where its code is.
#[derive(Serialize, Debug, Clone, PartialEq, Default)]
pub struct Sol {
    pub sols: Vec<String>,
    /// The lane's repo first.
    pub code: Vec<SolRepo>,
}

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
    /// What stays to be read in each checkout. Without a folder it lives only as long as the process.
    reviewed: Arc<Reviewed>,
    /// The evidence folders the last listing of each checkout found: nothing outside them is read or opened.
    evidence: Arc<Mutex<HashMap<PathBuf, Vec<PathBuf>>>>,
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
    /// A state that remembers what stays to be read in `dir`.
    pub fn with_store(dir: &Path) -> Self {
        Self {
            reviewed: Arc::new(Reviewed::at(dir)),
            ..Self::default()
        }
    }

    fn git(&self) -> Result<Git> {
        let mut git = self.git.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(git) = &*git {
            return Ok(git.clone());
        }
        Ok(git.insert(Git::locate()?).clone())
    }

    /// The changes of `root`, without the documents: those are in `docs`.
    pub fn changes(&self, root: &str) -> Result<Changes> {
        let root = checkout_at(root)?.current.root;
        let git = self.git()?;
        let (list, generation) = remembered_listing(&git, &root, &self.reviewed, &mut || {})?;
        self.keep_listed(&git, root, list, generation)
    }

    /// Every change of the branch of `root`, the ones marked as reviewed too. It only looks: nothing is remembered.
    pub fn whole_changes(&self, root: &str) -> Result<Changes> {
        let root = checkout_at(root)?.current.root;
        let git = self.git()?;
        let generation = self.reviewed.generation();
        let list = changes(&git, &root)?;
        self.keep_listed(&git, root, list, generation)
    }

    /// How much of the whole branch of `root` is in the main branch already, marked as reviewed or not.
    pub fn in_main(&self, root: &str) -> Result<Option<InMain>> {
        let root = checkout_at(root)?.current.root;
        in_main(&self.git()?, &root)
    }

    /// What there is to review in each of `roots`, in the same order; `None` where it could not be read.
    pub fn work(&self, roots: &[String]) -> Vec<Option<Work>> {
        let ask = |root: &String| work(&self.git()?, &checkout_at(root)?.current);
        let said = |root: &String| {
            ask(root)
                .inspect_err(|error| eprintln!("kyra: no answer about {root}: {error:#}"))
                .ok()
        };
        roots.iter().map(said).collect()
    }

    /// Keeps `list` for the documents, and gives it without them.
    fn keep_listed(
        &self,
        git: &Git,
        root: PathBuf,
        list: Changes,
        generation: u64,
    ) -> Result<Changes> {
        let code = only_code(git, &root, list.clone())?;
        let mut listed = self.listed.lock().unwrap_or_else(PoisonError::into_inner);
        // A mark that came in since would have cleared this list: it is not kept.
        if self.reviewed.generation() == generation {
            if listed.len() >= LISTED_LIMIT && !listed.contains_key(&root) {
                listed.clear();
            }
            listed.insert(root, list);
        }
        Ok(code)
    }

    /// Marks what was on screen as reviewed (see `reviewed::mark`).
    pub fn mark(&self, root: &str, head: Option<&str>, shown: &[Shown]) -> Result<()> {
        let root = checkout_at(root)?.current.root;
        mark(&self.git()?, &root, &self.reviewed, head, shown)?;
        self.listed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&root);
        Ok(())
    }

    /// The documents of `root`. A refresh lists the changes once: this uses the list `changes` just made for `root`, or
    /// makes one when there is none.
    /// No lock is held while git runs or a file is read.
    pub fn docs(&self, root: &str) -> Result<Vec<DocEntry>> {
        let repo = checkout_at(root)?;
        let git = self.git()?;
        let reused = self
            .listed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&repo.current.root);
        let list = match reused {
            Some(list) => list,
            None => remembered_listing(&git, &repo.current.root, &self.reviewed, &mut || {})?.0,
        };
        docs(&git, &repo, &list)
    }

    /// The text of one document of `root`.
    pub fn doc(&self, root: &str, path: &str, source: DocSource) -> Result<DocView> {
        doc_view(&checkout_at(root)?, path, source)
    }

    /// An image of the document `doc_path`, read from the checkout `source` names (see `review::image`).
    pub fn image(
        &self,
        root: &str,
        source: DocSource,
        doc_path: &str,
        href: &str,
    ) -> Result<Option<String>> {
        let repo = checkout_at(root)?;
        image(&root_of(&repo, source), doc_path, href)
    }

    /// What the end-to-end tests of the SOL of `root` left on disk, the latest run first. `home`: the user's home folder.
    pub fn evidence(&self, root: &str, home: Option<&Path>) -> Result<Evidence> {
        let repo = checkout_at(root)?;
        let (folders, found) = evidence(&repo, home);
        self.evidence_folders().insert(repo.current.root, folders);
        Ok(found)
    }

    fn evidence_folders(&self) -> std::sync::MutexGuard<'_, HashMap<PathBuf, Vec<PathBuf>>> {
        self.evidence.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn folders_of(&self, root: &str) -> Result<Vec<PathBuf>> {
        let repo = checkout_at(root)?;
        let known = self.evidence_folders().get(&repo.current.root).cloned();
        Ok(known.unwrap_or_default())
    }

    /// A capture of the last `evidence` of `root`, as a data URL; `None` when there is nothing to show.
    pub fn evidence_image(&self, root: &str, path: &str) -> Result<Option<String>> {
        evidence::capture(&self.folders_of(root)?, Path::new(path))
    }

    /// The video at `path` of the last `evidence` of `root`, checked to be one before anything opens it.
    pub fn evidence_video(&self, root: &str, path: &str) -> Result<PathBuf> {
        evidence::video(&self.folders_of(root)?, Path::new(path))
    }

    /// The SOL of the document at `path` or else of the checkouts of `roots`, and in which repos it has code. It only
    /// looks: nothing is remembered. `home`: the user's home folder.
    pub fn sol(&self, roots: &[String], path: Option<&str>, home: Option<&Path>) -> Sol {
        let sols = sols_of(roots, path);
        if sols.is_empty() {
            return Sol::default();
        }
        let code = sol_code(roots, &sols, home).into_iter().map(|code| {
            let changed = code
                .checkout
                .root
                .to_str()
                .map(|root| self.whole_changes(root));
            let Some(Ok(changed)) = changed else {
                return SolRepo {
                    code,
                    files: None,
                    added: None,
                    removed: None,
                };
            };
            let sum = |of: fn(&crate::review::changes::ChangedFile) -> Option<u32>| {
                changed.files.iter().filter_map(of).map(u64::from).sum()
            };
            SolRepo {
                files: Some(changed.files.len()),
                added: Some(sum(|file| file.added)),
                removed: Some(sum(|file| file.removed)),
                code,
            }
        });
        Sol {
            sols: sols.into_iter().collect(),
            code: code.collect(),
        }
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

/// Runs what a command of the review asks, off the async runtime. The review is not made for Windows yet: there
/// nothing of it runs, and every one of its commands says so.
async fn review_command<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T, CommandError> {
    if cfg!(windows) {
        return Err(CommandError::Refused {
            code: "review_not_on_windows".into(),
            message: "The review of changes is not available on Windows yet.".into(),
        });
    }
    blocking(work).await
}

#[tauri::command]
pub async fn review_repos(folders: Vec<String>) -> Result<Vec<Option<Repo>>, CommandError> {
    review_command(move || Ok(repos(&folders))).await
}

/// The repos beside the one `roots` are checkouts of.
#[tauri::command]
pub async fn review_neighbours(roots: Vec<String>) -> Result<Vec<Neighbour>, CommandError> {
    review_command(move || {
        let home = std::env::home_dir().and_then(|home| home.canonicalize().ok());
        Ok(neighbours(&roots, home.as_deref()))
    })
    .await
}

/// The SOL of the document at `path`, or else of `roots`, and where its code is.
#[tauri::command]
pub async fn review_sol(
    state: State<'_, ReviewState>,
    roots: Vec<String>,
    path: Option<String>,
) -> Result<Sol, CommandError> {
    let state = state.inner().clone();
    review_command(move || {
        let home = std::env::home_dir().and_then(|home| home.canonicalize().ok());
        Ok(state.sol(&roots, path.as_deref(), home.as_deref()))
    })
    .await
}

#[tauri::command]
pub async fn review_work(
    state: State<'_, ReviewState>,
    roots: Vec<String>,
) -> Result<Vec<Option<Work>>, CommandError> {
    let state = state.inner().clone();
    review_command(move || Ok(state.work(&roots))).await
}

#[tauri::command]
pub async fn review_changes(
    state: State<'_, ReviewState>,
    root: String,
    whole: bool,
) -> Result<Changes, CommandError> {
    let state = state.inner().clone();
    review_command(move || {
        if whole {
            state.whole_changes(&root)
        } else {
            state.changes(&root)
        }
    })
    .await
}

#[tauri::command]
pub async fn review_in_main(
    state: State<'_, ReviewState>,
    root: String,
) -> Result<Option<InMain>, CommandError> {
    let state = state.inner().clone();
    review_command(move || state.in_main(&root)).await
}

#[tauri::command]
pub async fn review_mark(
    state: State<'_, ReviewState>,
    root: String,
    head: Option<String>,
    files: Vec<Shown>,
) -> Result<(), CommandError> {
    let state = state.inner().clone();
    review_command(move || state.mark(&root, head.as_deref(), &files)).await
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
    review_command(move || state.file(&root, &base, &path, old_path.as_deref())).await
}

#[tauri::command]
pub async fn review_docs(
    state: State<'_, ReviewState>,
    root: String,
) -> Result<Vec<DocEntry>, CommandError> {
    let state = state.inner().clone();
    review_command(move || state.docs(&root)).await
}

#[tauri::command]
pub async fn review_doc(
    state: State<'_, ReviewState>,
    root: String,
    path: String,
    source: DocSource,
) -> Result<DocView, CommandError> {
    let state = state.inner().clone();
    review_command(move || state.doc(&root, &path, source)).await
}

/// An image a document refers to, as a data URL for an `<img>`; `None` when there is nothing to show.
#[tauri::command]
pub async fn review_image(
    state: State<'_, ReviewState>,
    root: String,
    source: DocSource,
    doc_path: String,
    href: String,
) -> Result<Option<String>, CommandError> {
    let state = state.inner().clone();
    review_command(move || state.image(&root, source, &doc_path, &href)).await
}

/// The documents `written` names for someone in `folder`, in the same order; `None` where there is none. Opens no file.
#[tauri::command]
pub async fn review_find_docs(
    folder: String,
    written: Vec<String>,
) -> Result<Vec<Option<String>>, CommandError> {
    review_command(move || {
        let home = std::env::home_dir();
        let find = |written: &String| {
            let found = loose::find(Path::new(&folder), home.as_deref(), written)?;
            Some(found.to_str()?.to_owned())
        };
        Ok(written.iter().map(find).collect())
    })
    .await
}

/// The document at `path`, wherever it is; `None` when it is still as `seen`.
#[tauri::command]
pub async fn review_read_doc(
    path: String,
    seen: Option<String>,
) -> Result<Option<LooseDoc>, CommandError> {
    review_command(move || loose::read(Path::new(&path), seen.as_deref())).await
}

/// An image the document at `path` refers to, as `review_image` gives it.
#[tauri::command]
pub async fn review_loose_image(
    path: String,
    href: String,
) -> Result<Option<String>, CommandError> {
    review_command(move || loose::image(Path::new(&path), &href)).await
}

/// What the end-to-end tests of the SOL of `root` left on disk, the latest run first.
#[tauri::command]
pub async fn review_evidence(
    state: State<'_, ReviewState>,
    root: String,
) -> Result<Evidence, CommandError> {
    let state = state.inner().clone();
    review_command(move || {
        let home = std::env::home_dir().and_then(|home| home.canonicalize().ok());
        state.evidence(&root, home.as_deref())
    })
    .await
}

/// A capture `review_evidence` listed, as a data URL; `None` when there is nothing to show.
#[tauri::command]
pub async fn review_evidence_image(
    state: State<'_, ReviewState>,
    root: String,
    path: String,
) -> Result<Option<String>, CommandError> {
    let state = state.inner().clone();
    review_command(move || state.evidence_image(&root, &path)).await
}

/// Opens a video `review_evidence` listed in the user's player.
#[tauri::command]
pub async fn review_evidence_play(
    state: State<'_, ReviewState>,
    root: String,
    path: String,
) -> Result<(), CommandError> {
    let state = state.inner().clone();
    review_command(move || {
        let video = state.evidence_video(&root, &path)?;
        hand_over(OPENER, video.as_os_str(), OPENING)
    })
    .await
}

/// `url` when it is a web address to hand to the browser: `http` or `https`, with a host, and nothing a shell or `open`
/// could read as anything else (no blank, no control character). It starts with `http`, so it is never an option.
pub fn web_url(url: &str) -> Result<&str> {
    let rest = ["https://", "http://"]
        .iter()
        .find_map(|scheme| {
            let head = url.get(..scheme.len())?;
            head.eq_ignore_ascii_case(scheme)
                .then(|| &url[scheme.len()..])
        })
        .context("only http and https addresses are opened")?;
    if url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        bail!("the address has a blank or a control character");
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = authority.rsplit('@').next().unwrap_or_default();
    if host.is_empty() || host.starts_with(':') {
        bail!("the address has no host");
    }
    Ok(url)
}

/// `url` with no `"`: the program that Windows hands it to reads its command line, where one would end the address.
#[cfg(any(windows, test))]
fn quoted_for_windows(url: &str) -> String {
    url.replace('"', "%22")
}

/// Hands an address to the user's browser, or a file to the program that opens it.
const OPENER: &str = if cfg!(target_os = "macos") {
    "/usr/bin/open"
} else {
    "xdg-open"
};

/// Opens a web address in the browser.
#[tauri::command]
pub async fn open_url(url: String) -> Result<(), CommandError> {
    blocking(move || open_web(web_url(&url)?)).await
}

fn open_web(url: &str) -> Result<()> {
    #[cfg(windows)]
    return kyra_os::open::open_address(&quoted_for_windows(url))
        .context("could not open the address");
    #[cfg(not(windows))]
    hand_over(OPENER, url.as_ref(), OPENING)
}

/// A failure to open an address comes sooner than this. After it, what runs is the browser itself: without a desktop
/// to ask, `xdg-open` stays until the browser is closed.
const OPENING: Duration = Duration::from_secs(3);

/// Runs `program` with `argument`, and fails if it does within `patience`. It is not stopped after that.
fn hand_over(program: &str, argument: &OsStr, patience: Duration) -> anyhow::Result<()> {
    let mut child = std::process::Command::new(program)
        .arg(argument)
        .spawn()
        .with_context(|| format!("could not run {program}"))?;
    let (ended, end) = std::sync::mpsc::channel();
    // It also collects the process, whenever it ends.
    std::thread::spawn(move || ended.send(child.wait()));
    let Ok(status) = end.recv_timeout(patience) else {
        return Ok(());
    };
    if !status.context("could not wait for the opener")?.success() {
        bail!("{program} could not open it");
    }
    Ok(())
}

/// Sends `()` into `channel` whenever the review of `root` may have changed. Replaces any earlier watch.
#[tauri::command]
pub async fn review_watch(
    state: State<'_, ReviewState>,
    root: String,
    channel: Channel<()>,
) -> Result<(), CommandError> {
    let state = state.inner().clone();
    review_command(move || {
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
    review_command(move || {
        state.unwatch();
        Ok(())
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::time::Instant;

    #[test]
    fn only_addresses_of_the_web_are_opened() {
        for web in ["https://example.com/a?b=c#d", "HTTP://localhost:1420"] {
            assert_eq!(web_url(web).expect(web), web);
        }
        for other in [
            "file:///C:/Windows/System32/calc.exe",
            r"C:\Windows\System32\calc.exe",
            "ms-settings:",
            "javascript:alert(1)",
            "http://",
            "https://exa mple.com",
        ] {
            assert!(web_url(other).is_err(), "{other}");
        }
    }

    #[test]
    fn a_quote_in_an_address_is_encoded_for_windows() {
        assert_eq!(
            quoted_for_windows(r#"https://example.com/?q="a b""#),
            "https://example.com/?q=%22a b%22"
        );
        let plain = "https://example.com/a%22?b=c#d";
        assert_eq!(quoted_for_windows(plain), plain);
    }

    #[cfg(windows)]
    #[test]
    fn on_windows_a_command_of_the_review_says_it_is_not_there_and_runs_nothing() {
        let refused: Result<(), _> =
            tauri::async_runtime::block_on(review_command(|| panic!("ran")));
        let Err(CommandError::Refused { code, message }) = refused else {
            panic!("not refused");
        };
        assert_eq!(code, "review_not_on_windows");
        assert!(message.contains("Windows"), "{message}");
    }

    #[cfg(unix)]
    #[test]
    fn an_opener_that_stays_is_not_waited_for_and_one_that_fails_is_told() {
        let patience = Duration::from_millis(300);
        let started = Instant::now();
        hand_over("sleep", OsStr::new("3"), patience).expect("still running is open");
        assert!(started.elapsed() < Duration::from_secs(2));
        hand_over("true", OsStr::new("x"), Duration::from_secs(5)).expect("opened");
        assert!(hand_over("false", OsStr::new("x"), Duration::from_secs(5)).is_err());
        assert!(hand_over("/nonexistent", OsStr::new("x"), patience).is_err());
    }
}

//! A document (`.md`) opened by its path, from any folder: the one a terminal shows. It needs no lane and no repo.
//! Looking for one asks the disk only for its metadata, because macOS asks the user for permission when a file of a
//! protected folder is opened, and pointing at a path must not do that. Reading comes only after a click.

use super::changes::stamp;
use super::file::{is_binary, read_disk, Disk};
use super::image;
use anyhow::{bail, Context, Result};
use kyra_gitdir::repo_at;
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use unicode_normalization::UnicodeNormalization;

#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LooseDoc {
    pub path: String,
    /// The top folder of its checkout, else the folder it is in.
    pub root: String,
    /// Its path from `root`.
    pub name: String,
    /// The folder name of the main checkout of its repo; `None` outside git.
    pub repo: Option<String>,
    /// Changes whenever the file does.
    pub stamp: String,
    pub text: String,
}

/// The document `written` names for someone in `folder`, by its real path; `None` when there is no such `.md` file.
pub fn find(folder: &Path, home: Option<&Path>, written: &str) -> Option<PathBuf> {
    let path = match written.strip_prefix("~/") {
        Some(rest) => home?.join(rest),
        None => folder.join(written),
    };
    if !path.is_absolute() {
        return None;
    }
    // The disk may hold an accent in the other form than the terminal printed.
    let text = path.to_str()?;
    let forms = [text.to_owned(), text.nfc().collect(), text.nfd().collect()];
    let found = forms.iter().map(Path::new).find(|path| is_document(path))?;
    found.canonicalize().ok().filter(|path| is_document(path))
}

/// The document at `path`, or `None` when it is still as `seen`, the stamp of an earlier answer.
pub fn read(path: &Path, seen: Option<&str>) -> Result<Option<LooseDoc>> {
    let path = real_document(path)?;
    // Before the text, so a change that comes in between is read the next time. And before the repo, which is several
    // files more: this is asked every two seconds.
    let stamp = stamp(&path);
    if seen == Some(stamp.as_str()) {
        return Ok(None);
    }
    let place = Place::of(&path)?;
    let disk = read_disk(&place.root, &place.path)
        .with_context(|| format!("could not read {}", place.path.display()))?;
    let (bytes, cut) = disk.bytes();
    // Half a document would look like the whole one.
    if !matches!(disk, Disk::File { .. }) || cut || is_binary(bytes) {
        bail!(
            "{} is not a document that can be read",
            place.path.display()
        );
    }
    Ok(Some(LooseDoc {
        text: String::from_utf8_lossy(bytes).into_owned(),
        path: text_of(&place.path)?,
        root: text_of(&place.root)?,
        name: place.name,
        repo: place.repo,
        stamp,
    }))
}

/// An image the document at `path` shows, from inside its root (see `review::image`).
pub fn image(path: &Path, href: &str) -> Result<Option<String>> {
    let place = Place::of(path)?;
    image::image(&place.root, &place.name, href)
}

/// Where a document is.
struct Place {
    path: PathBuf,
    root: PathBuf,
    name: String,
    repo: Option<String>,
}

impl Place {
    fn of(path: &Path) -> Result<Place> {
        let path = real_document(path)?;
        let folder = path.parent().context("a file has a folder")?;
        let repo = repo_at(folder).filter(|repo| path.starts_with(&repo.current.root));
        let root = repo
            .as_ref()
            .map_or(folder, |repo| &repo.current.root)
            .to_path_buf();
        let name = text_of(path.strip_prefix(&root)?)?;
        let repo = repo.and_then(|repo| Some(repo.main_root.file_name()?.to_str()?.to_owned()));
        Ok(Place {
            path,
            root,
            name,
            repo,
        })
    }
}

/// The real path of the document at `path`.
fn real_document(path: &Path) -> Result<PathBuf> {
    let real = path
        .canonicalize()
        .with_context(|| format!("could not find {}", path.display()))?;
    if !path.is_absolute() || !is_document(path) || !is_document(&real) {
        bail!("{} is not a document", path.display());
    }
    Ok(real)
}

/// An existing `.md` file, in any letter case. Never opens it.
fn is_document(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
        && fs::metadata(path).is_ok_and(|meta| meta.is_file())
}

fn text_of(path: &Path) -> Result<String> {
    let text = path.to_str();
    Ok(text.context("the path is not text")?.to_owned())
}

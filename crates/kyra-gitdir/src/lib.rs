//! The git checkout around a folder, read from the `.git` files (never by running `git`).
//! The parsers are pure; `git_place` is the thin reader around them.

use kyra_protocol::GitPlace;
use serde::Serialize;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;

/// How far up `git_place` walks looking for `.git`.
const MAX_LEVELS: usize = 64;
const SHORT_SHA: usize = 7;

#[derive(Debug, Clone, PartialEq)]
pub enum Head {
    Branch(String),
    /// Short commit id.
    Detached(String),
}

/// `ref: refs/heads/<b>` is a branch, a bare 40/64-hex id is detached; anything else is `None`.
pub fn parse_head(text: &str) -> Option<Head> {
    let line = text.lines().next()?.trim();
    if let Some(target) = line.strip_prefix("ref:") {
        let branch = target.trim().strip_prefix("refs/heads/")?;
        return (!branch.is_empty()).then(|| Head::Branch(branch.to_string()));
    }
    let is_sha = matches!(line.len(), 40 | 64) && line.bytes().all(|b| b.is_ascii_hexdigit());
    is_sha.then(|| Head::Detached(line[..SHORT_SHA].to_string()))
}

/// The path in a `.git` file (`gitdir: <path>`), as written.
pub fn parse_gitdir_file(text: &str) -> Option<PathBuf> {
    let path = text.lines().next()?.strip_prefix("gitdir:")?.trim();
    (!path.is_empty()).then(|| PathBuf::from(path))
}

/// Resolves `.` and `..` without touching the disk.
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// `<main>/.git` → `main`; a bare `<name>.git` → `name`.
fn repo_name(common_dir: &Path) -> Option<String> {
    let name = common_dir.file_name()?.to_str()?;
    if name == ".git" {
        return common_dir
            .parent()?
            .file_name()?
            .to_str()
            .map(str::to_owned);
    }
    Some(name.strip_suffix(".git").unwrap_or(name).to_string())
}

/// `<common>/worktrees/<name>` → `name`.
fn worktree_name(git_dir: &Path) -> Option<String> {
    let parent = git_dir.parent()?.file_name()?;
    (parent == "worktrees").then_some(())?;
    git_dir.file_name()?.to_str().map(str::to_owned)
}

fn place(repo: String, head: Head, worktree: Option<String>) -> GitPlace {
    let (branch, detached) = match head {
        Head::Branch(b) => (Some(b), None),
        Head::Detached(sha) => (None, Some(sha)),
    };
    GitPlace {
        repo,
        branch,
        detached,
        worktree,
    }
}

fn read_head(git_dir: &Path) -> Option<Head> {
    parse_head(&fs::read_to_string(git_dir.join("HEAD")).ok()?)
}

/// Walks up from `folder` to the first `.git`; a directory is a main checkout, a file a linked worktree
/// (or a submodule, which has no `commondir`). Missing, malformed or unreadable → `None`.
pub fn git_place(folder: &Path) -> Option<GitPlace> {
    let mut dir = folder;
    for _ in 0..MAX_LEVELS {
        let dot_git = dir.join(".git");
        match fs::metadata(&dot_git) {
            // A `.git` folder without a readable HEAD is no checkout: look further up.
            Ok(meta) if meta.is_dir() => {
                if let Some(head) = read_head(&dot_git) {
                    let repo = dir.file_name()?.to_str()?.to_string();
                    return Some(place(repo, head, None));
                }
            }
            Ok(_) => return linked_place(dir, &dot_git),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(_) => return None,
        }
        dir = dir.parent()?;
    }
    None
}

fn linked_place(dir: &Path, dot_git: &Path) -> Option<GitPlace> {
    let git_dir = normalize(&dir.join(parse_gitdir_file(&fs::read_to_string(dot_git).ok()?)?));
    let head = read_head(&git_dir)?;
    match fs::read_to_string(git_dir.join("commondir")) {
        Ok(common) => {
            let common = normalize(&git_dir.join(common.trim()));
            Some(place(repo_name(&common)?, head, worktree_name(&git_dir)))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            Some(place(dir.file_name()?.to_str()?.to_string(), head, None))
        }
        Err(_) => None,
    }
}

/// One working copy of a repo: the main checkout or a linked worktree.
#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Checkout {
    pub root: PathBuf,
    /// The linked worktree's name, as `GitPlace.worktree`; `None` for the main checkout.
    pub name: Option<String>,
    pub branch: Option<String>,
    pub detached: Option<String>,
    /// Latest mtime of this checkout's `index` and `logs/HEAD`, ms since the epoch; 0 when neither exists.
    pub activity_ms: u64,
    #[serde(skip)]
    pub git_dir: PathBuf,
}

/// A repo as seen from one of its checkouts. All paths are canonical.
#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Repo {
    pub main_root: PathBuf,
    /// The checkout `folder` is in.
    pub current: Checkout,
    /// Main checkout first, then linked worktrees by `activity_ms`, newest first.
    pub checkouts: Vec<Checkout>,
    #[serde(skip)]
    pub common_dir: PathBuf,
}

fn activity_ms(git_dir: &Path) -> u64 {
    ["index", "logs/HEAD"]
        .iter()
        .filter_map(|file| fs::metadata(git_dir.join(file)).ok()?.modified().ok())
        .filter_map(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|age| age.as_millis() as u64)
        .max()
        .unwrap_or(0)
}

/// The main checkout a submodule's git dir names in its config (`core.worktree`), which no bare repo has.
fn work_tree(common_dir: &Path) -> Option<PathBuf> {
    let config = fs::read_to_string(common_dir.join("config")).ok()?;
    let value = config.lines().find_map(|line| {
        let (key, value) = line.split_once('=')?;
        (key.trim() == "worktree").then(|| value.trim())
    })?;
    common_dir.join(value).canonicalize().ok()
}

fn checkout(root: PathBuf, git_dir: PathBuf, name: Option<String>) -> Checkout {
    let (branch, detached) = match read_head(&git_dir) {
        Some(Head::Branch(b)) => (Some(b), None),
        Some(Head::Detached(sha)) => (None, Some(sha)),
        None => (None, None),
    };
    Checkout {
        activity_ms: activity_ms(&git_dir),
        root,
        name,
        branch,
        detached,
        git_dir,
    }
}

/// The checkout around `folder` (root and git dir), walking up like `git_place`.
fn locate(folder: &Path) -> Option<(PathBuf, PathBuf)> {
    let mut dir = folder;
    for _ in 0..MAX_LEVELS {
        let dot_git = dir.join(".git");
        match fs::metadata(&dot_git) {
            Ok(meta) if meta.is_dir() => {
                if read_head(&dot_git).is_some() {
                    return Some((dir.to_path_buf(), dot_git));
                }
            }
            Ok(_) => {
                let target = parse_gitdir_file(&fs::read_to_string(&dot_git).ok()?)?;
                let git_dir = normalize(&dir.join(target)).canonicalize().ok()?;
                return Some((dir.to_path_buf(), git_dir));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(_) => return None,
        }
        dir = dir.parent()?;
    }
    None
}

/// The linked worktrees under `<common>/worktrees`; one whose folder is gone is left out.
fn linked_checkouts(common_dir: &Path) -> Vec<Checkout> {
    let Ok(entries) = fs::read_dir(common_dir.join("worktrees")) else {
        return Vec::new();
    };
    let mut linked: Vec<Checkout> = entries
        .filter_map(|entry| {
            let git_dir = entry.ok()?.path();
            let name = worktree_name(&git_dir)?;
            // `<git_dir>/gitdir` holds the path of the worktree's `.git` file: absolute, or relative to
            // `git_dir` when the link was written with `worktree.useRelativePaths`.
            let backlink = fs::read_to_string(git_dir.join("gitdir")).ok()?;
            let root = normalize(&git_dir.join(backlink.lines().next()?.trim()))
                .parent()?
                .canonicalize()
                .ok()?;
            Some(checkout(root, git_dir.canonicalize().ok()?, Some(name)))
        })
        .collect();
    linked.sort_by(|a, b| {
        b.activity_ms
            .cmp(&a.activity_ms)
            .then_with(|| a.name.cmp(&b.name))
    });
    linked
}

/// The repo around `folder`, read from the `.git` files (never by running `git`).
/// `None` outside a repo, for the folder of a bare repo (it is no checkout) and for anything unreadable.
/// A worktree of a bare repo gets a `Repo` whose `main_root` is the bare folder and whose `checkouts`
/// are its linked worktrees only.
pub fn repo_at(folder: &Path) -> Option<Repo> {
    let (root, git_dir) = locate(&folder.canonicalize().ok()?)?;
    let common_dir = match fs::read_to_string(git_dir.join("commondir")) {
        Ok(common) => normalize(&git_dir.join(common.trim()))
            .canonicalize()
            .ok()?,
        // A main checkout or a submodule: its git dir is its own common dir.
        Err(error) if error.kind() == io::ErrorKind::NotFound => git_dir.clone(),
        Err(_) => return None,
    };
    let mut checkouts = Vec::new();
    let main_root = if git_dir == common_dir && git_dir.file_name()? != ".git" {
        root.clone() // submodule: its git dir lives in the superproject's `.git/modules`
    } else if common_dir.file_name()? == ".git" {
        common_dir.parent()?.to_path_buf()
    } else if let Some(main) = work_tree(&common_dir) {
        main // a worktree of a submodule
    } else {
        // Bare: the folder itself stands for the repo and there is no main checkout to list.
        common_dir.clone()
    };
    if main_root != common_dir {
        checkouts.push(checkout(main_root.clone(), common_dir.clone(), None));
    }
    checkouts.extend(linked_checkouts(&common_dir));
    let current = match checkouts.iter().find(|c| c.root == root) {
        Some(found) => found.clone(),
        None => checkout(root, git_dir.clone(), worktree_name(&git_dir)),
    };
    Some(Repo {
        main_root,
        current,
        checkouts,
        common_dir,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

    #[test]
    fn a_branch_ref_is_the_branch() {
        assert_eq!(
            parse_head("ref: refs/heads/FEATURE-Kyra_foundation\n"),
            Some(Head::Branch("FEATURE-Kyra_foundation".into()))
        );
    }

    #[test]
    fn a_raw_sha_is_detached_at_its_seven_character_prefix() {
        assert_eq!(
            parse_head(&format!("{SHA}\n")),
            Some(Head::Detached("0123456".into()))
        );
    }

    #[test]
    fn a_malformed_head_is_none() {
        for text in [
            "",
            "ref: refs/heads/",
            "ref: refs/tags/v1",
            "0123abc",
            "zz23456789abcdef0123456789abcdef01234567",
        ] {
            assert_eq!(parse_head(text), None, "{text:?}");
        }
    }

    #[test]
    fn a_gitdir_file_gives_its_path_and_anything_else_is_none() {
        assert_eq!(
            parse_gitdir_file("gitdir: /r/.git/worktrees/t12\n"),
            Some(PathBuf::from("/r/.git/worktrees/t12"))
        );
        assert_eq!(parse_gitdir_file("gitdir:   \n"), None);
        assert_eq!(parse_gitdir_file("nonsense"), None);
    }

    #[test]
    fn names_come_from_the_normalized_paths() {
        let git_dir = normalize(Path::new("/w/kyra-t12/../../r/kyra/.git/worktrees/t12"));
        assert_eq!(git_dir, PathBuf::from("/r/kyra/.git/worktrees/t12"));
        assert_eq!(worktree_name(&git_dir).as_deref(), Some("t12"));
        assert_eq!(
            repo_name(&normalize(&git_dir.join("../.."))).as_deref(),
            Some("kyra")
        );
        assert_eq!(
            repo_name(Path::new("/srv/kyra.git")).as_deref(),
            Some("kyra")
        );
        assert_eq!(worktree_name(Path::new("/r/kyra/.git/modules/sub")), None);
    }
}

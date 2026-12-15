//! The git checkout around a folder, read from the `.git` files (never by running `git`).
//! The parsers are pure; `git_place` is the thin reader around them.

use kyra_protocol::GitPlace;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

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
            Ok(meta) if meta.is_dir() => {
                let repo = dir.file_name()?.to_str()?.to_string();
                return Some(place(repo, read_head(&dot_git)?, None));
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

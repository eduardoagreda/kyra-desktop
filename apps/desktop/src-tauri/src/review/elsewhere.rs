//! The repos beside the one a lane is in, for when its agent works in another one. Finding them only reads `.git` files:
//! there can be a hundred checkouts, and git is asked only about the few that may matter.

use super::changes::{uncommitted_files, usual};
use super::docs::sol_numbers;
use super::Git;
use anyhow::Result;
use kyra_gitdir::{repo_at, Checkout, Repo};
use serde::Serialize;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Branches that every repo has: that two repos are in the same one says nothing.
const USUAL_BRANCHES: [&str; 9] = [
    "main",
    "master",
    "trunk",
    "develop",
    "development",
    "dev",
    "staging",
    "qa",
    "production",
];

/// Folders of the home that macOS asks the user about as soon as a program looks inside.
const PRIVATE_FOLDERS: [&str; 8] = [
    "Desktop",
    "Documents",
    "Downloads",
    "Library",
    "Movies",
    "Music",
    "Pictures",
    "Public",
];

/// A repo beside the one of a lane.
#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Neighbour {
    #[serde(flatten)]
    pub repo: Repo,
    /// Its checkouts that share a worktree's name, a branch or a SOL number with the lane's.
    pub matches: Vec<PathBuf>,
}

/// What there is to review in a checkout.
#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Work {
    /// Something is not committed, or not in the main branch.
    pub any: bool,
    pub head: Option<String>,
    /// When the last of it was written, ms since the epoch; 0 when unknown.
    pub latest_ms: u64,
}

#[derive(Default)]
struct Names {
    words: BTreeSet<String>,
    sols: BTreeSet<String>,
}

impl Names {
    fn add(&mut self, checkout: &Checkout) {
        let branch = checkout.branch.as_deref().map(str::to_lowercase);
        let branch = branch.filter(|branch| !USUAL_BRANCHES.contains(&branch.as_str()));
        let name = checkout.name.as_deref().map(str::to_lowercase);
        for word in name.into_iter().chain(branch) {
            self.sols.extend(sol_numbers(&word));
            self.words.insert(word);
        }
    }

    fn meet(&self, other: &Names) -> bool {
        !self.words.is_disjoint(&other.words) || !self.sols.is_disjoint(&other.sols)
    }
}

/// The repos whose main checkout is beside the one of `roots`, which are checkouts of one repo: the terminal's and the
/// reviewed one. `home`: the user's home folder.
pub fn neighbours(roots: &[String], home: Option<&Path>) -> Vec<Neighbour> {
    let own: Vec<Repo> = roots.iter().filter_map(|r| repo_at(Path::new(r))).collect();
    let Some(main_root) = own.first().map(|repo| &repo.main_root) else {
        return Vec::new();
    };
    let Some(Ok(entries)) = main_root.parent().map(fs::read_dir) else {
        return Vec::new();
    };
    let mut names = Names::default();
    own.iter().for_each(|repo| names.add(&repo.current));
    let in_home = main_root.parent() == home;
    entries
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let is_private = |name: &str| PRIVATE_FOLDERS.contains(&name);
            if in_home && entry.file_name().to_str().is_some_and(is_private) {
                return None;
            }
            let folder = entry.path();
            // A linked worktree has a `.git` file, and comes with its repo.
            if folder == *main_root || !folder.join(".git").is_dir() {
                return None;
            }
            let repo = repo_at(&folder).filter(|repo| repo.main_root != *main_root)?;
            let matches = repo.checkouts.iter().filter(|checkout| {
                let mut theirs = Names::default();
                theirs.add(checkout);
                names.meet(&theirs)
            });
            let matches = matches.map(|checkout| checkout.root.clone()).collect();
            Some(Neighbour { repo, matches })
        })
        .collect()
}

fn ms(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .map_or(0, |age| age.as_millis() as u64)
}

pub fn work(git: &Git, checkout: &Checkout) -> Result<Work> {
    let root = &checkout.root;
    let (base, head) = usual(git, root)?;
    let loose = uncommitted_files(git, root)?;
    let moved = head.as_ref().is_some_and(|head| *head != base.commit);
    let moved_at = moved.then(|| checkout.git_dir.join("logs/HEAD"));
    let latest = loose.iter().chain(&moved_at).filter_map(|path| {
        // What was deleted has no time of its own; the folder it was in has that of the deletion.
        let folder = |_| fs::symlink_metadata(path.parent().unwrap_or(path));
        let meta = fs::symlink_metadata(path).or_else(folder);
        let time = meta.ok()?.modified().ok()?;
        Some(ms(time))
    });
    Ok(Work {
        any: moved || !loose.is_empty(),
        latest_ms: latest.max().unwrap_or(0),
        head,
    })
}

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
pub(super) const PRIVATE_FOLDERS: [&str; 8] = [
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
pub(super) struct Names {
    words: BTreeSet<String>,
    pub(super) sols: BTreeSet<String>,
}

impl Names {
    pub(super) fn add(&mut self, checkout: &Checkout) {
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

/// The repos whose main checkout is in the folder of `main_root`'s, but for its own. `home`: the user's home folder.
fn beside(main_root: &Path, home: Option<&Path>) -> Vec<Repo> {
    let Some(Ok(entries)) = main_root.parent().map(fs::read_dir) else {
        return Vec::new();
    };
    let in_home = main_root.parent() == home;
    let mut repos: Vec<Repo> = entries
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
            repo_at(&folder).filter(|repo| repo.main_root != *main_root)
        })
        .collect();
    repos.sort_by(|a, b| a.main_root.cmp(&b.main_root));
    repos
}

/// The repos whose main checkout is beside the one of `roots`, which are checkouts of one repo: the terminal's and the
/// reviewed one. `home`: the user's home folder.
pub fn neighbours(roots: &[String], home: Option<&Path>) -> Vec<Neighbour> {
    let own: Vec<Repo> = roots.iter().filter_map(|r| repo_at(Path::new(r))).collect();
    let Some(main_root) = own.first().map(|repo| &repo.main_root) else {
        return Vec::new();
    };
    let mut names = Names::default();
    own.iter().for_each(|repo| names.add(&repo.current));
    beside(main_root, home)
        .into_iter()
        .map(|repo| {
            let matches = repo.checkouts.iter().filter(|checkout| {
                let mut theirs = Names::default();
                theirs.add(checkout);
                names.meet(&theirs)
            });
            let matches = matches.map(|checkout| checkout.root.clone()).collect();
            Neighbour { repo, matches }
        })
        .collect()
}

/// The SOL numbers a document's path has, or else those of the checkouts of `roots`.
pub fn sols_of(roots: &[String], path: Option<&str>) -> BTreeSet<String> {
    let of_path = path.map(sol_numbers).unwrap_or_default();
    if !of_path.is_empty() {
        return of_path;
    }
    let mut names = Names::default();
    for repo in roots.iter().filter_map(|r| repo_at(Path::new(r))) {
        names.add(&repo.current);
    }
    names.sols
}

/// Where the code of a SOL is in one repo.
#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SolCode {
    pub repo: Repo,
    /// The checkout of the SOL used last there.
    pub checkout: Checkout,
}

/// Each repo, the one of `roots` first and then those beside it, with the checkout of any of `sols` used last there:
/// one whose worktree or branch has the number.
pub fn sol_code(roots: &[String], sols: &BTreeSet<String>, home: Option<&Path>) -> Vec<SolCode> {
    let Some(own) = roots.iter().find_map(|r| repo_at(Path::new(r))) else {
        return Vec::new();
    };
    let siblings = beside(&own.main_root, home);
    std::iter::once(own)
        .chain(siblings)
        .filter_map(|repo| {
            let of_sol = |checkout: &&Checkout| {
                let mut names = Names::default();
                names.add(checkout);
                !names.sols.is_disjoint(sols)
            };
            let checkout = repo
                .checkouts
                .iter()
                .filter(of_sol)
                .max_by_key(|c| c.activity_ms)?
                .clone();
            Some(SolCode { repo, checkout })
        })
        .collect()
}

pub(super) fn ms(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .map_or(0, |age| age.as_millis() as u64)
}

pub fn work(git: &Git, checkout: &Checkout) -> Result<Work> {
    let root = &checkout.root;
    let (base, head) = usual(git, root)?;
    let loose = uncommitted_files(git, root)?;
    let moved = head.as_ref().is_some_and(|head| *head != base.commit);
    let moved_at = moved.then(|| checkout.git_dir.join("logs/HEAD"));
    let latest = loose.iter().flatten().chain(&moved_at).filter_map(|path| {
        // What was deleted has no time of its own; the folder it was deleted from has that of the deletion.
        let meta = path.ancestors().find_map(|p| fs::symlink_metadata(p).ok());
        let time = meta?.modified().ok()?;
        Some(ms(time))
    });
    Ok(Work {
        any: moved || !loose.is_empty(),
        latest_ms: latest.max().unwrap_or(0),
        head,
    })
}

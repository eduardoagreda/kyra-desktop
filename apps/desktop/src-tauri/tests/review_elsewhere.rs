//! The repos beside the one of a lane: which of their checkouts are about the same work, and whether there is any in
//! them.

use kyra_desktop_lib::commands::review::ReviewState;
use kyra_desktop_lib::review::elsewhere::{neighbours, Work};
use std::fs;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

mod common;
use common::repo::{git_in, TestRepo};

/// A folder with the repos `names` in it, each with one commit on `main`.
fn beside(names: &[&str]) -> TempDir {
    let parent = tempfile::tempdir().expect("tempdir");
    for name in names {
        let root = parent.path().join(name);
        fs::create_dir(&root).expect("create");
        git_in(&root, &["init", "-q", "-b", "main"]);
        git_in(&root, &["config", "user.name", "t"]);
        git_in(&root, &["config", "user.email", "t@example.com"]);
        fs::write(root.join("a.txt"), "a\n").expect("write");
        git_in(&root, &["add", "."]);
        git_in(&root, &["commit", "-q", "-m", "first"]);
    }
    parent
}

fn worktree(parent: &Path, repo: &str, name: &str, branch: &str) -> PathBuf {
    let root = parent.join(format!("{repo}-worktrees")).join(name);
    let path = root.to_str().expect("utf-8 path");
    git_in(
        &parent.join(repo),
        &["worktree", "add", "-q", "-b", branch, path],
    );
    root.canonicalize().expect("canonical")
}

/// The names of the repos beside `roots`, and the folders of their checkouts that match.
fn found(roots: &[&Path]) -> (Vec<String>, Vec<String>) {
    let roots: Vec<String> = roots
        .iter()
        .map(|r| r.to_str().expect("utf-8").to_owned())
        .collect();
    let name = |path: &Path| path.file_name().unwrap().to_str().unwrap().to_owned();
    let found = neighbours(&roots, None);
    let mut repos: Vec<String> = found.iter().map(|n| name(&n.repo.main_root)).collect();
    repos.sort();
    let mut matches: Vec<String> = found
        .iter()
        .flat_map(|n| n.matches.iter().map(|root| name(root)))
        .collect();
    matches.sort();
    (repos, matches)
}

#[test]
fn the_repos_beside_the_main_checkout_are_found_from_a_worktree_too() {
    let parent = beside(&["api", "web", "jobs"]);
    fs::create_dir(parent.path().join("notes")).expect("create");
    let reviewed = worktree(parent.path(), "api", "sol-12", "x");
    assert_eq!(found(&[&parent.path().join("api")]).0, ["jobs", "web"]);
    assert_eq!(found(&[&reviewed]).0, ["jobs", "web"]);
    assert_eq!(found(&[parent.path()]).0, Vec::<String>::new());
}

#[test]
fn a_checkout_matches_by_worktree_by_branch_or_by_sol_number() {
    let parent = beside(&["api", "by-name", "by-branch", "by-sol", "none"]);
    let root = parent.path();
    let reviewed = worktree(root, "api", "pay-links", "FEATURE-1234-links_SOL-1234");
    worktree(root, "by-name", "pay-links", "other");
    worktree(
        root,
        "by-branch",
        "elsewhere",
        "FEATURE-1234-links_SOL-1234",
    );
    worktree(root, "by-sol", "qa-sol-1234", "qa");
    worktree(root, "none", "sol-12", "sol-12341");
    let expected = ["elsewhere", "pay-links", "qa-sol-1234"];
    assert_eq!(found(&[&root.join("api"), &reviewed]).1, expected);
}

#[test]
fn the_usual_branches_of_every_repo_match_nothing() {
    let parent = beside(&["api", "web"]);
    assert_eq!(found(&[&parent.path().join("api")]).1, Vec::<String>::new());
}

#[test]
fn the_private_folders_of_the_home_are_not_looked_into() {
    let parent = beside(&["api", "Documents", "web"]);
    let home = parent.path().canonicalize().expect("canonical");
    let roots = [home.join("api").to_str().expect("utf-8").to_owned()];
    let names = |home: Option<&Path>| neighbours(&roots, home).len();
    assert_eq!(names(None), 2);
    assert_eq!(names(Some(&home)), 1);
}

fn work(root: &Path) -> Option<Work> {
    let root = root.to_str().expect("utf-8").to_owned();
    ReviewState::default().work(&[root]).pop().expect("one")
}

#[test]
fn work_is_what_is_not_committed_or_not_in_the_main_branch() {
    let repo = TestRepo::new();
    repo.write("a.txt", "a\n");
    repo.commit("first");
    let clean = work(repo.path()).expect("work");
    assert!(!clean.any);
    assert_eq!(
        clean.head,
        Some(repo.git(&["rev-parse", "HEAD"]).trim().to_owned())
    );

    repo.write("new.txt", "n\n");
    let loose = work(repo.path()).expect("work");
    assert!(loose.any);
    assert_eq!(loose.head, clean.head);
    let written = fs::metadata(repo.path().join("new.txt")).expect("meta");
    let written = written.modified().expect("time");
    let written = written.duration_since(std::time::UNIX_EPOCH).expect("age");
    assert_eq!(loose.latest_ms, written.as_millis() as u64);

    repo.git(&["checkout", "-q", "-b", "feature"]);
    repo.commit("the work");
    let committed = work(repo.path()).expect("work");
    assert!(committed.any);
    assert_ne!(committed.head, clean.head);

    repo.git(&["checkout", "-q", "main"]);
    assert!(!work(repo.path()).expect("work").any);
}

#[test]
fn a_checkout_that_cannot_be_read_says_nothing() {
    let dir = tempfile::tempdir().expect("tempdir");
    assert_eq!(work(dir.path()), None);
    assert_eq!(work(&dir.path().join("gone")), None);
}

#[test]
fn a_commit_and_a_deletion_have_a_time_too() {
    let repo = TestRepo::new();
    repo.write("a.txt", "a\n");
    repo.commit("first");
    let root = repo.worktree("wt");
    git_in(&root, &["commit", "-q", "--allow-empty", "-m", "the work"]);
    let committed = work(&root).expect("work");
    assert!(committed.any && committed.latest_ms > 0);

    fs::remove_file(repo.path().join("a.txt")).expect("remove");
    let deleted = work(repo.path()).expect("work");
    assert!(deleted.any && deleted.latest_ms > 0);

    let repo = TestRepo::new();
    repo.write("deep/down/a.txt", "a\n");
    repo.commit("first");
    fs::remove_dir_all(repo.path().join("deep")).expect("remove");
    let deleted = work(repo.path()).expect("work");
    assert!(deleted.any && deleted.latest_ms > 0);
}

#[test]
fn a_filter_of_the_repo_itself_is_not_run_and_hides_no_work() {
    let repo = TestRepo::new();
    repo.write(".gitattributes", "*.txt filter=own\n");
    repo.write("a.txt", "a\n");
    repo.commit("first");
    let ran = repo.path().join(".git/ran");
    let filter = format!("touch '{}'; cat", ran.display());
    repo.git(&["config", "filter.own.clean", &filter]);
    repo.git(&["config", "filter.own.required", "true"]);
    repo.write("a.txt", "b\n");
    assert!(work(repo.path()).expect("work").any);
    assert!(!ran.exists(), "nobody opened this repo");
}

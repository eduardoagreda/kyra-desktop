//! `git_place` against `.git` layouts laid out by hand in a temp dir (no `git` binary).

use kyra_protocol::GitPlace;
use kyra_sessiond::place::git_place;
use std::fs;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

const SHA: &str = "fedcba9876543210fedcba9876543210fedcba98";

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    fs::write(path, text).expect("write");
}

/// `<tmp>/kyra` on `main`, with a linked worktree `<tmp>/wt/t12` on `FEATURE-x`.
fn repo_with_worktree() -> (TempDir, PathBuf, PathBuf) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let main = tmp.path().join("kyra");
    write(&main.join(".git/HEAD"), "ref: refs/heads/main\n");
    let admin = main.join(".git/worktrees/t12");
    write(&admin.join("HEAD"), "ref: refs/heads/FEATURE-x\n");
    write(&admin.join("commondir"), "../..\n");
    let linked = tmp.path().join("wt/t12");
    write(
        &linked.join(".git"),
        &format!("gitdir: {}\n", admin.display()),
    );
    fs::create_dir_all(main.join("apps/desktop")).expect("mkdir");
    (tmp, main, linked)
}

fn branch(repo: &str, name: &str, worktree: Option<&str>) -> Option<GitPlace> {
    Some(GitPlace {
        repo: repo.into(),
        branch: Some(name.into()),
        detached: None,
        worktree: worktree.map(str::to_owned),
    })
}

#[test]
fn a_main_checkout_on_a_branch() {
    let (_tmp, main, _) = repo_with_worktree();
    assert_eq!(git_place(&main), branch("kyra", "main", None));
}

#[test]
fn a_subfolder_walks_up_to_the_repo() {
    let (_tmp, main, _) = repo_with_worktree();
    assert_eq!(
        git_place(&main.join("apps/desktop")),
        branch("kyra", "main", None)
    );
}

#[test]
fn a_linked_worktree_has_its_name_its_own_branch_and_the_main_repo() {
    let (_tmp, _, linked) = repo_with_worktree();
    assert_eq!(git_place(&linked), branch("kyra", "FEATURE-x", Some("t12")));
}

#[test]
fn a_relative_gitdir_resolves_from_the_worktree_folder() {
    let (_tmp, main, linked) = repo_with_worktree();
    let admin = main.join(".git/worktrees/t12");
    let relative = pathdiff(&admin, &linked);
    write(
        &linked.join(".git"),
        &format!("gitdir: {}\n", relative.display()),
    );
    assert_eq!(git_place(&linked), branch("kyra", "FEATURE-x", Some("t12")));
}

/// `to` relative to `from`, for two paths under one temp root.
fn pathdiff(to: &Path, from: &Path) -> PathBuf {
    let common = from
        .ancestors()
        .find(|a| to.starts_with(a))
        .expect("common root");
    let ups = from
        .strip_prefix(common)
        .expect("prefix")
        .components()
        .count();
    let mut out: PathBuf = std::iter::repeat_n("..", ups).collect();
    out.push(to.strip_prefix(common).expect("prefix"));
    out
}

#[test]
fn a_detached_head_is_a_seven_character_sha() {
    let (_tmp, main, _) = repo_with_worktree();
    write(&main.join(".git/HEAD"), &format!("{SHA}\n"));
    let place = git_place(&main).expect("place");
    assert_eq!(place.detached.as_deref(), Some("fedcba9"));
    assert_eq!(place.branch, None);
}

#[test]
fn a_folder_outside_any_repo_is_none() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("plain/sub");
    fs::create_dir_all(&dir).expect("mkdir");
    assert_eq!(
        git_place(tmp.path()),
        None,
        "the temp root must not sit inside a checkout"
    );
    assert_eq!(git_place(&dir), None);
}

#[test]
fn a_malformed_git_file_is_none_even_inside_a_repo() {
    let (_tmp, main, _) = repo_with_worktree();
    let nested = main.join("apps/desktop");
    write(&nested.join(".git"), "not a gitdir line\n");
    assert_eq!(git_place(&nested), None);
}

#[test]
fn of_two_lanes_in_one_repo_exactly_the_worktree_one_has_a_worktree() {
    let (_tmp, main, linked) = repo_with_worktree();
    let places: Vec<GitPlace> = [main.join("apps"), linked]
        .iter()
        .map(|folder| git_place(folder).expect("place"))
        .collect();
    assert_eq!(places.len(), 2);
    assert_eq!(places.iter().filter(|p| p.worktree.is_some()).count(), 1);
    assert_eq!(places.iter().filter(|p| p.repo == "kyra").count(), 2);
}

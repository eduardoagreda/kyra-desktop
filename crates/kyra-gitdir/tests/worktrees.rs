//! `repo_at` against real repositories made with `git` (the crate itself never runs it).

use kyra_gitdir::repo_at;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread::sleep;
use std::time::Duration;
use tempfile::TempDir;

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .current_dir(dir)
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A repo with one commit, inside a canonical temp dir.
fn init() -> (TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let main = base.join("main");
    fs::create_dir(&main).unwrap();
    git(&main, &["init", "-q", "-b", "main"]);
    git(&main, &["commit", "-q", "--allow-empty", "-m", "init"]);
    (tmp, main)
}

fn add_worktree(main: &Path, name: &str) -> PathBuf {
    let wt = main.parent().unwrap().join(name);
    git(
        main,
        &["worktree", "add", "-q", "-b", name, wt.to_str().unwrap()],
    );
    wt
}

#[test]
fn the_main_checkout_lists_itself_first_then_worktrees_by_activity() {
    let (_tmp, main) = init();
    let a = add_worktree(&main, "a");
    let b = add_worktree(&main, "b");
    sleep(Duration::from_millis(20));
    git(&a, &["commit", "-q", "--allow-empty", "-m", "a"]);
    sleep(Duration::from_millis(20));
    git(&b, &["commit", "-q", "--allow-empty", "-m", "b"]);

    let repo = repo_at(&main).unwrap();
    let names: Vec<_> = repo.checkouts.iter().map(|c| c.name.as_deref()).collect();
    assert_eq!(names, [None, Some("b"), Some("a")]);
    assert_eq!(repo.current.root, main);
    assert_eq!(repo.main_root, main);
    assert_eq!(repo.checkouts[0].branch.as_deref(), Some("main"));
    assert_eq!(repo.checkouts[1].root, b);
    assert_eq!(repo.checkouts[1].branch.as_deref(), Some("b"));
    assert!(repo.checkouts[1].activity_ms > 0);
}

#[test]
fn from_a_subfolder_of_a_worktree_current_is_that_worktree() {
    let (_tmp, main) = init();
    let a = add_worktree(&main, "a");
    fs::create_dir_all(a.join("src/deep")).unwrap();

    let repo = repo_at(&a.join("src/deep")).unwrap();
    assert_eq!(repo.current.name.as_deref(), Some("a"));
    assert_eq!(repo.current.root, a);
    assert_eq!(repo.main_root, main);
    assert_eq!(repo.checkouts.len(), 2);
}

#[test]
fn a_detached_checkout_holds_the_short_commit_id() {
    let (_tmp, main) = init();
    git(&main, &["checkout", "-q", "--detach"]);

    let repo = repo_at(&main).unwrap();
    assert_eq!(repo.current.branch, None);
    assert_eq!(repo.current.detached.as_deref().map(str::len), Some(7));
}

#[test]
fn a_worktree_whose_folder_was_deleted_is_not_listed() {
    let (_tmp, main) = init();
    let a = add_worktree(&main, "a");
    add_worktree(&main, "b");
    fs::remove_dir_all(&a).unwrap();

    let repo = repo_at(&main).unwrap();
    let names: Vec<_> = repo.checkouts.iter().map(|c| c.name.as_deref()).collect();
    assert_eq!(names, [None, Some("b")]);
}

#[test]
fn outside_a_repo_is_none() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(repo_at(tmp.path()).is_none());
    assert!(repo_at(&tmp.path().join("missing")).is_none());
}

#[test]
fn a_bare_repository_has_no_main_checkout_so_it_is_none() {
    let tmp = tempfile::tempdir().unwrap();
    let bare = tmp.path().join("r.git");
    git(
        tmp.path(),
        &["init", "-q", "--bare", "-b", "main", bare.to_str().unwrap()],
    );
    let wt = tmp.path().join("wt");
    git(
        &bare,
        &[
            "worktree",
            "add",
            "-q",
            "--orphan",
            "-b",
            "w",
            wt.to_str().unwrap(),
        ],
    );

    assert!(repo_at(&bare).is_none());
    assert!(repo_at(&wt).is_none());
}

#[test]
fn a_submodule_is_its_own_repo_and_does_not_panic() {
    let (_tmp, main) = init();
    let sub_src = main.parent().unwrap().join("sub-src");
    fs::create_dir(&sub_src).unwrap();
    git(&sub_src, &["init", "-q", "-b", "main"]);
    git(&sub_src, &["commit", "-q", "--allow-empty", "-m", "s"]);
    git(
        &main,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            sub_src.to_str().unwrap(),
            "sub",
        ],
    );

    let repo = repo_at(&main.join("sub")).unwrap();
    assert_eq!(repo.main_root, main.join("sub"));
    assert_eq!(repo.checkouts.len(), 1);
}

#[test]
fn paths_are_canonical_so_the_same_checkout_compares_equal() {
    let (tmp, main) = init();
    let a = add_worktree(&main, "a");
    let link = tmp.path().canonicalize().unwrap().join("link");
    std::os::unix::fs::symlink(&a, &link).unwrap();

    let via_link = repo_at(&link).unwrap();
    let direct = repo_at(&a).unwrap();
    assert_eq!(via_link.current.root, direct.current.root);
    assert_eq!(via_link.current, direct.current);
    assert_eq!(via_link.main_root, main);
}

#[test]
fn it_serializes_in_camel_case_without_the_git_dirs() {
    let (_tmp, main) = init();
    let json = serde_json::to_value(repo_at(&main).unwrap()).unwrap();
    assert!(json.get("mainRoot").is_some());
    assert!(json["current"].get("activityMs").is_some());
    assert!(json.get("commonDir").is_none());
    assert!(json["current"].get("gitDir").is_none());
}

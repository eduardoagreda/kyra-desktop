//! How much of a branch is in the main branch already, against real repositories. A pull request arrives as one new
//! commit, so what counts is the content, not the commits.
#![cfg(unix)]

use kyra_desktop_lib::commands::review::ReviewState;
use kyra_desktop_lib::review::in_main::InMain;
use std::fs;

mod common;
use common::repo::TestRepo;

fn in_main(repo: &TestRepo) -> Option<(usize, usize)> {
    answer(repo).map(|InMain { files, total, .. }| (files, total))
}

fn answer(repo: &TestRepo) -> Option<InMain> {
    let root = repo.path().to_str().expect("utf-8 path");
    ReviewState::default().in_main(root).expect("in main")
}

/// `feature`, checked out: it adds `a.ts`, changes `b.ts` and deletes `c.ts`.
fn feature() -> TestRepo {
    let repo = TestRepo::new();
    repo.write("b.ts", "one\n");
    repo.write("c.ts", "old\n");
    repo.write("other.ts", "x\n");
    repo.commit("base");
    repo.git(&["checkout", "-q", "-b", "feature"]);
    repo.write("a.ts", "new\n");
    repo.write("b.ts", "two\n");
    fs::remove_file(repo.path().join("c.ts")).expect("remove");
    repo.commit("the work");
    repo
}

/// Commits on `main` as someone else would, and comes back.
fn on_main(repo: &TestRepo, work: impl FnOnce()) {
    repo.git(&["checkout", "-q", "main"]);
    work();
    repo.commit("on main");
    repo.git(&["checkout", "-q", "feature"]);
}

fn squash(repo: &TestRepo) {
    on_main(repo, || {
        repo.git(&["merge", "-q", "--squash", "feature"]);
    });
}

#[test]
fn a_branch_that_did_not_arrive_has_nothing_in_main() {
    let repo = feature();
    on_main(&repo, || repo.write("other.ts", "y\n"));
    assert_eq!(in_main(&repo), Some((0, 3)));
}

#[test]
fn a_branch_squashed_into_main_is_there_though_main_went_on() {
    let repo = feature();
    squash(&repo);
    assert_eq!(in_main(&repo), Some((3, 3)));
    on_main(&repo, || repo.write("b.ts", "three\n"));
    assert_eq!(in_main(&repo), Some((3, 3)));
}

#[test]
fn what_main_took_back_is_not_there() {
    let repo = feature();
    squash(&repo);
    on_main(&repo, || repo.write("b.ts", "one\n"));
    assert_eq!(in_main(&repo), Some((2, 3)));
}

#[test]
fn what_came_after_the_merge_is_not_there_committed_or_not() {
    let repo = feature();
    squash(&repo);
    repo.write("later.ts", "z\n");
    repo.commit("later");
    assert_eq!(in_main(&repo), Some((3, 4)));
    repo.write("a.ts", "newer\n");
    repo.write("loose.ts", "z\n");
    assert_eq!(in_main(&repo), Some((2, 5)));
}

#[test]
fn a_renamed_file_is_there_once_its_old_name_is_gone_too() {
    let repo = TestRepo::new();
    repo.write("old.ts", "1\n2\n3\n4\n");
    repo.commit("base");
    repo.git(&["checkout", "-q", "-b", "feature"]);
    repo.git(&["mv", "old.ts", "new.ts"]);
    repo.commit("rename");
    on_main(&repo, || repo.write("new.ts", "1\n2\n3\n4\n"));
    assert_eq!(in_main(&repo), Some((0, 1)));
    on_main(&repo, || {
        fs::remove_file(repo.path().join("old.ts")).expect("remove")
    });
    assert_eq!(in_main(&repo), Some((1, 1)));
}

#[test]
fn the_documents_are_not_counted_as_they_are_not_among_the_files() {
    let repo = feature();
    squash(&repo);
    repo.write("odd/plan.md", "# Plan\n");
    assert_eq!(in_main(&repo), Some((3, 3)));
}

#[test]
fn the_main_branch_and_a_branch_without_changes_have_nothing_to_say() {
    let repo = TestRepo::new();
    repo.write("b.ts", "one\n");
    repo.commit("base");
    repo.write("b.ts", "two\n");
    assert_eq!(in_main(&repo), None);
    repo.git(&["checkout", "-q", "--", "b.ts"]);
    repo.git(&["checkout", "-q", "-b", "feature"]);
    assert_eq!(in_main(&repo), None);
}

#[test]
fn it_says_since_when_main_is_known_and_a_fetch_of_something_else_does_not_count() {
    let repo = feature();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_millis() as u64;
    // A `main` of this computer is as it is now.
    assert_eq!(answer(&repo).expect("answer").as_of_ms, None);
    let env = "GIT_COMMITTER_DATE";
    let old = "2020-01-02T03:04:05+00:00";
    let status = std::process::Command::new("git")
        .current_dir(repo.path())
        .env(env, old)
        .args(["update-ref", "--create-reflog", "-m", "fetch"])
        .args(["refs/remotes/origin/main", "main"])
        .status();
    assert!(status.expect("git").success());
    let moved = 1_577_934_245_000;
    let as_of = || answer(&repo).expect("answer").as_of_ms.expect("a date");
    assert_eq!(as_of(), moved);
    let fetched = repo.path().join(".git/FETCH_HEAD");
    fs::write(
        &fetched,
        "0bb2a5b2\t\t'refs/pull/1514/head' of github.com:a/b\n",
    )
    .expect("write");
    assert_eq!(as_of(), moved);
    // It brought nothing new, but `main` is known to be that until then.
    fs::write(
        &fetched,
        "f0afe3c4\tnot-for-merge\tbranch 'main' of github.com:a/b\n",
    )
    .expect("write");
    assert!(as_of() >= now - 5_000);
}
